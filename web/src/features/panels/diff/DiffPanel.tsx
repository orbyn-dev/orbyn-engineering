import { useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { toFailure } from "../../../lib/useAsync";
import { useWorkspace } from "../../../product/state/workspace";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useResolvedThreadPath } from "../../../product/composer/useResolvedThreadPath";
import { openThreadFileInCode } from "../files/openInEditor";
import { ChangedFiles, fileKey, type RepoFile } from "./ChangedFiles";
import { useHunkActions } from "./useHunkActions";
import { ChangesHeader, DIFF_SOURCES, NARROW, WIDE, type ComparePair, type DiffSource } from "./ChangesHeader";
import type { DiffBookmark } from "./diffBookmark";
import { FileView } from "./FileView";
import { FindBar } from "./FindBar";
import { commitItems, turnCaption, turnItems } from "./pickers";
import type { RestoreTurnIdentity } from "./RestoreFilesDialog";
import { plain, RepoChooser, repoLabel, usePickedRepo, useThreadRepos } from "../../repos";
import { findHits, SemDiffModeToggle, SemDiffView, shownLimit, type DiffViewMode } from "../../../product/diff";
import { viewportBounds } from "../../../ui/usePopover";
import { FILE_CAP, JjChange, linesOf, pickerWidth, Placeholders, TEST_FILE } from "./sections/DiffHelpers";
import { useDiffData } from "./sections/useDiffData";
import { useDiffBookmark } from "./sections/useDiffBookmark";
import { DiffConflictBanner, DiffEmptyOrError, DiffFooterAndDialogs, DiffHunkAlerts, DiffPartialReadBanner, DiffPickerMenu } from "./sections/DiffBanners";

type DiffPanelProps = { threadId: string; bookmark?: RefObject<DiffBookmark | null> };

export function DiffPanel({ threadId, bookmark }: DiffPanelProps) {
  const version = useThreadLogs((state) => state.diffVersion[threadId] ?? 0);
  // A thread in several repositories groups its files; any other thread gets nothing here and keeps one flat list.
  const threadRepos = useThreadRepos(threadId, version);
  // The repository the branch and commit pickers act on: the primary until another is chosen. An ordinary thread has no choice.
  const choice = usePickedRepo(threadId, threadRepos.repos, threadRepos.reload);
  // A saved branch or commit must never be read against a guessed primary while the repository list loads.
  const [restoringPosition] = useState(() => bookmark?.current?.threadId === threadId);
  if (restoringPosition && !threadRepos.settled) return <Placeholders />;
  return <DiffContent key={threadId} {...{ threadId, bookmark, version, threadRepos, choice }} />;
}

