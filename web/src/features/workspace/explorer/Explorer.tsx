import { Minus, Plus, RefreshCw, Search } from "lucide-react";
import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type MouseEvent } from "react";
import { api } from "../../../api/client";
import { useAsync } from "../../../lib/useAsync";
import { registerRefresh, under, EVERYTHING } from "../../../lib/dataRefresh";
import { useNow } from "../../../lib/useNow";
import { chipId, languageForPath } from "../../../product/composer/composerContext";
import { primaryEditor } from "../../../product/composer/editorPreferences";
import { formatShortcut } from "../../../product/shell/shortcuts";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { navigate, type Route } from "../../../product/state/route";
import { fileTabId, useUi, type FileTarget } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { copyText } from "../../../product/ui/copyText";
import { ErrorState, Loading } from "../../../product/ui/states";
import { Button, IconButton } from "../../../ui/controls";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { useWaitingThreadIds } from "../../../product/state/waitingThreads";
import { arrangeThreads, attentionRank } from "../sidebar/groups";
import { ExplorerRow, type RowHandlers } from "./ExplorerRow";
import { useExplorerWatch } from "./watch";
import { useBranchWatch } from "./liveBranch";
import { LeftBarSwitch } from "./LeftBarSwitch";
import { buildRows, checkoutFileTarget, fileMention, filterRows, threadPathOf, type Row, type ThreadCheckout } from "./model";
import { RepoChooser, repoLabel, usePickedRepo, useThreadRepos } from "../../repos";
import { canStartThreadIn, startThreadIn } from "./startThread";
import { levelKey, repoLevelKey, useExplorer } from "./store";
import { useFileOps } from "./useFileOps";
import { useFileDrag } from "./useFileDrag";
import { DROP_RING_MS } from "./fileDragModel";
import "./fileOps.css";

/** A row's height with the 1px gap under it; rows of a long list are placed by it. */
const PITCH = 25;
/** A list this long draws only the rows on screen and a few around them. */
const VIRTUAL_FROM = 150;
const OVERSCAN = 8;

/** Position and set size of each row among the rows with the same parent. Status rows (loading, empty, error) take no place. */
function positions(rows: readonly Row[]): Map<string, { pos: number; size: number }> {
  const ancestors: Row[] = [];
  const groups = new Map<string, string[]>();
  for (const row of rows) {
    if (row.kind === "loading" || row.kind === "empty" || row.kind === "capped" || row.kind === "error") continue;
    while (ancestors.length > 0 && ancestors.at(-1)!.depth >= row.depth) ancestors.pop();
    const parent = ancestors.at(-1)?.key ?? "";
    const group = groups.get(parent);
    if (group) group.push(row.key);
    else groups.set(parent, [row.key]);
    ancestors.push(row);
  }
  const placed = new Map<string, { pos: number; size: number }>();
  for (const keys of groups.values()) keys.forEach((key, at) => placed.set(key, { pos: at + 1, size: keys.length }));
  return placed;
}

interface MenuState {
  x: number;
  y: number;
  label: string;
  items: MenuItem[];
  row: Row;
}

