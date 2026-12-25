import { ApiFailure, request, type RequestOptions } from "./client";
import { readPreferences } from "./preferences";
import type {
  AskedAboutStop,
  ForgeStatus,
  MergePull,
  PullBulkResult,
  PullCandidate,
  PullCheck,
  PullCheckLog,
  PullCheckout,
  PullConversation,
  PullDetailsRequest,
  PullDetailsResponse,
  PullFile,
  PullGuideState,
  PullList,
  PullRequest,
  PullRequestDetail,
  PullStack,
  PullTimelineEvent,
  PullWatch,
  ReviewLineComment,
  UpdatePull,
  Thread,
} from "./types";
import type { PullWorkItems } from "../generated/PullWorkItems";
import type { SetPullWorkItem } from "../generated/SetPullWorkItem";
import type { SubmitReview } from "../generated/SubmitReview";
import type { AddPullComment } from "../generated/AddPullComment";
import type { Wired } from "./types";
import type { PullRevision } from "../generated/PullRevision";
import type { BranchAction } from "../generated/BranchAction";
import type { BranchDetail } from "../generated/BranchDetail";
import type { GitActionResult } from "../generated/GitActionResult";
import type { PullChangeBreakdown } from "../generated/PullChangeBreakdown";
import type { RepoRow } from "../generated/RepoRow";
import type { ReposView } from "../generated/ReposView";
import type { ExplorerWorktrees } from "../generated/ExplorerWorktrees";
import type { DismissLinkSuggestion } from "../generated/DismissLinkSuggestion";
import type { ThreadLinkSuggestion } from "../generated/ThreadLinkSuggestion";

const q = encodeURIComponent;
/** `?repo_id=` for a repository other than the primary; nothing when there is none, so single-repository calls are unchanged. */
const repoQuery = (repoId?: string) => (repoId ? `?repo_id=${q(repoId)}` : "");
/** One pull request's path, and the query that names its repository (`repo_id`, nothing for the primary) with any other parameter. */
const base = (projectId: string, number: number) => `/api/projects/${q(projectId)}/pulls/${number}`;
const withQuery = (path: string, repoId?: string, ...extra: string[]) => {
  const parts = [...extra, ...(repoId ? [`repo_id=${q(repoId)}`] : [])];
  return parts.length ? `${path}?${parts.join("&")}` : path;
};

const forcedReads = new Set<() => void>();
/** Told when a list read the person forced (a Refresh) has landed, so another screen showing the list can read it again. */
export const onForcedPullsList = (listener: () => void) => {
  forcedReads.add(listener);
  return () => void forcedReads.delete(listener);
};