function DiffContent({ threadId, bookmark, version, threadRepos, choice }: DiffPanelProps & {
  version: number;
  threadRepos: ReturnType<typeof useThreadRepos>;
  choice: ReturnType<typeof usePickedRepo>;
}) {
  const [resume] = useState(() => {
    const saved = bookmark?.current;
    return saved?.threadId === threadId && saved.repoId === choice.repoId ? saved : null;
  });
  const [source, setSource] = useState<DiffSource>(resume?.source ?? "worktree");
  const [viewMode, setViewMode] = useState<DiffViewMode>("line");
  const [semRefresh, setSemRefresh] = useState(0);
  // Where the turn or commit picker is open, under the header.
  const [pickerAt, setPickerAt] = useState<{ x: number; y: number } | null>(null);
  const turnPickerOpen = source === "turn" && pickerAt !== null;
  const {
    repoId, projectId, thread, turns, checkpointsStatus, pickedRun, setPickedRun, latestRun, totals,
    pairBranches, canCreate, commits, picked, setPicked, sha, pickedBase, setPickedBase,
    base, scope, origin, diff, diffFiles, failedRepos, refreshOnRepoChange, branchAhead,
  } = useDiffData({ threadId, version, source, setSource, resume, threadRepos, choice, turnPickerOpen });
  const { reload } = diff;

  const [restoreSession, setRestoreSession] = useState<{ target: RestoreTurnIdentity; invalidatedReason: string | null } | null>(null);
  const [creating, setCreating] = useState(false);
  // The repository the pull request dialog opened for. Held until it closes, so a repository read that fails while it is
  // open cannot move the submission to the primary repository or drop the note naming the one it acts on.
  const [creatingRepo, setCreatingRepo] = useState<{ id: string | undefined; repoId?: string; name: string } | undefined>(undefined);
  const openCreating = () => {
    setCreatingRepo(choice.selected ? { id: repoId, repoId: choice.selected.repo_id, name: repoLabel(choice.selected.name) } : undefined);
    setCreating(true);
  };

  const ignoreSpace = useUi((state) => state.diffIgnoreWhitespace);
  const hideTests = useUi((state) => state.diffHideTests);
  const collapsed = useUi((state) => state.diffFilesCollapsed);
  const reveal = useUi((state) => state.diffReveal);
  const resolved = useResolvedThreadPath(threadId, reveal ? { ...reveal, basis: "repository" } : null);
  const consume = useUi((state) => state.consumeDiffReveal);
  // The file on show is named by `fileKey` (repository and path), so two README.md files in different repositories are two files.
  const [pickedPath, setPickedPath] = useState<string | null>(collapsed && !resume?.collapsed ? null : resume?.path ?? null);
  const [filter, setFilter] = useState(resume?.filter ?? "");
  const [shownFully, setShownFully] = useState<ReadonlySet<string>>(() => new Set(resume?.full && resume.path ? [resume.path] : []));
  const [allFiles, setAllFiles] = useState(resume?.allFiles ?? false);
  const [findOpen, setFindOpen] = useState(false);
  const [needle, setNeedle] = useState("");
  const [hitAt, setHitAt] = useState(0);
  const [width, setWidth] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const findReturnFocus = useRef<HTMLElement | null>(null);
  const restoreFindFocus = useRef(false);
  const pendingActionFocus = useRef<{ kind: "retry" | "scope"; seenLoading: boolean; trigger: HTMLElement | null } | null>(null);

  useLayoutEffect(() => {
    if (findOpen || !restoreFindFocus.current) return;
    restoreFindFocus.current = false;
    const target = findReturnFocus.current;
    findReturnFocus.current = null;
    if (target?.isConnected) {
      target.focus();
      return;
    }
    const fallback =
      root.current?.querySelector<HTMLElement>('[role="group"][aria-label="Patch"]') ??
      root.current?.querySelector<HTMLElement>('[role="searchbox"], button');
    fallback?.focus();
  }, [findOpen]);

  const placePicker = (kind: "turn" | "commit") => {
    const head = root.current?.querySelector(".ch2")?.getBoundingClientRect();
    if (!head) return;
    const { scale } = viewportBounds();
    setPickerAt({
      x: Math.max(8 * scale, head.right - (pickerWidth(kind) + 8) * scale),
      y: head.bottom + 4 * scale,
    });
  };
  const openPicker = () => {
    if (source === "turn" || source === "commit") placePicker(source);
  };
  // Choosing Turn or Commit in the scope menu changes the scope and opens the list to pick which one.
  const pickSource = (next: DiffSource) => {
    pendingActionFocus.current = null;
    setSource(next);
    setPickerAt(null);
    if (next === "turn" || next === "commit") placePicker(next);
  };

  // The panel's own width decides the header's rows, where the list sits and whether Split is on offer.
  useLayoutEffect(() => {
    const element = root.current;
    if (!element) return;
    setWidth(element.getBoundingClientRect().width);
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => setWidth(entries[0]?.contentRect.width ?? 0));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const wide = width >= WIDE;
  const cwd = useWorkspace((state) => state.threads[threadId]?.cwd ?? "");
  const hunkActions = useHunkActions(threadId, cwd);
  // The trust prompt a refused hunk or line write offers; the write is never repeated by it.
  const [trusting, setTrusting] = useState<string | null>(null);
  const pushToast = useUi((state) => state.pushToast);

  const files = useMemo(() => {
    const kept = hideTests ? diffFiles.filter((file) => !TEST_FILE.test(file.path)) : diffFiles;
    // A conflict is listed first: it is the one thing that needs the person.
    return [...kept].sort((a, b) => Number(b.status === "conflicted") - Number(a.status === "conflicted"));
  }, [diffFiles, hideTests]);
  const conflicts = files.filter((file) => file.status === "conflicted").length;
  const listed = useMemo(() => {
    const wanted = filter.trim().toLowerCase();
    return wanted ? files.filter((file) => file.path.toLowerCase().includes(wanted)) : files;
  }, [files, filter]);
  // With Collapse all files, nothing is open until a file is picked from the list.
  const selectedPath = pickedPath && files.some((file) => fileKey(file) === pickedPath) ? pickedPath : collapsed ? null : files[0] ? fileKey(files[0]) : null;
  const selected = files.find((file) => fileKey(file) === selectedPath) ?? null;
  const selectedLines = useMemo(() => (selected ? linesOf(selected, ignoreSpace) : []), [selected, ignoreSpace]);

  // In a multi-repository thread the file header names the repository, so the diff always says whose README.md it shows.
  const repoNameOf = (file: RepoFile): string | undefined => {
    const repo = file.repo_id === undefined ? undefined : threadRepos.repos?.find((one) => one.repo_id === file.repo_id);
    return repo ? plain(repo.name) : undefined;
  };

  const wanted = needle.trim().toLowerCase();
  const hits = useMemo(
    () => (findOpen && wanted ? findHits(files.map((file) => {
      // Lines cut off or collapsed are not drawn, so find does not count them until Show anyway draws them.
      const lines = linesOf(file, ignoreSpace);
      return { path: fileKey(file), lines: lines.slice(0, shownLimit(lines.length, file.path, shownFully.has(fileKey(file)))) };
    }), wanted) : []),
    [findOpen, wanted, files, ignoreSpace, shownFully],
  );
  const hit = hits.length > 0 ? hits[Math.min(hitAt, hits.length - 1)] ?? null : null;
  // Turning Collapse all files on closes the file that was open.
  const previousList = useRef({ collapsed, source, filter });
  useEffect(() => {
    const previous = previousList.current;
    if (collapsed && !previous.collapsed) setPickedPath(null);
    if (previous.source !== source || previous.filter !== filter) setAllFiles(false);
    previousList.current = { collapsed, source, filter };
  }, [collapsed, source, filter]);
  // Stepping to a match in another file opens that file.
  // Only stepping to a match does this; picking another file in the list stays where the person put it.
  const hitKey = hit ? `${hit.path}:${hit.row}:${hit.start}` : "";
  const hitPath = hit?.path;
  useEffect(() => {
    if (hitPath) setPickedPath(hitPath);
  }, [hitKey, hitPath]);
  useEffect(() => setHitAt(0), [wanted]);

  useEffect(() => {
    if (!reveal) return;
    if (reveal.threadId !== threadId || useWorkspace.getState().threads[threadId]?.cwd !== reveal.cwd) consume(reveal.nonce);
  }, [reveal, threadId, resolved.key, consume]);

  useEffect(() => {
    const path = resolved.value?.repository_path;
    if (!path || !reveal || useUi.getState().diffReveal?.nonce !== reveal.nonce
      || useWorkspace.getState().threads[threadId]?.cwd !== reveal.cwd) return;
    // A revealed file opens in the list's view of it.
    const found = files.find((file) => file.path === path);
    if (found) {
      setPickedPath(fileKey(found));
      consume(reveal.nonce);
    }
  }, [reveal, resolved.value, files, consume, threadId]);

  const pair: ComparePair | null = pairBranches
    ? {
        base,
        head: pairBranches.find((branch) => branch.current)?.name ?? thread?.worktree?.branch ?? null,
        bases: [...new Set(pairBranches.filter((branch) => !branch.current).map((branch) => branch.name))],
        enabled: source === "branch",
        onBase: setPickedBase,
      }
    : null;
  const commitList = commits.data ?? [];
  const turnAt = latestRun ? turns.findIndex((turn) => turn.run_id === latestRun) : -1;
  // Turn and Commit compare something definite, so their pair names it and opens the picker.
  const pickerPair: ComparePair | null =
    source === "turn" && turnAt >= 0
      ? { base: turnAt > 0 ? `turn ${turnAt}` : "start", head: `turn ${turnAt + 1}`, bases: [], enabled: true, onBase: () => undefined, onOpen: openPicker }
      : source === "commit" && sha
        ? { base: `${sha.slice(0, 7)}^`, head: sha.slice(0, 7), bases: [], enabled: true, onBase: () => undefined, onOpen: openPicker }
        : null;
  const pickerItems = source === "turn"
    ? turnItems(turns, totals.data ?? [], latestRun, setPickedRun)
    : source === "commit" ? commitItems(commitList, sha, setPicked) : [];
  const scopeLabel = DIFF_SOURCES.find((entry) => entry.id === source)?.label ?? "";
  const loading = diff.status === "loading";
  const failed = diff.status === "error";
  const untrusted = failed && toFailure(diff.error).code === "folder_untrusted";
  const partialFailedRepos = !loading && !failed ? failedRepos : [];

  const isFocusLost = (active: Element | null) =>
    !active || active === document.body || active === document.documentElement || !active.isConnected;
  const armEmptyOrErrorFocus = (kind: "retry" | "scope") => {
    const active = document.activeElement;
    if (isFocusLost(active) || Boolean(root.current?.contains(active))) {
      pendingActionFocus.current = {
        kind,
        seenLoading: false,
        trigger: active instanceof HTMLElement ? active : null,
      };
    }
  };
  const retryDiff = () => {
    armEmptyOrErrorFocus("retry");
    reload();
  };
  const switchFromEmptyScope = (next: DiffSource) => {
    armEmptyOrErrorFocus("scope");
    setSource(next);
  };

  useLayoutEffect(() => {
    const pending = pendingActionFocus.current;
    if (!pending) return;
    if (loading || diff.refreshing) {
      pending.seenLoading = true;
      return;
    }
    const triggerGone = !pending.trigger || !pending.trigger.isConnected;
    if (pending.kind === "scope" ? !pending.seenLoading : !pending.seenLoading && !triggerGone) return;
    pendingActionFocus.current = null;
    if (!triggerGone || !isFocusLost(document.activeElement)) return;
    const target =
      root.current?.querySelector<HTMLElement>(".x2empty button.linkish") ??
      root.current?.querySelector<HTMLElement>('[role="group"][aria-label="Patch"]') ??
      root.current?.querySelector<HTMLElement>('input[aria-label="Filter files"]') ??
      root.current?.querySelector<HTMLElement>(".x2banner.err button") ??
      root.current?.querySelector<HTMLElement>('button[aria-label^="Scope:"]');
    target?.focus();
  }, [loading, diff.refreshing, failed, untrusted, source, files.length, partialFailedRepos.length, selectedPath, viewMode]);

  useDiffBookmark({
    bookmark, root, settled: threadRepos.settled, threadId, repoId, scope, source,
    pickedRun, picked, pickedBase, selectedPath, loading, failed, wide, shownFully, filter, allFiles, collapsed,
  });

  const added = files.reduce((sum, file) => sum + file.additions, 0);
  const removed = files.reduce((sum, file) => sum + file.deletions, 0);
  // Nothing changed means nothing to open a pull request for. In the working-tree, turn and thread scopes the list holds
  // every trusted repository's files, so only the chosen repository's count: another repository's change is not this one's
  // to carry, and its pull request dialog would act only on the chosen repository.
  const changedHere = diffFiles.filter((file) => !choice.multi || file.repo_id === choice.selected?.repo_id);
  const offerPull = canCreate && (changedHere.length > 0 || (branchAhead.data?.length ?? 0) > 0);
  const foot = Boolean(thread && thread.active_run === null && ((source === "turn" && latestRun) || offerPull));

  const openRestore = () => {
    if (!latestRun || turnAt < 0 || !thread || thread.active_run !== null || source !== "turn") return;
    const turn = turns[turnAt];
    const raw = diff.status === "ready" ? diffFiles : null;
    const own =
      totals.data?.[turnAt] ??
      (raw
        ? {
            added: raw.reduce((sum, file) => sum + file.additions, 0),
            removed: raw.reduce((sum, file) => sum + file.deletions, 0),
            files: raw.length,
          }
        : null);
    const summary = turn ? turnCaption(turn.created_at, own) || undefined : undefined;
    setRestoreSession({
      target: {
        runId: latestRun,
        turnLabel: `Turn ${turnAt + 1}`,
        ...(summary ? { summary } : {}),
      },
      invalidatedReason: null,
    });
  };
  const restoreFallbackFocus = () =>
    root.current?.querySelector<HTMLElement>(".x2foot button") ??
    root.current?.querySelector<HTMLElement>('button[aria-label^="Scope:"]') ??
    null;
  const restoreLiveInvalidation = restoreSession
    ? !thread
      ? "This thread is no longer available. Close this dialog before continuing."
      : thread.active_run !== null
        ? "A run is in progress. Wait for it to finish, then review the changes before restoring."
        : source !== "turn"
          ? "Changes switched away from Turn. Close this dialog and review the turn before restoring."
          : checkpointsStatus === "error"
            ? `Couldn’t verify whether ${restoreSession.target.turnLabel} is still available. Close this dialog and try again.`
            : checkpointsStatus === "ready" && !turns.some((turn) => turn.run_id === restoreSession.target.runId)
              ? `${restoreSession.target.turnLabel} is no longer available in this thread. Close this dialog and review the current turns before restoring.`
              : null
    : null;
  const restoreInvalidated = restoreSession ? (restoreSession.invalidatedReason ?? restoreLiveInvalidation) : null;
  const restoreVerifying = Boolean(restoreSession && !restoreInvalidated && source === "turn" && checkpointsStatus === "loading");
  const restoreNotice =
    restoreSession && !restoreInvalidated && !restoreVerifying && latestRun && latestRun !== restoreSession.target.runId
      ? `Changes now shows ${turnAt >= 0 ? `Turn ${turnAt + 1}` : "a newer turn"}; confirming still restores ${restoreSession.target.turnLabel}.`
      : null;
  useEffect(() => {
    if (!restoreSession || restoreSession.invalidatedReason || !restoreLiveInvalidation) return;
    setRestoreSession((current) =>
      current && !current.invalidatedReason ? { ...current, invalidatedReason: restoreLiveInvalidation } : current,
    );
  }, [restoreSession, restoreLiveInvalidation]);

  // A file of a multi-repository thread's primary repository opens as a tab that names it, and still reads and writes as
  // the thread's own; a file of another repository opens as that repository's tab, which sends its repo_id. Any other
  // thread's files are the thread's own, with no repository on them.
  const primaryRepoId = choice.multi && selected !== null && selected.repo_id !== undefined && selected.repo_id === choice.primary?.repo_id ? selected.repo_id : undefined;
  const changedRepoId = selected !== null && selected.repo_id !== undefined && selected.repo_id !== (choice.primary?.repo_id ?? projectId) ? selected.repo_id : undefined;
  const bar = findOpen ? (
    <FindBar value={needle} onChange={setNeedle} at={Math.min(hitAt, Math.max(hits.length - 1, 0))} total={hits.length}
      onStep={(step) => setHitAt((at) => (hits.length === 0 ? 0 : (at + step + hits.length) % hits.length))}
      onClose={(hadFocus) => { restoreFindFocus.current = hadFocus; setFindOpen(false); setNeedle(""); }} />
  ) : undefined;
  const semRepoId = choice.multi && repoId && repoId !== projectId ? undefined : repoId;
  const jumpToLine = (filePath: string, line: number | null) => {
    if (line != null) { void openThreadFileInCode(threadId, filePath, { line, repoId: semRepoId, basis: "repository" }); return; }
    const found = files.find((file) => file.path === filePath);
    if (found) { setViewMode("line"); setPickedPath(fileKey(found)); } else void openThreadFileInCode(threadId, filePath, { line: null, repoId: semRepoId, basis: "repository" });
  };
  const view = selected ? (
    <FileView
      key={fileKey(selected)}
      file={selected}
      lines={selectedLines}
      threadId={threadId}
      origin={origin}
      needle={findOpen ? wanted : ""}
      current={hit && hit.path === fileKey(selected) ? { row: hit.row, start: hit.start } : null}
      full={shownFully.has(fileKey(selected))}
      repoName={repoNameOf(selected)}
      repoId={changedRepoId}
      primaryRepoId={primaryRepoId}
      // The primary repository is the thread's own checkout, which carries no repository anywhere else either: stamped with
      // its id, its comments would never match the ones a file tab makes on that same file, and a save from that tab
      // would leave them unmoved and unmarked. Every other repository's comments carry its id.
      fileRepoId={changedRepoId}
      split={wide}
      onShowAll={() => setShownFully(new Set(shownFully).add(fileKey(selected)))}
      canRender={source === "worktree" || source === "thread"}
      bar={bar}
      edits={source === "worktree" && !ignoreSpace ? { revert: hunkActions.revert, saveLine: hunkActions.saveLine } : undefined}
      staged={source === "staged" ? { unstage: hunkActions.unstage, disabledTip: ignoreSpace ? "Turn off Ignore whitespace to unstage" : undefined } : undefined}
      narrow={width > 0 && width < NARROW}
    />
  ) : null;
  // The list draws its first 50 rows, and always the one on show (a picked file or a find match opens past the cap).
  const upTo = allFiles ? listed.length : Math.max(FILE_CAP, listed.findIndex((file) => fileKey(file) === selectedPath) + 1);
  const list = (
    <ChangedFiles
      files={listed.slice(0, upTo)}
      more={Math.max(listed.length - upTo, 0)}
      selected={selectedPath}
      filter={filter}
      onFilter={setFilter}
      onPick={setPickedPath}
      onMore={() => setAllFiles(true)}
      repos={threadRepos.repos}
      threadId={threadId}
      onRepoChanged={refreshOnRepoChange}
    />
  );

  return (
    <div
      ref={root}
      className="x2-pbody"
      data-wide={wide || undefined}
      onKeyDown={(event) => {
        if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "f" && !event.altKey && !event.shiftKey) {
          event.preventDefault();
          if (!findOpen) {
            const active = document.activeElement;
            findReturnFocus.current = active instanceof HTMLElement ? active : null;
          }
          setFindOpen(true);
        }
      }}
    >
      <JjChange threadId={threadId} version={version} />
      {choice.multi && (source === "commit" || source === "branch") ? (
        <div className="repos-scope"><span className="field-hint">Repository</span><RepoChooser choice={choice} /></div>
      ) : null}
      <ChangesHeader
        source={source}
        onSource={pickSource}
        wide={wide}
        pair={pickerPair ?? pair}
        modeToggle={projectId && viewMode === "line" ? <SemDiffModeToggle mode={viewMode} onChange={setViewMode} /> : undefined}
        refreshing={diff.refreshing}
        onRefresh={viewMode === "semantic" ? () => setSemRefresh((n) => n + 1) : reload}
        total={loading ? null : failed || (partialFailedRepos.length > 0 && files.length === 0) ? undefined : conflicts > 0 ? { conflicts } : { added, removed }}
      />
      <DiffHunkAlerts hunkActions={hunkActions} choice={choice} projectId={projectId} trusting={trusting}
        setTrusting={setTrusting} onReload={reload} onReloadRepos={threadRepos.reload} pushToast={pushToast} />
      <DiffPickerMenu pickerAt={pickerAt} pickerItems={pickerItems} source={source} pairBranches={pairBranches} onClose={() => setPickerAt(null)} />
      {projectId && viewMode === "semantic" ? (
        <SemDiffView projectId={projectId} threadId={threadId} source={source} base={base} sha={sha} version={version} refreshKey={semRefresh}
          lineFileCount={diffFiles.length} onModeChange={setViewMode} onJumpToLine={jumpToLine} onFallbackToLine={() => setViewMode("line")} />
      ) : loading || untrusted || failed || (files.length === 0 && partialFailedRepos.length === 0) ? (
        <DiffEmptyOrError loading={loading} untrusted={untrusted} failed={failed} errorMessage={failed ? diff.error.message : undefined}
          scopeLabel={scopeLabel} source={source} onReload={retryDiff} onSource={switchFromEmptyScope} />
      ) : (
        <>
          <DiffPartialReadBanner failedRepos={partialFailedRepos} onRetry={retryDiff} />
          <DiffConflictBanner conflicts={conflicts} threadId={threadId} />
          {files.length > 0 ? (
            wide ? (
              <div className="x2cols">
                <div className="x2main">{view ?? bar}</div>
                {list}
              </div>
            ) : (
              <>
                {list}
                <div className="x2main">{view ?? bar}</div>
              </>
            )
          ) : null}
        </>
      )}
      <DiffFooterAndDialogs
        foot={foot} source={source} latestRun={latestRun} offerPull={offerPull}
        restoreTarget={restoreSession?.target ?? null}
        openRestore={openRestore}
        closeRestore={() => setRestoreSession(null)}
        restoreNotice={restoreNotice}
        restoreInvalidated={restoreInvalidated}
        restoreVerifying={restoreVerifying}
        restoreFallbackFocus={restoreFallbackFocus}
        creating={creating} creatingRepo={creatingRepo}
        openCreating={openCreating} closeCreating={() => { setCreating(false); setCreatingRepo(undefined); }}
        threadId={threadId} thread={thread}
      />
    </div>
  );
}