/** The explorer: every project, its threads and its worktrees, and the files of any worktree unfolded. */
export function Explorer({ route, embedded = false }: { route: Route; embedded?: boolean }) {
  const visible = useVisibleProjects();
  const projects = useMemo(() => visible ?? [], [visible]);
  const projectsState = useWorkspace((state) => state.projects);
  const threads = useWorkspace((state) => state.threads);
  const explorerOpen = useUi((state) => state.explorerOpen);
  const setPrefs = useUi((state) => state.setPrefs);
  const refreshAll = useWorkspace((state) => state.refreshAll);
  const activeTab = useUi((state) => (state.panelOpen ? state.panelTab : null));
  const preferred = useUi((state) => state.preferredEditor);
  const worktrees = useExplorer((state) => state.worktrees);
  const levels = useExplorer((state) => state.levels);
  const shown = useExplorer((state) => state.shown);

  const currentThreadId = route.name === "thread" ? route.id : null;
  const current = currentThreadId ? threads[currentThreadId] : undefined;
  const currentProjectId = current?.project_id ?? (route.name === "project" || route.name === "new" ? route.projectId : null);
  // A multi-repository thread's repositories, and which one its tree shows: the primary until the person picks another. The
  // choice is read again when the thread's Changes are (a run ended, a repository added or trusted), as the header Git menu does.
  const version = useThreadLogs((state) => (currentThreadId ? (state.diffVersion[currentThreadId] ?? 0) : 0));
  const threadRepos = useThreadRepos(currentThreadId ?? "", version, currentThreadId !== null);
  const repoChoice = usePickedRepo(currentThreadId ?? "", threadRepos.repos, threadRepos.reload);
  const threadCheckout = useMemo<ThreadCheckout | null>(() => {
    const picked = repoChoice.selected;
    if (!currentThreadId || !repoChoice.multi || !picked) return null;
    // Every file of the chosen repository opens as its repository's tab, named with it: the primary one's tab still reads
    // and writes as the thread's own, another repository's carries its id. A message that names another repository's file
    // names the repository's real name, which is its worktree's folder in the task folder.
    return { threadId: currentThreadId, readRepoId: repoChoice.repoId, repoId: picked.repo_id, primary: repoChoice.primary?.repo_id === picked.repo_id, name: repoLabel(picked.name), repoName: picked.name, branch: picked.branch, trusted: picked.trusted };
  }, [currentThreadId, repoChoice.multi, repoChoice.repoId, repoChoice.primary, repoChoice.selected]);

  const now = useNow(true, 30_000);
  const waitingTerminals = useWaitingThreadIds();
  const { byProject, needs } = useMemo(() => {
    const sections = arrangeThreads(Object.values(threads), now, false, false);
    const byProject: Record<string, typeof sections.active> = {};
    const needs: Record<string, number> = {};
    for (const thread of [...sections.pinned, ...sections.active]) {
      (byProject[thread.project_id] ??= []).push(thread);
      if (attentionRank(thread, waitingTerminals.has(thread.id)) === 0) needs[thread.project_id] = (needs[thread.project_id] ?? 0) + 1;
    }
    return { byProject, needs };
  }, [threads, now, waitingTerminals]);

  const repoLevels = useExplorer((state) => state.repoLevels);
  const [filter, setFilter] = useState("");
  const filtering = filter.trim() !== "";
  const input = useMemo(
    () => ({ projects, threads: byProject, currentThreadId, currentProjectId, worktrees, levels, repoLevels, threadCheckout, shown, explorerOpen, needs }),
    [projects, byProject, currentThreadId, currentProjectId, worktrees, levels, repoLevels, threadCheckout, shown, explorerOpen, needs],
  );
  const allRows = useMemo(() => buildRows(input), [input]);

  // The filter looks through every file already read, whatever its fold or page, and keeps the matches under the rows that lead
  // to them. Folds and pages are left as they are, so clearing the filter restores the tree; reads go on for the ordinary rows.
  const rows = useMemo(() => (filtering ? filterRows(buildRows({ ...input, searchAll: true }), filter) : allRows), [filtering, filter, input, allRows]);

  useExplorerWatch(allRows);
  // A checkout or commit made outside the app moves the branch a row draws.
  useBranchWatch();

  // A row that waits for its data asks for it: a folder is read when it is unfolded, not before.
  useEffect(() => {
    const store = useExplorer.getState();
    for (const row of allRows) {
      if (row.kind !== "loading") continue;
      if (row.level) {
        const level = row.level;
        if ("threadId" in level) void store.loadRepoLevel(row.projectId, level.threadId, level.repoId, level.path);
        else void store.loadLevel(row.projectId, level.worktreeId, level.path);
      } else void store.loadWorktrees(row.projectId, { thread: currentThreadId });
    }
  }, [allRows, currentThreadId]);

  // What was read earlier is shown at once, then read again; the service says when a project's files changed.
  const latest = useRef(currentThreadId);
  latest.current = currentThreadId;
  useEffect(() => {
    const again = (projectIds: string[]) => {
      const store = useExplorer.getState();
      for (const id of projectIds) void store.reload(id, { thread: latest.current, quiet: true });
    };
    const loaded = () => Object.keys(useExplorer.getState().worktrees);
    again(loaded());
    return registerRefresh(under("explorer"), (heard) => {
      const named = heard.some((what) => what === EVERYTHING) ? loaded() : heard.map((what) => what.slice("explorer:".length));
      again([...new Set(named)].filter((id) => id in useExplorer.getState().worktrees));
    });
  }, []);
  // Which worktrees are read-only for a thread depends on the thread asking, and its repository folders are read again on
  // entering it, since another thread's files may have changed while it was away.
  useEffect(() => {
    const store = useExplorer.getState();
    for (const id of Object.keys(store.worktrees)) void store.loadWorktrees(id, { thread: currentThreadId, quiet: true });
    const projectId = currentThreadId ? useWorkspace.getState().threads[currentThreadId]?.project_id : undefined;
    if (currentThreadId && projectId) void store.reloadRepo(projectId, currentThreadId, { quiet: true });
  }, [currentThreadId]);

  // The long list draws only what is on screen.
  const scroller = useRef<HTMLDivElement>(null);
  const [view, setView] = useState({ top: 0, height: 0 });
  const measure = useCallback(() => {
    const element = scroller.current;
    if (element) setView({ top: element.scrollTop, height: element.clientHeight });
  }, []);
  useLayoutEffect(() => {
    measure();
    const element = scroller.current;
    if (!element || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [measure]);
  // A new filter is a new list: start it at the top, so an old scroll position never lands past its end.
  useLayoutEffect(() => {
    if (scroller.current) scroller.current.scrollTop = 0;
    measure();
  }, [filter, measure]);
  const windowed = view.height > 0 && rows.length > VIRTUAL_FROM;
  const start = windowed ? Math.max(0, Math.floor(view.top / PITCH) - OVERSCAN) : 0;
  const end = windowed ? Math.min(rows.length, Math.ceil((view.top + view.height) / PITCH) + OVERSCAN) : rows.length;
  const drawn = rows.slice(start, end);
  // Each row's place among its siblings, over the whole list, since only some rows are drawn.
  const places = useMemo(() => positions(rows), [rows]);

  // The tree is one tab stop: the row last focused, else the open thread, else the first.
  const navigable = useCallback((row: Row) => row.kind !== "loading" && row.kind !== "empty" && row.kind !== "capped" && row.kind !== "error", []);
  const [focusKey, setFocusKey] = useState<string | null>(null);
  const wantFocus = useRef(false);
  const stop =
    drawn.find((row) => row.key === focusKey && navigable(row)) ??
    drawn.find((row) => row.kind === "thread" && row.thread?.id === currentThreadId) ??
    drawn.find(navigable);
  const focusRow = (row: Row | undefined) => {
    if (!row) return;
    wantFocus.current = true;
    setFocusKey(row.key);
    const at = rows.indexOf(row);
    const element = scroller.current;
    if (windowed && element && (at * PITCH < element.scrollTop || (at + 1) * PITCH > element.scrollTop + element.clientHeight)) {
      element.scrollTop = Math.max(0, at * PITCH - element.clientHeight / 2);
      measure();
    }
  };
  /** Focus a row by key, even when the read that draws it is still on its way. */
  const focusByKey = (key: string) => {
    wantFocus.current = true;
    setFocusKey(key);
  };
  useLayoutEffect(() => {
    if (!wantFocus.current) return;
    const element = scroller.current?.querySelector<HTMLElement>(`[data-key="${CSS.escape(focusKey ?? "")}"]`);
    if (!element) return;
    wantFocus.current = false;
    element.focus({ preventScroll: false });
  });

  const editors = useAsync("editors", (signal) => api.editors(signal));
  const [menu, setMenu] = useState<MenuState | null>(null);

  // Filtering forces folders open: folding then would save a change the list cannot show.
  const toggle = (row: Row) => !filtering && setPrefs({ explorerOpen: { ...explorerOpen, [row.key]: !row.open } });

  /** The target a file row opens as a tab. */
  const targetOf = (row: Row): FileTarget | null => {
    if (!row.worktree || row.path === undefined) return null;
    return { kind: "explorer", projectId: row.projectId, worktreeId: row.worktree.id, path: row.path };
  };
  const openFile = (row: Row) => {
    // A file of the open thread's chosen repository opens as the thread's file of that repository, named with it: the
    // repository's tab is the only way the service resolves the path in that repository's worktree, and the primary's tab
    // still reads and writes as the thread's own.
    if (row.checkout && row.path !== undefined) {
      useUi.getState().openFileTab(checkoutFileTarget(row.checkout, row.path));
      return;
    }
    const target = targetOf(row);
    if (target) useUi.getState().openFileTab(target);
  };
  // Create, rename and delete belong to the open thread's own checkout only; the hook says which rows are its own.
  const ops = useFileOps({ rows, thread: current ?? null, checkout: threadCheckout, focusKey, focusByKey, openFile: (target) => useUi.getState().openFileTab(target) });
  // A file or folder of the open thread's own checkout moves by drag onto a folder of that checkout or its root row.
  const drag = useFileDrag({ rows, thread: current ?? null, focusByKey });
  /** The file as the open thread names it (relative to its own folder), or null when its routes cannot reach the file. */
  const threadPath = (row: Row) => (current && row.worktree && row.path !== undefined ? threadPathOf(row.worktree.path, current.cwd, row.path) : null);
  /** The file as the open thread's message names it: its checkout path, or another repository's path with that repository's client-only identity. */
  const mentioned = (row: Row) => fileMention(row, current);
  /** The file is one the open thread's own actions apply to. */
  const ownsFile = (row: Row) => threadPath(row) !== null;
  const outsideEditor = (row: Row) => {
    const editor = primaryEditor(editors.data ?? [], preferred);
    const path = threadPath(row);
    if (!editor || !current || path === null) return;
    api.openInEditor(current.id, { path, editor: editor.id }).catch((failure: unknown) => {
      useUi.getState().pushToast(`Couldn't open it. ${failure instanceof Error ? failure.message : ""}`.trim());
    });
  };
  const addToThread = (row: Row) => {
    const file = mentioned(row);
    if (!current || file === null) return;
    useComposerChips.getState().add(current.id, {
      id: chipId(),
      kind: "file",
      path: file.path,
      line: null,
      excerpt: null,
      language: languageForPath(file.path),
      ...(file.repoId === undefined ? {} : { repoId: file.repoId }),
      ...(file.repoName === undefined ? {} : { repoName: file.repoName }),
    });
    useUi.getState().pushToast("File added to your message");
  };

  const openMenu = (row: Row, x: number, y: number) => {
    if (row.kind === "worktree" && row.worktree) {
      const worktree = row.worktree;
      setMenu({
        x,
        y,
        label: "Worktree actions",
        row,
        items: [
          ...ops.menuFor(row),
          ...(canStartThreadIn(worktree, Object.values(threads))
            ? [{ label: "New thread here", separatorBefore: true, onSelect: () => startThreadIn(row.projectId, worktree) }]
            : []),
          { label: "Copy path", onSelect: () => void copyText(worktree.path, "Path copied") },
        ],
      });
      return;
    }
    if (row.kind === "dir" && row.path !== undefined && (row.worktree || row.checkout)) {
      setMenu({ x, y, label: "Folder actions", row, items: ops.menuFor(row) });
      return;
    }
    if (row.kind === "file" && row.checkout && row.path !== undefined) {
      const path = row.path;
      // Another repository's file is added to the message from here too, naming its repository; the primary repository's is
      // still named by the thread's own actions and is offered none, as before.
      const file = mentioned(row);
      setMenu({ x, y, label: "File actions", row, items: [
        { label: "Open", shortcut: "↵", onSelect: () => openFile(row) },
        ...(file ? [{ label: "Add to this thread", shortcut: "@", onSelect: () => addToThread(row) }] : []),
        { label: "Copy path", onSelect: () => void copyText(path, "Path copied") },
        ...ops.menuFor(row),
      ] });
      return;
    }
    if (row.kind !== "file" || !row.worktree || row.path === undefined) return;
    const { worktree, path } = row;
    const owned = ownsFile(row);
    const file = mentioned(row);
    const editor = owned ? primaryEditor(editors.data ?? [], preferred) : null;
    const manager = owned ? (editors.data ?? []).find((one) => one.file_manager) : undefined;
    const separator = worktree.path.includes("\\") ? "\\" : "/";
    setMenu({
      x,
      y,
      label: "File actions",
      row,
      items: [
        { label: "Open", shortcut: "↵", onSelect: () => openFile(row) },
        ...(editor ? [{ label: "Open in an outside editor", shortcut: formatShortcut("alt+↵"), onSelect: () => outsideEditor(row) }] : []),
        ...(file ? [{ label: "Add to this thread", shortcut: "@", onSelect: () => addToThread(row) }] : []),
        { label: "Copy path", separatorBefore: true, onSelect: () => void copyText(`${worktree.path.replace(/[\\/]+$/, "")}${separator}${path.split("/").join(separator)}`, "Path copied") },
        { label: "Copy relative path", onSelect: () => void copyText(path, "Path copied") },
        ...(manager && current
          ? [{ label: `Reveal in ${manager.name}`, onSelect: () => void api.openInEditor(current.id, { path: threadPath(row) ?? path, editor: manager.id }).catch(() => undefined) }]
          : []),
        ...ops.menuFor(row),
      ],
    });
  };

  const activate = (row: Row, event: MouseEvent | KeyboardEvent) => {
    setFocusKey(row.key);
    if (row.kind === "file") return openFile(row);
    if (row.kind === "worktree" && row.missing && row.worktree) {
      return useUi.getState().openFileTab({ kind: "worktree", projectId: row.projectId, worktreeId: row.worktree.id });
    }
    if (row.kind === "thread" && row.thread) return navigate({ name: "thread", id: row.thread.id });
    if (row.kind === "more" && row.level) {
      const level = row.level;
      return useExplorer.getState().showMore("threadId" in level ? repoLevelKey(row.projectId, level.threadId, level.repoId, level.path) : levelKey(row.projectId, level.worktreeId, level.path));
    }
    if (row.kind === "error") {
      const store = useExplorer.getState();
      if (row.retry === "level" && row.level) {
        const level = row.level;
        if ("threadId" in level) void store.loadRepoLevel(row.projectId, level.threadId, level.repoId, level.path);
        else void store.loadLevel(row.projectId, level.worktreeId, level.path);
      } else void store.loadWorktrees(row.projectId, { thread: currentThreadId });
      return;
    }
    if (event.type === "click" || event.type === "keydown") toggle(row);
  };
  const handlers: RowHandlers = {
    onActivate: activate,
    onMenu: openMenu,
    onFocus: (row) => setFocusKey(row.key),
    onMoveStart: drag.start,
    onMoveEnd: drag.end,
    onPointerType: (_rowKey, type) => drag.pointerType(type),
  };

  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const element = (event.target as HTMLElement).closest<HTMLElement>("[data-key]");
    const nav = rows.filter(navigable);
    const row = rows.find((one) => one.key === element?.dataset.key);
    if (!row || (event.target as HTMLElement).closest("button, input, textarea, select, [contenteditable]")) return;
    const at = nav.indexOf(row);
    const expandable = row.kind === "project" || row.kind === "group" || row.kind === "worktree" || row.kind === "repo" || row.kind === "dir";
    const move = (to: Row | undefined) => {
      event.preventDefault();
      focusRow(to);
    };
    switch (event.key) {
      case "ArrowDown":
        return move(nav[at + 1]);
      case "ArrowUp":
        return move(nav[at - 1]);
      case "Home":
        return move(nav[0]);
      case "End":
        return move(nav.at(-1));
      case "ArrowRight":
        if (!expandable) return;
        event.preventDefault();
        if (!row.open) toggle(row);
        else if (nav[at + 1] && nav[at + 1]!.depth > row.depth) focusRow(nav[at + 1]);
        return;
      case "ArrowLeft": {
        event.preventDefault();
        // Filtering forces folders open, so a fold there would change nothing but the saved tree.
        if (expandable && row.open && !filtering) return toggle(row);
        const parent = [...nav.slice(0, at)].reverse().find((one) => one.depth < row.depth);
        return focusRow(parent);
      }
      case "Enter":
        event.preventDefault();
        // The outside editor is the thread's: it reaches only a file of the thread's own folder.
        if (event.altKey && row.kind === "file") return ownsFile(row) ? outsideEditor(row) : undefined;
        if (row.kind === "file") {
          openFile(row);
          // Enter takes the person to the tab it opened; Space leaves focus here.
          requestAnimationFrame(() => document.querySelector<HTMLElement>('.ctx-tabs [role="tab"][aria-selected="true"]')?.focus());
          return;
        }
        return activate(row, event);
      case "F2":
        if (ops.startRename(row)) event.preventDefault();
        return;
      case "Delete":
        if (ops.requestDelete(row)) event.preventDefault();
        return;
      case " ":
        event.preventDefault();
        return row.kind === "file" ? openFile(row) : activate(row, event);
      case "@":
        if (row.kind === "file" && mentioned(row)) {
          event.preventDefault();
          addToThread(row);
        }
        return;
      case "ContextMenu":
        event.preventDefault();
        return openMenu(row, element!.getBoundingClientRect().left, element!.getBoundingClientRect().bottom);
      case "F10":
        if (!event.shiftKey) return;
        event.preventDefault();
        return openMenu(row, element!.getBoundingClientRect().left, element!.getBoundingClientRect().bottom);
      default:
    }
  };

  const collapseAll = () => {
    const closed = Object.fromEntries(rows.filter((row) => row.open).map((row) => [row.key, false]));
    setPrefs({ explorerOpen: { ...explorerOpen, ...closed } });
  };
  const refresh = () => {
    const store = useExplorer.getState();
    for (const id of Object.keys(store.worktrees)) void store.reload(id, { thread: currentThreadId, refresh: true });
  };

  const selectedTab = activeTab;
  const isSelected = (row: Row) => {
    if (row.kind === "thread") return row.thread?.id === currentThreadId;
    if (row.kind === "worktree" && row.missing && row.worktree) return selectedTab === fileTabId({ kind: "worktree", projectId: row.projectId, worktreeId: row.worktree.id });
    if (row.kind !== "file") return false;
    if (row.checkout && row.path !== undefined) return selectedTab === fileTabId(checkoutFileTarget(row.checkout, row.path));
    const target = targetOf(row);
    if (target !== null && selectedTab === fileTabId(target)) return true;
    // A file opened from a message, or just created, is the thread's own tab of the row.
    if (current && row.worktree && row.path !== undefined) {
      const path = threadPath(row);
      return path !== null && selectedTab === fileTabId({ kind: "thread", path });
    }
    return false;
  };

  return (
    <>
      {embedded ? null : (
        <div className="sidebar-seg">
          <LeftBarSwitch />
        </div>
      )}
      <div className={embedded ? "explorer-embedded-tools" : "side-label"}>
        {embedded ? null : <span>Projects</span>}
        <span className={embedded ? "explorer-embedded-actions" : "side-label-tools"}>
          {ops.offered ? (
            <IconButton
              label="New"
              onClick={(event) => {
                const rect = event.currentTarget.getBoundingClientRect();
                ops.openNewMenu(rect.left, rect.bottom + 4);
              }}
            >
              <Plus size={14} aria-hidden />
            </IconButton>
          ) : null}
          <IconButton label="Collapse all" onClick={collapseAll} disabled={filtering}>
            <Minus size={14} aria-hidden />
          </IconButton>
          <IconButton label="Refresh" onClick={refresh}>
            <RefreshCw size={14} aria-hidden />
          </IconButton>
        </span>
      </div>
      {threadCheckout ? (
        // The repository the checkout row below shows, and the file tabs it opens. A thread in one repository has none.
        <div className="x2repo-bar">
          <RepoChooser choice={repoChoice} />
        </div>
      ) : null}
      <div className="x2filter">
        <label className="flf">
          <Search size={14} aria-hidden />
          <input
            type="search"
            aria-label="Filter files in this worktree"
            placeholder="Filter files in this worktree"
            value={filter}
            onChange={(event) => setFilter(event.target.value)}
            onKeyDown={(event) => {
              if (event.key !== "Escape" || filter === "") return;
              event.preventDefault();
              event.stopPropagation();
              setFilter("");
            }}
          />
        </label>
      </div>
      <div className="sidebar-scroll x2scroll" ref={scroller} onScroll={measure}>
        {projectsState.error && !projectsState.data ? (
          <ErrorState compact title="Couldn't load projects" failure={projectsState.error} onRetry={() => void refreshAll()} />
        ) : !projectsState.data ? (
          <Loading label="Loading projects" rows={5} />
        ) : (
          <div
            className="x2tree"
            role="tree"
            aria-label="Projects, worktrees and files"
            onKeyDown={onKey}
            onDragOver={drag.over}
            onDragLeave={drag.leave}
            onDrop={drag.drop}
            data-motion={drag.reduced ? "still" : undefined}
            style={{ "--x2-drop-ms": `${DROP_RING_MS}ms` } as CSSProperties}
          >
            {filtering && rows.length === 0 ? (
              <div className="x2r x2note x2nomatch" role="status">
                <span className="nm">No files match “{filter.trim()}”</span>
                <Button small tone="quiet" onClick={() => setFilter("")}>Clear</Button>
              </div>
            ) : null}
            {start > 0 ? <div style={{ height: start * PITCH }} aria-hidden /> : null}
            {drawn.map((row, at) => (
              <Fragment key={row.key}>
                {ops.createIndex === start + at ? ops.createRow : null}
                <ExplorerRow
                  row={row}
                  selected={isSelected(row)}
                  focusable={row.key === stop?.key}
                  menuOpen={menu?.row.key === row.key}
                  drag={drag.movingKey === null && row.kind === "file" ? mentioned(row) : null}
                  move={drag.moveFor(row)}
                  moving={drag.movingKey === row.key}
                  dropTarget={drag.dropKey === row.key}
                  place={places.get(row.key)}
                  rename={ops.renameFor(row)}
                  handlers={handlers}
                />
              </Fragment>
            ))}
            {ops.createIndex === rows.length && end === rows.length ? ops.createRow : null}
            {end < rows.length ? <div style={{ height: (rows.length - end) * PITCH }} aria-hidden /> : null}
          </div>
        )}
      </div>
      <Presence>
        {menu ? (
          <Menu
            x={menu.x}
            y={menu.y}
            label={menu.label}
            items={menu.items}
            onClose={() => setMenu(null)}
          />
        ) : null}
      </Presence>
      {ops.layer}
    </>
  );
}