export const pullsApi = {
  /** `rescan` asks the forge programs again, for a Refresh the person pressed. */
  forges: (signal?: AbortSignal, rescan = false) => request<ForgeStatus[]>("GET", `/api/forges${rescan ? "?rescan=true" : ""}`, undefined, signal),
  list: (state: string, query: string, signal?: AbortSignal, options?: RequestOptions, force = false) => {
    const read = request<PullList>("GET", `/api/pulls?state=${q(state)}&q=${q(query)}${force ? "&refresh=1" : ""}`, undefined, signal, options);
    if (force) void read.then(() => forcedReads.forEach((listener) => listener()), () => undefined);
    return read;
  },
  /**
   * What the base list leaves out (reviewers, the viewer's review, comment totals, when
   * opened), for rows already shown, so the list paints first. Pass `fresh` only for a
   * refresh the person started; background refreshes reuse what is known.
   */
  details: (body: PullDetailsRequest, signal?: AbortSignal) =>
    request<PullDetailsResponse>("POST", "/api/pulls/details", body, signal),
  /** A branch as its forge sees it: whether origin has it and the pull request that already comes from it, `null` when none does (`pr-detail-none`). */
  branchDetail: (projectId: string, branch: string, signal?: AbortSignal, repoId?: string) =>
    request<BranchDetail>("GET", `/api/projects/${q(projectId)}/branches/detail?branch=${q(branch)}${repoId ? `&repo_id=${q(repoId)}` : ""}`, undefined, signal),
  /** Push a branch and open a pull request from it, with no thread involved (`pr-detail-none`). Each phase that ran is in the answer; a refused one is `ok: false`. */
  branchAction: (projectId: string, body: BranchAction, signal?: AbortSignal) =>
    request<GitActionResult>("POST", `/api/projects/${q(projectId)}/branches/action`, body, signal),
  detail: (projectId: string, number: number, signal?: AbortSignal, options?: RequestOptions, force = false, repoId?: string) =>
    request<PullRequestDetail>("GET", withQuery(base(projectId, number), repoId, ...(force ? ["refresh=1"] : [])), undefined, signal, options),
  checks: (projectId: string, number: number, signal?: AbortSignal, repoId?: string, force = false, expectedHead?: string) =>
    request<PullCheck[]>("GET", withQuery(`${base(projectId, number)}/checks`, repoId,
      ...(force ? ["refresh=1"] : []), ...(expectedHead ? [`expected_head=${q(expectedHead)}`] : [])), undefined, signal),
  checkLog: (projectId: string, number: number, check: string, signal?: AbortSignal, repoId?: string) =>
    request<PullCheckLog>("GET", withQuery(`${base(projectId, number)}/checks/log`, repoId, `check=${q(check)}`), undefined, signal),
  artifacts: (projectId: string, number: number, signal?: AbortSignal, repoId?: string) =>
    request<unknown>("GET", withQuery(`${base(projectId, number)}/artifacts`, repoId), undefined, signal),
  timeline: (projectId: string, number: number, signal?: AbortSignal, repoId?: string) =>
    request<PullTimelineEvent[]>("GET", withQuery(`${base(projectId, number)}/timeline`, repoId), undefined, signal),
  files: (projectId: string, number: number, signal?: AbortSignal, repoId?: string, force = false, expectedHead?: string) =>
    request<PullFile[]>("GET", withQuery(`${base(projectId, number)}/files`, repoId,
      ...(force ? ["refresh=1"] : []), ...(expectedHead ? [`expected_head=${q(expectedHead)}`] : [])), undefined, signal),
  /** The files by change kind, with the lines added and deleted. */
  breakdown: (projectId: string, number: number, signal?: AbortSignal, repoId?: string) =>
    request<PullChangeBreakdown>("GET", withQuery(`${base(projectId, number)}/breakdown`, repoId), undefined, signal),
  workItems: (projectId: string, number: number, signal?: AbortSignal, repoId?: string) =>
    request<PullWorkItems>("GET", withQuery(`${base(projectId, number)}/work-items`, repoId), undefined, signal),
  setWorkItem: (projectId: string, number: number, body: SetPullWorkItem, repoId?: string) =>
    request<PullWorkItems>("POST", withQuery(`${base(projectId, number)}/work-items`, repoId), body),
  /** Every thread of the project that links this pull request. */
  linkedThreads: (projectId: string, number: number, signal?: AbortSignal, repoId?: string) =>
    request<Thread[]>("GET", withQuery(`${base(projectId, number)}/linked-threads`, repoId), undefined, signal),
  revisions: (projectId: string, number: number, signal?: AbortSignal, repoId?: string) =>
    request<PullRevision[]>("GET", withQuery(`${base(projectId, number)}/revisions`, repoId), undefined, signal),
  commitFiles: (projectId: string, sha: string, signal?: AbortSignal, repoId?: string) =>
    request<PullFile[]>("GET", withQuery(`/api/projects/${q(projectId)}/commits/${q(sha)}/files`, repoId), undefined, signal),
  conversation: (projectId: string, number: number, signal?: AbortSignal, repoId?: string) =>
    request<PullConversation>("GET", withQuery(`${base(projectId, number)}/comments`, repoId), undefined, signal),
  comment: (projectId: string, number: number, body: string, replyTo?: string, repoId?: string, expectedHead?: string) =>
    request<void>("POST", withQuery(`${base(projectId, number)}/comments`, repoId), { body, ...(replyTo ? { reply_to: replyTo } : {}), ...(expectedHead ? { expected_head: expectedHead } : {}) } satisfies Wired<AddPullComment>),
  editComment: (projectId: string, number: number, comment: string, kind: string, body: string, repoId?: string) =>
    request<void>("PATCH", withQuery(`${base(projectId, number)}/comments/${q(comment)}`, repoId), { kind, body }),
  react: (projectId: string, number: number, comment: string, kind: string, content: string, repoId?: string) =>
    request<void>("POST", withQuery(`${base(projectId, number)}/comments/${q(comment)}/react`, repoId), { kind, content }),
  resolve: (projectId: string, number: number, thread: string, resolved: boolean, repoId?: string) =>
    request<void>("POST", withQuery(`${base(projectId, number)}/threads/${q(thread)}/resolve`, repoId), { resolved }),
  review: (projectId: string, number: number, event: string, body: string, comments: ReviewLineComment[] = [], repoId?: string, expectedHead?: string) =>
    request<void>("POST", withQuery(`${base(projectId, number)}/review`, repoId), { event, body, comments, ...(expectedHead ? { expected_head: expectedHead } : {}) } satisfies Wired<SubmitReview>),
  update: (projectId: string, number: number, change: UpdatePull, repoId?: string) =>
    request<void>("PATCH", withQuery(base(projectId, number), repoId), change),
  /** The account setting Remove agent credits on merge as it applies to the project; null where the service does not say. */
  creditsSetting: async (projectId: string, signal?: AbortSignal): Promise<boolean | null> => {
    const rows = await readPreferences(projectId, signal);
    const row = rows.find((one) => one.key === "remove_agent_credits_on_merge");
    return typeof row?.value === "boolean" ? row.value : null;
  },
  /**
   * The merge method the project merges with by default, with the project's own override applied; null
   * for Settings' Ask and for a service that does not list the setting.
   */
  mergeMethodSetting: async (projectId: string, signal?: AbortSignal): Promise<string | null> => {
    const rows = await readPreferences(projectId, signal);
    const value = rows.find((one) => one.key === "pull_request_merge_method")?.value;
    return value === "merge" || value === "squash" || value === "rebase" ? value : null;
  },
  merge: (projectId: string, number: number, options: MergePull, repoId?: string) =>
    request<void>("POST", withQuery(`${base(projectId, number)}/merge`, repoId), options),
  action: (projectId: string, number: number, action: string, repoId?: string) =>
    request<void>("POST", withQuery(`${base(projectId, number)}/action`, repoId), { action }),
  work: (projectId: string, number: number, engine: string, repoId?: string) =>
    request<{ id: string }>("POST", withQuery(`${base(projectId, number)}/work`, repoId), { engine }),
  guide: (projectId: string, number: number, signal?: AbortSignal, repoId?: string) =>
    request<PullGuideState>("GET", withQuery(`${base(projectId, number)}/guide`, repoId), undefined, signal),
  writeGuide: (projectId: string, number: number, engine: string, repoId?: string) =>
    request<{ id: string }>("POST", withQuery(`${base(projectId, number)}/guide`, repoId), { engine }),
  askAboutStop: (projectId: string, number: number, engine: string, stop: number, repoId?: string) =>
    request<AskedAboutStop>("POST", withQuery(`${base(projectId, number)}/guide/ask`, repoId), { engine, stop }),
  checkout: (projectId: string, number: number, worktree: boolean, repoId?: string) =>
    request<PullCheckout>("POST", withQuery(`${base(projectId, number)}/checkout`, repoId), { worktree }),
  setViewed: (projectId: string, number: number, paths: string[], viewed: boolean, repoId?: string, scope?: { expected_head: string; viewed_scope: string }) =>
    request<void>("POST", withQuery(`${base(projectId, number)}/viewed`, repoId), { paths, viewed, ...scope }),
  reviewerCandidates: (projectId: string, signal?: AbortSignal, repoId?: string) =>
    request<PullCandidate[]>("GET", withQuery(`/api/projects/${q(projectId)}/pulls/reviewers`, repoId), undefined, signal),
  labelCandidates: (projectId: string, signal?: AbortSignal, repoId?: string) =>
    request<PullCandidate[]>("GET", withQuery(`/api/projects/${q(projectId)}/pulls/labels`, repoId), undefined, signal),
  setReviewers: (projectId: string, number: number, add: string[], remove: string[], repoId?: string) =>
    request<void>("POST", withQuery(`${base(projectId, number)}/reviewers`, repoId), { add, remove }),
  setLabels: (projectId: string, number: number, add: string[], remove: string[], repoId?: string) =>
    request<void>("POST", withQuery(`${base(projectId, number)}/labels`, repoId), { add, remove }),
  approveWorkflow: (projectId: string, run: number, repoId?: string) =>
    request<void>("POST", withQuery(`/api/projects/${q(projectId)}/workflows/${run}/approve`, repoId)),
  rerunCheck: (projectId: string, number: number, check: string, repoId?: string) =>
    request<void>("POST", withQuery(`${base(projectId, number)}/checks/rerun`, repoId), { check }),
  projectWorktrees: (projectId: string, repoId?: string, signal?: AbortSignal) =>
    request<ExplorerWorktrees>("GET", withQuery(`/api/projects/${q(projectId)}/worktrees`, repoId), undefined, signal),
  closeMany: (projectId: string, numbers: number[]) =>
    request<PullBulkResult[]>("POST", `/api/projects/${q(projectId)}/pulls/close`, { numbers }),
  stack: (projectId: string, number: number, signal?: AbortSignal, repoId?: string) =>
    request<PullStack>("GET", withQuery(`${base(projectId, number)}/stack`, repoId), undefined, signal),
  stackAction: (projectId: string, number: number, action: string, method?: string, repoId?: string) =>
    request<PullBulkResult[]>("POST", withQuery(`${base(projectId, number)}/stack`, repoId), { action, ...(method ? { method } : {}) }),
  /** One project's pull requests; `repoId` lists one repository of it, absent is the project's own. */
  projectPulls: (projectId: string, query: string, signal?: AbortSignal, repoId?: string, state = "open", force = false) =>
    request<PullRequest[]>(
      "GET",
      `/api/projects/${q(projectId)}/pulls?state=${q(state)}&q=${q(query)}${repoId ? `&repo_id=${q(repoId)}` : ""}${force ? "&refresh=1" : ""}`,
      undefined,
      signal,
    ),
  /** Repositories registered on one project (`[]` when single-repo or multi-repo flag is off). */
  async projectRepos(projectId: string, signal?: AbortSignal): Promise<RepoRow[]> {
    try {
      const view = await request<ReposView>("GET", `/api/projects/${q(projectId)}/repos`, undefined, signal);
      return typeof view === "object" && view !== null && Array.isArray(view.repositories) ? view.repositories : [];
    } catch (error) {
      if (error instanceof ApiFailure && error.status === 404) return [];
      throw error;
    }
  },
  /** The thread's pull requests. `repoId` picks one repository of a multi-repository thread; absent is the primary and sends no parameter. */
  linked: (threadId: string, signal?: AbortSignal, repoId?: string) =>
    request<PullRequest[]>("GET", `/api/threads/${q(threadId)}/pulls${repoQuery(repoId)}`, undefined, signal),
  refreshLinked: (threadId: string, repoId?: string) =>
    request<PullRequest[]>("POST", `/api/threads/${q(threadId)}/pulls/refresh${repoQuery(repoId)}`),
  link: (threadId: string, number: number, repoId?: string) =>
    request<void>("POST", `/api/threads/${q(threadId)}/pulls${repoQuery(repoId)}`, { number }),
  unlink: (threadId: string, number: number, repoId?: string) =>
    request<void>("DELETE", `/api/threads/${q(threadId)}/pulls/${number}${repoQuery(repoId)}`),
  /** A review of one of the thread's pull requests, in the repository `repoId` names (absent: the primary). */
  threadReview: (threadId: string, number: number, event: string, body: string, repoId?: string, expectedHead?: string) =>
    request<void>("POST", `/api/threads/${q(threadId)}/pulls/${number}/review${repoQuery(repoId)}`, { event, body, comments: [], expected_head: expectedHead }),
  threadMerge: (threadId: string, number: number, options: MergePull, repoId?: string) =>
    request<void>("POST", `/api/threads/${q(threadId)}/pulls/${number}/merge${repoQuery(repoId)}`, options),
  /** The thread's watches in one repository of a multi-repository thread; absent is its primary and sends no parameter. */
  watches: (threadId: string, signal?: AbortSignal, repoId?: string) =>
    request<PullWatch[]>("GET", `/api/threads/${q(threadId)}/watches${repoQuery(repoId)}`, undefined, signal),
  watch: (threadId: string, number: number, repoId?: string) =>
    request<void>("POST", `/api/threads/${q(threadId)}/pulls/${number}/watch${repoQuery(repoId)}`),
  unwatch: (threadId: string, number: number, repoId?: string) =>
    request<void>("DELETE", `/api/threads/${q(threadId)}/pulls/${number}/watch${repoQuery(repoId)}`),
  /** Unlinked pull requests and issues observed during the thread's runs. */
  linkSuggestions: (threadId: string, signal?: AbortSignal) =>
    request<ThreadLinkSuggestion[]>("GET", `/api/threads/${q(threadId)}/link-suggestions`, undefined, signal),
  dismissLinkSuggestion: (threadId: string, body: DismissLinkSuggestion) =>
    request<void>("POST", `/api/threads/${q(threadId)}/link-suggestions/dismiss`, body),
};

