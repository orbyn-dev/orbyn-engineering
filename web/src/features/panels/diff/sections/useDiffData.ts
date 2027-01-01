import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { FileDiff } from "../../../../api/types";
import { isAbortError, toFailure, useAsync } from "../../../../lib/useAsync";
import { listedCurrent } from "../../../../product/git/branchList";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { chooseRepo, plain, threadWireRepoId, type usePickedRepo, type useThreadRepos } from "../../../repos";
import { useOnBranchChange } from "../../../workspace";
import { ApiFailure, api, pullsApi } from "../../api";
import type { RepoFile } from "../ChangedFiles";
import type { DiffSource } from "../ChangesHeader";
import type { DiffBookmark } from "../diffBookmark";
import type { TurnTotals } from "../pickers";

export interface FailedRepoDiff {
  repo_id: string;
  name: string;
  message: string;
}

export interface GroupedDiffResult {
  files: RepoFile[];
  failedRepos: FailedRepoDiff[];
}

const EMPTY_FILES: RepoFile[] = [];
const EMPTY_FAILED_REPOS: FailedRepoDiff[] = [];

export interface UseDiffDataArgs {
  threadId: string;
  version: number;
  source: DiffSource;
  setSource: (next: DiffSource) => void;
  resume: DiffBookmark | null;
  threadRepos: ReturnType<typeof useThreadRepos>;
  choice: ReturnType<typeof usePickedRepo>;
  turnPickerOpen: boolean;
}

