import { readChatHint } from "../../api/endpoints/chatHints";
import { useWorkspace } from "../../product/state/workspace";
import { useCallback, useEffect, useState } from "react";
import { checkRepositoryAccess } from "../../api/forgeAccess";
import { isAbortError, toFailure, useAsync } from "../../lib/useAsync";
import { loadDevMock } from "../../product/devMocks";
import { ApiFailure, request } from "../../api/client";
import type { ForgeStatus, Thread } from "../../api/types";
import type { GitAction } from "../../generated/GitAction";
import type { GitActionResult } from "../../generated/GitActionResult";
import type { AddThreadRepo, CompatMatrix, CreateCompatMatrix, HostedPublish, PublishInput, RepoScan, ReposApi, ReposView, RepoRow, StartThreadInput, TaskFolder, ThreadRepo, UpdateCompatMatrix } from "./contract";
import { cleanScan, cleanTaskFolder } from "./scanModel";

const q = encodeURIComponent;
export function publicationHosts(signal: AbortSignal) {
  return request<ForgeStatus[]>("GET", "/api/forges?rescan=true", undefined, signal);
}

type PrimaryTarget = HostedPublish | { forge: "github"; name: string; private: boolean };

/** A failed readback must never prompt a second create. Only link a matching, readable origin. */
export async function publishedUrl(projectId: string, repoId: string, target: PrimaryTarget) {
  const access = await checkRepositoryAccess(projectId, repoId).catch(() => null);
  if (target.forge === "github") {
    // GitHub Enterprise may use another host. Never guess github.com from a successful push.
    return access?.forge === "github" && access.host === "https://github.com" && access.repository === target.name
      ? "https://github.com/" + target.name : null;
  }
  if (!access?.readable || access.forge !== target.forge || access.host !== target.host_url) return null;
  const [owner, name, extra] = access.repository.split("/");
  if (!owner || !name || extra !== undefined || name !== target.name || owner === "." || owner === "..") return null;
  const requested = target.forge === "azure" ? target.project : target.owner;
  if (owner.toLowerCase() !== requested.toLowerCase()) return null;
  return target.host_url + "/" + encodeURIComponent(owner) + (target.forge === "azure" ? "/_git/" : "/") + encodeURIComponent(name);
}

const isMissing = (error: unknown) => error instanceof ApiFailure && error.status === 404;

/** A phase that ran and failed is the last one in the answer: it is the person's failure to read, not a success. */
function check(result: GitActionResult): void {
  const failed = result.phases.find((phase) => !phase.ok);
  if (failed) throw new ApiFailure("git_failed", failed.message ?? `The ${failed.name.replace("_", " ")} did not finish.`, 0);
}

/** `false` once the service answered the repository list with `404`: the flag is off or the routes are missing. */
let offered: boolean | null = null;

/**
 * The real client for the routes of docs/multi-repo.md. The page asks for the project's list first; a `404` is "this service has
 * no multi-repository projects" (flag off or routes missing), answered as `null` with no error, so nothing draws and no write is
 * ever offered. Every write is Person-class (`personKey.ts`): `request` adds the key for each. Ids are encoded into the path.
 * The thread Git actions send the existing thread routes with an optional `repo_id` (absent is the primary repository).
 */