/**
 * The per-pull-request calls of one repository of a project: the same calls, each naming `repoId`. A pull request
 * number belongs to one repository, so a page about a second repository's pull request reads and writes through
 * this. With no repository it is `pullsApi` itself, so a project's own repository sends exactly what it always did.
 */
export const pullsIn = (repoId?: string, expectedHead?: string): typeof pullsApi => {
  if (!repoId && !expectedHead) return pullsApi;
  const a = pullsApi;
  return {
    ...a,
    detail: (project, number, signal, options, force) => a.detail(project, number, signal, options, force, repoId),
    checks: (project, number, signal, _repo, ...options) => a.checks(project, number, signal, repoId, ...options),
    checkLog: (project, number, check, signal) => a.checkLog(project, number, check, signal, repoId),
    artifacts: (project, number, signal) => a.artifacts(project, number, signal, repoId),
    timeline: (project, number, signal) => a.timeline(project, number, signal, repoId),
    files: (project, number, signal, _repo, force, ...options) => a.files(project, number, signal, repoId, force, ...options),
    breakdown: (project, number, signal) => a.breakdown(project, number, signal, repoId),
    workItems: (project, number, signal) => a.workItems(project, number, signal, repoId),
    setWorkItem: (project, number, body) => a.setWorkItem(project, number, body, repoId),
    linkedThreads: (project, number, signal) => a.linkedThreads(project, number, signal, repoId),
    revisions: (project, number, signal) => a.revisions(project, number, signal, repoId),
    commitFiles: (project, sha, signal) => a.commitFiles(project, sha, signal, repoId),
    conversation: (project, number, signal) => a.conversation(project, number, signal, repoId),
    comment: (project, number, body, replyTo, _repo, displayedHead) => a.comment(project, number, body, replyTo, repoId, expectedHead ?? displayedHead),
    editComment: (project, number, comment, kind, body) => a.editComment(project, number, comment, kind, body, repoId),
    react: (project, number, comment, kind, content) => a.react(project, number, comment, kind, content, repoId),
    resolve: (project, number, thread, resolved) => a.resolve(project, number, thread, resolved, repoId),
    review: (project, number, event, body, comments, _repo, displayedHead) => a.review(project, number, event, body, comments, repoId, expectedHead ?? displayedHead),
    update: (project, number, change) => a.update(project, number, change, repoId),
    merge: (project, number, options) => a.merge(project, number, options, repoId),
    action: (project, number, action) => a.action(project, number, action, repoId),
    work: (project, number, engine) => a.work(project, number, engine, repoId),
    guide: (project, number, signal) => a.guide(project, number, signal, repoId),
    writeGuide: (project, number, engine) => a.writeGuide(project, number, engine, repoId),
    askAboutStop: (project, number, engine, stop) => a.askAboutStop(project, number, engine, stop, repoId),
    checkout: (project, number, worktree) => a.checkout(project, number, worktree, repoId),
    setViewed: (project, number, paths, viewed, _repo, ...options) => a.setViewed(project, number, paths, viewed, repoId, ...options),
    reviewerCandidates: (project, signal) => a.reviewerCandidates(project, signal, repoId),
    labelCandidates: (project, signal) => a.labelCandidates(project, signal, repoId),
    setReviewers: (project, number, add, remove) => a.setReviewers(project, number, add, remove, repoId),
    setLabels: (project, number, add, remove) => a.setLabels(project, number, add, remove, repoId),
    approveWorkflow: (project, run) => a.approveWorkflow(project, run, repoId),
    rerunCheck: (project, number, check) => a.rerunCheck(project, number, check, repoId),
    // The batched read names the repository on each entry, as the single reads name it in the query.
    details: (body, signal) => a.details({ ...body, pulls: body.pulls.map((pull) => ({ ...pull, repo_id: repoId })) }, signal),
    stack: (project, number, signal) => a.stack(project, number, signal, repoId),
    stackAction: (project, number, action, method) => a.stackAction(project, number, action, method, repoId),
  };
};