export function useDiffData({
  threadId,
  version,
  source,
  setSource,
  resume,
  threadRepos,
  choice,
  turnPickerOpen,
}: UseDiffDataArgs) {
  const repoId = choice.repoId;
  const repoSuffix = repoId === undefined ? "" : `:${repoId}`;
  const checkpoints = useAsync(
    `checkpoints:${threadId}:${source === "turn" ? version : "off"}`,
    (signal) => api.checkpoints(threadId, signal),
    { enabled: source === "turn" },
  );
  const turns = useMemo(() => checkpoints.data ?? [], [checkpoints.data]);
  const [pickedRun, setPickedRun] = useState<string | null>(resume?.pickedRun ?? null);
  useEffect(() => {
    if (source !== "turn" || checkpoints.status !== "ready") return;
    if (pickedRun && !turns.some((turn) => turn.run_id === pickedRun)) {
      setPickedRun(null);
    }
  }, [source, checkpoints.status, turns, pickedRun]);
  const latestRun = (pickedRun && turns.some((turn) => turn.run_id === pickedRun) ? pickedRun : turns.at(-1)?.run_id) ?? null;
  // What each turn changed, for the turn picker's rows. One summary read sums the turn over the thread's trusted repositories;
  // a turn with no readable repository shows no totals and repositories not counted are named by the row.
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id ?? "");
  const totalsRepos = threadRepos.repos;
  const turnIds = turns.map((turn) => turn.run_id).join(",");
  const totalsReposKey = totalsRepos ? totalsRepos.map((repo) => `${repo.repo_id}${repo.trusted ? "" : "!"}`).join(",") : "";
  const totalsKey = `turn-totals:${threadId}:${version}:${turnIds}:${totalsReposKey}`;
  // Fetch per-turn totals lazily when the Turn picker is actually opened, and latch the current key so
  // closing/reopening the picker or unrelated re-renders do not re-fetch unchanged turns.
  const [openedTotalsKey, setOpenedTotalsKey] = useState<string | null>(null);
  const totalsEnabled = source === "turn" && turns.length > 0 && (turnPickerOpen || openedTotalsKey === totalsKey);
  useEffect(() => {
    if (source !== "turn") {
      if (openedTotalsKey !== null) setOpenedTotalsKey(null);
      return;
    }
    if (turnPickerOpen && turns.length > 0 && openedTotalsKey !== totalsKey) {
      setOpenedTotalsKey(totalsKey);
    }
  }, [source, turnPickerOpen, turns.length, totalsKey, openedTotalsKey]);
  const totals = useAsync(totalsKey, async (signal): Promise<(TurnTotals | null)[]> => {
    if (source !== "turn" || turns.length === 0) return Promise.resolve([]);
    const sumOf = (files: FileDiff[]) => ({ added: files.reduce((sum, file) => sum + file.additions, 0), removed: files.reduce((sum, file) => sum + file.deletions, 0), files: files.length });
    try {
      // One lightweight summary read answers every turn and repository; omitted turns have no readable diff.
      const summary = await api.turnTotals(threadId, signal);
      const byRun = new Map(summary.map((one) => [one.run_id, one]));
      return turns.map((turn) => {
        const one = byRun.get(turn.run_id);
        return one ? { added: one.added, removed: one.removed, files: one.files, ...(one.skipped ? { skipped: one.skipped } : {}) } : null;
      });
    } catch (error) {
      if (isAbortError(error)) throw error;
      if (!(error instanceof ApiFailure) || (error.status !== 404 && error.status !== 405)) return turns.map(() => null);
      // A service without the summary route keeps the per-turn reads.
      return Promise.all(turns.map(async (turn): Promise<TurnTotals | null> => {
        const scope = `turn&run=${encodeURIComponent(turn.run_id)}`;
        if (!totalsRepos || totalsRepos.length === 0) return api.diff(threadId, signal, scope).then(sumOf, () => null);
        const reads = await Promise.all(totalsRepos.filter((repo) => repo.trusted).map((repo) =>
          api.diff(threadId, signal, scope, threadWireRepoId(totalsRepos, repo.repo_id)).then(sumOf, () => null)));
        const counted = reads.filter((one): one is NonNullable<typeof one> => one !== null);
        if (counted.length === 0) return null;
        return { added: counted.reduce((sum, one) => sum + one.added, 0), removed: counted.reduce((sum, one) => sum + one.removed, 0), files: counted.reduce((sum, one) => sum + one.files, 0), skipped: totalsRepos.length - counted.length };
      }));
    }
  }, { enabled: totalsEnabled });
  const thread = useWorkspace((state) => state.threads[threadId]);
  // The chosen repository's linked pull request: a link in another repository is not this one's, so the footer offers
  // Create pull request per repository, and leaves it off only where this repository already has one.
  const linkedPulls = useAsync(`diff-linked:${threadId}${repoSuffix}`, (signal) =>
    repoId === undefined ? pullsApi.linked(threadId, signal) : pullsApi.linked(threadId, signal, repoId));
  // The same read the header's Git menu uses: a checkout that can't answer Git questions hides what needs Git.
  const branches = useAsync(`git-branches:${threadId}`, (signal) => api.branches(threadId, signal));
  // The chosen repository's own branches, for the base and commit pickers; the primary's read above is the one used when none is chosen.
  const chosenBranches = useAsync(`git-branches:${threadId}${repoSuffix}`, (signal) => repoId === undefined ? Promise.resolve(null) : api.branches(threadId, signal, repoId));
  const pairBranches = repoId === undefined ? (branches.status === "ready" ? branches.data : null) : chosenBranches.status === "ready" ? chosenBranches.data : null;
  // Git availability is the chosen repository's question: a primary checkout that cannot answer it must not hide the
  // offer for another repository that can. With none chosen, the primary's read is the one that decides.
  const gitAvailable = repoId === undefined ? branches.status !== "error" : chosenBranches.status !== "error";
  const canCreate = gitAvailable && linkedPulls.status === "ready" && linkedPulls.data.length === 0;
  const commits = useAsync(`commits:${threadId}:${source}${repoSuffix}`, (signal) =>
    source === "commit" ? (repoId === undefined ? api.commits(threadId, signal) : api.commits(threadId, signal, repoId)) : Promise.resolve([]),
  );
  const [picked, setPicked] = useState<string | null>(resume?.picked ?? null);
  const commitReveal = useUi((state) => state.commitReveal);
  useEffect(() => {
    if (!commitReveal) return;
    setSource("commit");
    setPicked(commitReveal.sha);
    // A commit named by a link is the primary repository's.
    chooseRepo(threadId, null);
  }, [commitReveal, threadId, setSource]);
  const sha = picked ?? commits.data?.[0]?.sha ?? null;
  const [pickedBase, setPickedBase] = useState<string | null>(resume?.pickedBase ?? null);
  // A base or commit belongs to the repository it was picked in.
  const seenRepo = useRef(repoId);
  useEffect(() => {
    if (seenRepo.current === repoId) return;
    seenRepo.current = repoId;
    // A commit a link just revealed is the primary's own and stays.
    if (commitReveal && picked === commitReveal.sha) return;
    setPickedBase(null);
    setPicked(null);
  }, [repoId, commitReveal, picked]);
  const base = pickedBase ?? thread?.worktree?.base ?? "main";
  // The branch-ahead check compares the selected repository against the base that repository's worktree was cut from,
  // which the service serves per repository (`ThreadRepo.base_branch`, migration 90). A repository stored before that
  // column has none (null), so it keeps the base above: the picked one, the thread's worktree base, or main. An
  // ordinary thread has no repositories and keeps that base too.
  const aheadBase = choice.selected?.base_branch ?? base;
  const scope =
    source === "turn"
      ? latestRun
        ? `turn&run=${encodeURIComponent(latestRun)}`
        : null
      : source === "branch"
        ? `branch&base=${encodeURIComponent(base)}`
        : source === "commit"
          ? sha
            ? `commit&sha=${encodeURIComponent(sha)}`
            : null
          : source;
  // Which diff a comment was made on, so it shows only there.
  const origin =
    source === "turn" ? `diff:turn:${latestRun ?? ""}`
      : source === "branch" ? `diff:branch:${base}`
        : source === "commit" ? `diff:commit:${sha ?? ""}`
          : `diff:${source}`;
  // The project's own folder is the primary repository and its id is the project's: its reads and writes leave `repo_id` out.
  // The service answers one repository's files per read (`?repo_id=`), and a file carries no repository of its own. So a thread in
  // several repositories reads once per repository and marks each file with the repository it came from; any other thread reads once.
  const repoList = threadRepos.repos;
  const repoKey = repoList ? repoList.map((repo) => `${repo.repo_id}${repo.trusted ? "" : "!"}`).join(",") : "";
  const diff = useAsync(`diff:${threadId}:${scope ?? "none"}:${repoKey}${source === "commit" || source === "branch" ? repoSuffix || ":primary" : ""}`, async (signal): Promise<GroupedDiffResult> => {
    if (!scope) return { files: [], failedRepos: [] };
    if (!repoList || repoList.length === 0) return { files: await api.diff(threadId, signal, scope), failedRepos: [] };
    // An untrusted repository reports no changes and its reads are refused (`409 repo_untrusted`): it is not read. A commit or a
    // branch comparison is one repository's, so those scopes read only the repository the pickers are on.
    const only = (source === "commit" || source === "branch") && choice.selected ? choice.selected.repo_id : null;
    const targets = repoList.filter((repo) => repo.trusted && (only === null || repo.repo_id === only));
    const reads = await Promise.allSettled(targets.map(async (repo) => {
      const files = await api.diff(threadId, signal, scope, threadWireRepoId(repoList, repo.repo_id));
      return files.map((file): RepoFile => ({ ...file, repo_id: repo.repo_id }));
    }));
    const aborted = reads.find((read): read is PromiseRejectedResult => read.status === "rejected" && isAbortError(read.reason));
    if (aborted) throw aborted.reason;
    // The thread's Changes fail completely only when every queried repository failed to read.
    const failed = reads.find((read): read is PromiseRejectedResult => read.status === "rejected");
    if (failed && reads.every((read) => read.status === "rejected")) throw failed.reason;
    const files = reads.flatMap((read) => (read.status === "fulfilled" ? read.value : []));
    const failedRepos = reads.flatMap((read, index): FailedRepoDiff[] => {
      if (read.status !== "rejected") return [];
      const repo = targets[index];
      if (!repo) return [];
      return [{ repo_id: repo.repo_id, name: plain(repo.name) || repo.repo_id, message: toFailure(read.reason).message }];
    });
    return { files, failedRepos };
  });
  const { reload } = diff;
  const diffFiles = diff.data?.files ?? EMPTY_FILES;
  const failedRepos = diff.data?.failedRepos ?? EMPTY_FAILED_REPOS;
  // Whether a pull request has anything to carry is the branch's question, not this view's:
  // a clean working tree after a commit, or Hide test files filtering a test-only change, still
  // leaves commits ahead of the base. The branch diff is read only where a pull could be made.
  const branchAhead = useAsync(`diff-branch-any:${threadId}:${aheadBase}:${canCreate}${repoSuffix}`, (signal) => {
    if (!canCreate) return Promise.resolve([]);
    const aheadScope = `branch&base=${encodeURIComponent(aheadBase)}`;
    return repoId === undefined ? api.diff(threadId, signal, aheadScope) : api.diff(threadId, signal, aheadScope, repoId);
  });
  // A branch switched outside the app: the branch list, the changes shown, the commits and the branch-ahead check are read again together.
  useOnBranchChange(thread, () => Promise.all([branches.refreshQuietly(), diff.refreshQuietly(), branchAhead.refreshQuietly(), commits.refreshQuietly()]), listedCurrent(branches));
  useEffect(() => {
    if (version > 0) reload();
  }, [version, reload]);

  const { reload: reloadRepos } = threadRepos;
  const { reload: reloadBranchAhead } = branchAhead;
  const { reload: reloadLinkedPulls } = linkedPulls;
  const { reload: reloadCommits } = commits;
  const refreshOnRepoChange = useCallback(() => {
    reloadRepos();
    reload();
    reloadBranchAhead();
    reloadLinkedPulls();
    if (source === "commit") reloadCommits();
  }, [reloadRepos, reload, reloadBranchAhead, reloadLinkedPulls, reloadCommits, source]);

  return {
    repoId,
    projectId,
    thread,
    turns,
    checkpointsStatus: checkpoints.status,
    pickedRun,
    setPickedRun,
    latestRun,
    totals,
    pairBranches,
    canCreate,
    commits,
    picked,
    setPicked,
    sha,
    pickedBase,
    setPickedBase,
    base,
    scope,
    origin,
    diff,
    diffFiles,
    failedRepos,
    refreshOnRepoChange,
    branchAhead,
  };
}