const http: ReposApi = {
  async list(projectId, signal) {
    try {
      const view = await request<ReposView>("GET", `/api/projects/${q(projectId)}/repos`, undefined, signal);
      // An answer that is not a repository list (some other service behind the same route) is "nothing", not a crash.
      if (typeof view !== "object" || view === null || !Array.isArray(view.repositories)) return null;
      offered = true;
      return view;
    } catch (error) {
      if (!isMissing(error)) throw error;
      offered = false;
      return null;
    }
  },
  addFolder: (projectId, path) => request<RepoRow>("POST", `/api/projects/${q(projectId)}/repos/add-folder`, { path }),
  create: (projectId, name) => request<RepoRow>("POST", `/api/projects/${q(projectId)}/repos/create`, { name }),
  clone: (projectId, source) => request<RepoRow>("POST", `/api/projects/${q(projectId)}/repos/clone`, { source }),
  cancelClone: (projectId, repoId) => request<RepoRow>("POST", `/api/projects/${q(projectId)}/repos/${q(repoId)}/clone/cancel`),
  publish: (projectId, repoId, input: PublishInput) => request<RepoRow>("POST", `/api/projects/${q(projectId)}/repos/${q(repoId)}/publish`, input),
  trust: (projectId, repoId) => request<RepoRow>("POST", `/api/projects/${q(projectId)}/repos/${q(repoId)}/trust`),
  setupGit: (projectId, repoId) => request<RepoRow>("POST", `/api/projects/${q(projectId)}/repos/${q(repoId)}/setup-git`),
  async remove(projectId, repoId) { await request<void>("POST", `/api/projects/${q(projectId)}/repos/${q(repoId)}/remove`); },
  startThread: (projectId, input: StartThreadInput) => request<Thread>("POST", `/api/projects/${q(projectId)}/repo-threads`, input),
  async threadRepos(threadId, signal) {
    if (offered === false) return null;
    try {
      // `404` is an ordinary thread (or the flag off): nothing draws. An answer that is not a list is "nothing" as well.
      const list = await request<ThreadRepo[]>("GET", `/api/threads/${q(threadId)}/repos`, undefined, signal, { share: true });
      if (!Array.isArray(list)) return null;
      offered = true;
      return list;
    } catch (error) {
      if (!isMissing(error)) throw error;
      if (offered === null) offered = false;
      return null;
    }
  },
  async scan(projectId, path, signal) {
    if (offered === false) return null;
    try {
      // Person-class (it reads a folder the person picked); it writes nothing. The answer is untrusted: shaped and capped before the page holds it.
      return cleanScan(await request<RepoScan>("POST", `/api/projects/${q(projectId)}/repos/scan`, { path }, signal));
    } catch (error) {
      if (isMissing(error)) return null;
      throw error;
    }
  },
  async taskFolder(threadId, signal) {
    if (offered === false) return null;
    try {
      return cleanTaskFolder(await request<TaskFolder>("GET", `/api/threads/${q(threadId)}/task-folder`, undefined, signal));
    } catch (error) {
      if (isMissing(error)) return null;
      throw error;
    }
  },
  addThreadRepo: (threadId, repoId) => {
    const body: AddThreadRepo = { repo_id: repoId };
    return request<ThreadRepo>("POST", `/api/threads/${q(threadId)}/repos`, body);
  },
  async removeThreadRepo(threadId, repoId) { await request<void>("DELETE", `/api/threads/${q(threadId)}/repos/${q(repoId)}`); },
  async threadGit(threadId, repoId, action) {
    // `repo_id` is a body field of `GitAction`; absent is the primary repository.
    const repo = repoId === null ? {} : { repo_id: repoId };
    const body: GitAction =
      action.kind === "commit" ? { commit_message: action.message, push: false, ...repo }
        : action.kind === "push" ? { push: true, ...repo }
          : { push: true, pull_request: { title: action.title, body: "" }, ...repo };
    check(await request<GitActionResult>("POST", `/api/threads/${q(threadId)}/git/action`, body));
  },
  async listCompat(projectId, signal) {
    try {
      const list = await request<CompatMatrix[]>("GET", `/api/projects/${q(projectId)}/compat`, undefined, signal);
      return Array.isArray(list) ? list : null;
    } catch (error) {
      if (isMissing(error)) return null;
      throw error;
    }
  },
  createCompat: (projectId, input: CreateCompatMatrix) =>
    request<CompatMatrix>("POST", `/api/projects/${q(projectId)}/compat`, input),
  runCompat: (projectId, matrixId) =>
    request<CompatMatrix>("POST", `/api/projects/${q(projectId)}/compat/${q(matrixId)}/run`),
  updateCompat: (projectId, matrixId, input: UpdateCompatMatrix) =>
    request<CompatMatrix>("POST", `/api/projects/${q(projectId)}/compat/${q(matrixId)}/update`, input),
  cancelCompat: (projectId, matrixId) =>
    request<CompatMatrix>("POST", `/api/projects/${q(projectId)}/compat/${q(matrixId)}/cancel`),
  async deleteCompat(projectId, matrixId) {
    await request<void>("DELETE", `/api/projects/${q(projectId)}/compat/${q(matrixId)}`);
  },
};

let current: ReposApi = http;
let version = 0;
const listeners = new Set<() => void>();

// Dev only: `#/preview/repos` installs the mock so the screens can be seen before the routes exist. In a production build the
// flag is false, this branch is dead code and the mock is never emitted.
if (__ORBYN_PREVIEWS__ && typeof location !== "undefined" && location.hash.startsWith("#/preview/repos")) {
  void loadDevMock<{ createReposMock(options: { delayMs: number }): ReposApi }>("repos").then((module) => {
    if (module) setReposApi(module.createReposMock({ delayMs: 300 }));
  });
}

export const reposApi = (): ReposApi => current;

/** Tests and the dev-only preview install the mock here; `null` puts the real client back. */
export function setReposApi(next: ReposApi | null): void {
  current = next ?? http;
  offered = null;
  version += 1;
  for (const listener of listeners) listener();
}

/** Changes when the client is swapped, so a screen reads again from the new one. */
export function useApiVersion(): number {
  const [seen, setSeen] = useState(version);
  useEffect(() => {
    const listener = () => setSeen(version);
    listeners.add(listener);
    listener();
    return () => { listeners.delete(listener); };
  }, []);
  return seen;
}

/** The project's repositories; `view` is `null` while loading, on error, and when the service reports none at all. */
export function useRepos(projectId: string): {
  view: ReposView | null;
  settled: boolean;
  loading: boolean;
  error: ApiFailure | null;
  reload(): void;
  scopeKey: string;
} {
  const seen = useApiVersion();
  const scopeKey = `repos:${projectId}:${seen}`;
  const read = useAsync(scopeKey, async (signal) => {
    try {
      return { scopeKey, view: await reposApi().list(projectId, signal), error: null as ApiFailure | null };
    } catch (failure) {
      if (isAbortError(failure)) throw failure;
      return { scopeKey, view: null, error: toFailure(failure) };
    }
  });
  const mine = read.status === "ready" && read.data.scopeKey === scopeKey;
  const loading = !mine || read.refreshing;
  const error = mine && !read.refreshing ? read.data.error : null;
  return { view: mine ? read.data.view : null, settled: mine && !read.refreshing, loading, error, reload: read.reload, scopeKey };
}

/**
 * The repositories one thread works in; `repos` is `null` while loading, for a thread in one repository or none, and when the
 * service reports none. `settled` is false until this thread's read answers, so a caller that must not act on a list it has not
 * read yet can wait for it: the palette's file search would otherwise read the primary while the list is on its way. A failed
 * read settles too, with `null`. The answer is kept with the thread it belongs to, so switching threads shows nothing of the old
 * thread's list while the new thread's read is on its way: a multi-repository thread's chooser and tree are not drawn for an
 * ordinary one.
 */
export function useThreadRepos(threadId: string, refreshKey = 0, enabled = true): { repos: ThreadRepo[] | null; settled: boolean; failed: boolean; reload(): void } {
  const version = useApiVersion();
  const project = useWorkspace((state) => state.threads[threadId]?.project_id);
  const key = JSON.stringify(["repos", project, threadId, version, refreshKey]);
  const [held, setHeld] = useState<{ key: string; repos: ThreadRepo[] | null; settled: boolean; failed: boolean } | null>(null);
  const read = useCallback((fresh = true) => {
    // Off: nothing is asked (a panel that needs the names only while a repository's file is open).
    if (!enabled) return () => undefined;
    const abort = new AbortController();
    readChatHint(key,
      () => reposApi().threadRepos(threadId, abort.signal), (rows) => rows?.length === 0, () => [], abort.signal, fresh).then(
      (next) => { if (!abort.signal.aborted) setHeld({ key, repos: next, settled: true, failed: false }); },
      () => { if (!abort.signal.aborted) setHeld({ key, repos: null, settled: true, failed: true }); },
    );
    return () => abort.abort();
  }, [threadId, key, enabled]);
  useEffect(() => read(false), [read]);
  const mine = enabled && held?.key === key ? held : null;
  return { repos: mine?.repos ?? null, settled: mine?.settled === true, failed: mine?.failed === true, reload: read };
}

/** The thread's task folder; `folder` is `null` while loading, for a thread with none, and when the service has no such route. */
export function useTaskFolder(threadId: string, refreshKey = 0): TaskFolder | null {
  const version = useApiVersion();
  const [folder, setFolder] = useState<TaskFolder | null>(null);
  useEffect(() => {
    const abort = new AbortController();
    setFolder(null);
    reposApi().taskFolder(threadId, abort.signal).then((next) => { if (!abort.signal.aborted) setFolder(next); }, () => { if (!abort.signal.aborted) setFolder(null); });
    return () => abort.abort();
  }, [threadId, version, refreshKey]);
  return folder;
}
