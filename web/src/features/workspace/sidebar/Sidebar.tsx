import "./styles/sidebar-layout.css";
import "./styles/sidebar-groups.css";
import { lazy, memo, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import type { Thread } from "../../../api/types";
import type { ProjectGroupingMode } from "../../../generated/ProjectGroupingMode";
import { useDraftStore } from "../../../product/state/draftStore";
import { useConnection } from "../../../product/state/connection";
import { navigate, type Route } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWaitingThreadIds } from "../../../product/state/waitingThreads";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { useNow } from "../../../lib/useNow";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { ErrorState, Loading } from "../../../product/ui/states";
import { ProjectImageActivity } from "../../../product/ui/badges";
import {
  arrangeThreads,
  collectDuplicateDisambiguators,
  dropVerb,
  emptyProjectsOf,
  filterActiveSections,
  foldersOf,
  projectDrop,
  summarizeFolder,
  sweepIds,
  drawnOrder,
  ledgerGroupsOf,
  ledgerKey,
  type DropTarget,
  type DropVerb,
  type SidebarSection,
} from "./groups";
import { trackPress } from "./pressGesture";
import { ProjectFilter } from "../palette/ProjectFilter";
import { deleteThreads, dismissWoke, settleThreads, unpinThreads, unsettleThreads, wakeThreads } from "./threadActions";
import { bulkMenuItems, CustomSnoozeDialog, RenameThreadDialog, snoozeChildren, threadLinkFallback, threadMenuItems, useSidebarMenu } from "./threadMenu";
import { ThreadRow, type RowActions } from "./ThreadRow";
import { useDrawnOrder } from "./drawnOrder";
import { DragBoundary, DraftRow, DropPlaceholder, EmptyProjectRow, FolderHeader, Group } from "./listRows";
import { SidebarFoot, SidebarNav, SidebarProjectsHeader, SidebarRail, SidebarTopBar, SlimSidebar } from "./SidebarChrome";
import { dropTargetAt, finishDrop, mentionInComposer, sameTarget, sweepVerbs, threadIdAt, type DragState } from "./dragDrop";
import { folderMenuItems } from "./folderMenu";
import { handleTreeKey } from "./treeKeys";
import { useJumpHeld, useSelectionDismiss, useSidebarCatalog, useStableActions } from "./sidebarHooks";
import { useBotSessionFocusedThreadId } from "../crewShell";
import { excludeNestedSubagents, useSyncFocusedBot, useThreadBots } from "./threadBots";

const DeleteThreadsDialog = lazy(() =>
  import("./DeleteThreadsDialog").then((module) => ({ default: module.DeleteThreadsDialog })),
);

const SETTLED_PAGE = 10;
const EMPTY_THREADS: Record<string, Thread> = {};

const filterThreadsByProject = (threads: Record<string, Thread>, filter: readonly string[]) => {
  if (filter.length === 0) return threads;
  const next: Record<string, Thread> = {};
  for (const [id, thread] of Object.entries(threads)) if (filter.includes(thread.project_id)) next[id] = thread;
  return next;
};

interface SidebarProps {
  route: Route;
  inert?: boolean;
}

export const Sidebar = memo(function Sidebar({ route, inert = false }: SidebarProps) {
  return (
    <>
      <ProjectImageActivity.Provider value={!inert}>
        <ChatSidebar route={route} inert={inert} />
      </ProjectImageActivity.Provider>
      {inert ? <SlimSidebar route={route} /> : null}
    </>
  );
});

function ChatSidebar({ route, inert }: SidebarProps) {
  const waitingTerminals = useWaitingThreadIds();
  const jumpHeld = useJumpHeld();
  const projectsData = useWorkspace((state) => state.projects.data);
  const projectsError = useWorkspace((state) => state.projects.error);
  const visibleProjects = useVisibleProjects();
  const setPalette = useUi((state) => state.setPalette);
  const projectFilter = useUi((state) => state.projectFilter);
  const threads = useWorkspace(useShallow((state) => filterThreadsByProject(state.threads, projectFilter)));
  const putThread = useWorkspace((state) => state.putThread);
  const refreshAll = useWorkspace((state) => state.refreshAll);
  const threadsLoaded = useWorkspace((state) => Object.values(state.threadIds).some((ids) => ids.data));
  const threadError = useWorkspace((state) => Object.values(state.threadIds).find((ids) => ids.error && !ids.data)?.error);
  const toggleGroup = useUi((state) => state.toggleGroup);
  const closedGroups = useUi((state) => state.groups);
  const projectFolders = useUi((state) => state.projectFolders);
  const multilineRows = useUi((state) => state.multilineRows);
  const workspaceLayout = useUi((state) => state.workspaceLayout);
  const crewPreview = useConnection((state) => state.crewPreview);
  const ledger = workspaceLayout === "ledger";
  // Ledger sorts by what needs the person, so it replaces the project folders.
  const foldersView = projectFolders && !ledger;
  const threadSort = useUi((state) => state.threadSort);
  const projectSort = useUi((state) => state.projectSort);
  const projectGrouping = useUi((state) => state.projectGrouping);
  const projectGroupingOverrides = useUi((state) => state.projectGroupingOverrides);
  const setPrefs = useUi((state) => state.setPrefs);
  const pushToast = useUi((state) => state.pushToast);

  const [settledVisible, setSettledVisible] = useState(SETTLED_PAGE);
  const [selection, setSelection] = useState<ReadonlySet<string>>(new Set());
  const [anchorId, setAnchorId] = useState<string | null>(null);
  const [focusId, setFocusId] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const renamingThread = useWorkspace((state) => (renaming ? state.threads[renaming] : undefined));
  const nav = useRef<HTMLElement>(null);
  const tree = useRef<HTMLDivElement>(null);
  const { menu, setMenu, closeMenu } = useSidebarMenu(tree);
  const [snoozing, setSnoozing] = useState<Thread[] | null>(null);
  const [deleting, setDeletingState] = useState<Thread[] | null>(null);
  const setDeleting = (threads: Thread[]) => {
    if (useUi.getState().confirmDelete) setDeletingState(threads);
    else void deleteThreads(threads);
  };
  const [drag, setDrag] = useState<DragState | null>(null);
  const [sweep, setSweep] = useState<{ verb: DropVerb; ids: ReadonlySet<string> } | null>(null);
  const [activeOnly, setActiveOnly] = useState(false);

  const pointerY = useRef(0);
  const grabOffset = useRef(0);
  const selectedThread = route.name === "thread" ? route.id : null;
  const list = useMemo(() => visibleProjects ?? [], [visibleProjects]);

  const { presets, groupingCatalog } = useSidebarCatalog(list, projectFolders, projectGrouping, projectGroupingOverrides);

  const scoped = useMemo(() => Object.values(threads), [threads]);
  const threadBots = useThreadBots(scoped, crewPreview);
  const focusedId = useBotSessionFocusedThreadId();
  const hasFocused = useWorkspace((state) => Boolean(focusedId && state.threads[focusedId]));
  useSyncFocusedBot(useMemo(() => (focusedId && hasFocused ? { [focusedId]: {} as Thread } : EMPTY_THREADS), [focusedId, hasFocused]), threadsLoaded);

  // Sectioning reads the clock, so an expired snooze returns on its own; memoized, a keystroke
  // no longer sorts every thread again.
  const sectionClock = useNow(true, 30_000);
  // A session keeps its position when work starts. Active is a filter on that same list.
  const flatSort = !foldersView && !ledger ? threadSort : "created_at";
  const baseSections = useMemo(
    () => excludeNestedSubagents(arrangeThreads(scoped, sectionClock, false, ledger, waitingTerminals, flatSort), scoped),
    [scoped, sectionClock, ledger, waitingTerminals, flatSort],
  );
  const sections = useMemo(
    () =>
      activeOnly
        ? filterActiveSections(baseSections, waitingTerminals, (id) =>
            threadBots.byThread.get(id)?.some((bot) => bot.state !== "idle" || bot.statusLabel === "Queued") ?? false,
          )
        : baseSections,
    [activeOnly, baseSections, waitingTerminals, threadBots.byThread],
  );
  const shown = drag?.target ? projectDrop(sections, drag.id, drag.target) : sections;
  // What the list draws, in order; set below, once the folders and groups are known.
  const orderedRef = useRef<Thread[]>([]);
  const shownRef = useRef(shown);
  shownRef.current = shown;
  const sectionsRef = useRef(sections);
  sectionsRef.current = sections;

  const emptyProjects = useMemo(() => (activeOnly ? [] : emptyProjectsOf(list, projectFilter, scoped)), [activeOnly, list, projectFilter, scoped]);

  useSelectionDismiss(selection, setSelection);

  const follow = useCallback(() => {
    if (!drag) return;
    const row = tree.current?.querySelector<HTMLElement>(`[data-thread-item="${CSS.escape(drag.id)}"]`);
    if (!row) return;
    row.style.transform = "";
    const top = row.getBoundingClientRect().top;
    row.style.transform = `translateY(${pointerY.current - grabOffset.current - top}px)`;
  }, [drag]);
  useLayoutEffect(follow);

  const actions = useStableActions<RowActions>({
    onClick(event, thread) {
      const mod = /mac/i.test(navigator.platform) ? event.metaKey : event.ctrlKey;
      if (mod) {
        event.preventDefault();
        setAnchorId(thread.id);
        setSelection((current) => {
          const next = new Set(current);
          if (!next.delete(thread.id)) next.add(thread.id);
          return next;
        });
      } else if (event.shiftKey) {
        event.preventDefault();
        const rows = orderedRef.current;
        const from = rows.findIndex((row) => row.id === (anchorId ?? selectedThread));
        const to = rows.findIndex((row) => row.id === thread.id);
        const start = from < 0 ? to : Math.min(from, to);
        const end = from < 0 ? to : Math.max(from, to);
        setSelection(new Set(rows.slice(start, end + 1).map((row) => row.id)));
      } else if (event.detail === 2) {
        event.preventDefault();
        setRenaming(thread.id);
      } else if (selection.size > 0) {
        setSelection(new Set());
      }
    },
    onPressStart(event, thread, section) {
      if (event.button !== 0 || section === "working") return;
      if (event.metaKey || event.ctrlKey || event.shiftKey) return;
      const row = event.currentTarget.closest("li");
      if (!row || !tree.current) return;
      const list = tree.current;
      grabOffset.current = event.clientY - row.getBoundingClientRect().top;
      pointerY.current = event.clientY;
      let target: DropTarget | null = null;
      // Project folders keep the drag to a composer; reordering is for the flat list and Ledger's order.
      const reorder = !foldersView;
      const reset = () => {
        row.style.transform = "";
        setDrag(null);
      };
      trackPress(event, {
        onStart: () => {
          if (reorder) setDrag({ id: thread.id, from: section, target: null });
        },
        onMove: (y) => {
          pointerY.current = y;
          if (!reorder) return;
          target = dropTargetAt(list, y, thread.id, shownRef.current);
          // Ledger draws its sections by state, so a row can only be placed inside its own.
          if (ledger && target?.section === "active") {
            const rows = sectionsRef.current.active.filter((row) => row.id !== thread.id);
            const key = ledgerKey(thread, waitingTerminals.has(thread.id));
            const near = [rows[target.index - 1], rows[target.index]];
            const fits = near.some((row) => row !== undefined && ledgerKey(row, waitingTerminals.has(row.id)) === key);
            if (!fits && rows.some((row) => ledgerKey(row, waitingTerminals.has(row.id)) === key)) target = null;
          }
          setDrag((current) =>
            current && sameTarget(current.target, target) ? current : current && { ...current, target },
          );
          follow();
        },
        onEnd: (at) => {
          reset();
          const composer = document.elementFromPoint(at.x, at.y)?.closest(".composer");
          if (composer) mentionInComposer(selection.has(thread.id) ? orderedRef.current.filter((row) => selection.has(row.id)) : [thread], selectedThread);
          else if (reorder && target) void finishDrop(thread, section, target, { sectionsRef, putThread, pushToast });
        },
        onCancel: reset,
      });
    },
    onActionPress(event, thread, section) {
      if (event.button !== 0 || !tree.current) return;
      event.stopPropagation();
      const list = tree.current;
      const verb = sweepVerbs[section] ?? "settle";
      const same = (row: Thread) =>
        sectionsRef.current[section].some((entry) => entry.id === row.id);
      let ids: string[] = [];
      const sweepTo = (id: string | null) => {
        if (!id) return;
        ids = sweepIds(orderedRef.current, thread.id, id, same);
        setSweep({ verb, ids: new Set(ids) });
      };
      trackPress(event, {
        onStart: () => sweepTo(thread.id),
        onMove: (y) => sweepTo(threadIdAt(list, y)),
        onEnd: () => {
          setSweep(null);
          const swept = orderedRef.current.filter((row) => ids.includes(row.id));
          if (verb === "settle") void settleThreads(swept);
          else if (verb === "unsettle") void unsettleThreads(swept);
          else void wakeThreads(swept);
        },
        onCancel: () => setSweep(null),
      });
    },
    onMenu(event, thread) {
      if (selection.has(thread.id) && selection.size > 1) {
        const picked = orderedRef.current.filter((row) => selection.has(row.id));
        setMenu({
          x: event.clientX,
          y: event.clientY,
          label: `Actions for ${picked.length} chats`,
          items: bulkMenuItems(picked, presets, setSnoozing, setDeleting),
        });
        return;
      }
      setSelection(new Set());
      setFocusId(thread.id);
      const project = list.find((p) => p.id === thread.project_id);
      const branch =
        thread.worktree?.branch ??
        useWorkspace.getState().managed.data?.targets.find((t) => t.project_id === thread.project_id)?.branch ??
        null;
      const filterActive = projectFilter.length > 0;
      setMenu({
        x: event.clientX,
        y: event.clientY,
        label: `Actions for ${thread.title}`,
        threadId: thread.id,
        kind: "row",
        items: threadMenuItems({
          thread,
          branch,
          projectName: project?.name ?? "this project",
          filterActive,
          presets,
          onRename: () => setRenaming(thread.id),
          onCustomSnooze: setSnoozing,
          onDelete: setDeleting,
          onFilter: () => setPrefs({ projectFilter: filterActive ? [] : [thread.project_id] }),
        }),
      });
    },
    onSettle: (thread) => void settleThreads([thread]),
    onUnsettle: (thread) => void unsettleThreads([thread]),
    onWake: (thread) => void wakeThreads([thread]),
    onUnpin: (thread) => void unpinThreads([thread]),
    onSnooze(event, thread) {
      const trigger = event.currentTarget instanceof HTMLElement ? event.currentTarget : undefined;
      setFocusId(thread.id);
      setMenu({
        x: event.clientX,
        y: event.clientY,
        label: "Snooze chat",
        threadId: thread.id,
        kind: "snooze",
        trigger,
        hash: window.location.hash,
        items: snoozeChildren([thread], presets, () => setSnoozing([thread])),
      });
    },
    onRowFocus: setFocusId,
    onDismissWoke: (thread) => void dismissWoke(thread),
    onFiles(thread, files) {
      useDraftStore.getState().drop(thread.id, files);
      navigate({ name: "thread", id: thread.id });
    },
  });

  const onTreeKey = (event: React.KeyboardEvent) => handleTreeKey(event, { tree, threads: useWorkspace.getState().threads, setRenaming, actions });

  const flatShowProject = !foldersView && !ledger && projectFilter.length !== 1 && list.length > 1;
  const settledRows = useMemo(() => shown.settled.slice(0, Math.max(settledVisible, 1)), [shown.settled, settledVisible]);
  const ledgerGroups = useMemo(
    () => (ledger ? ledgerGroupsOf(shown.active, waitingTerminals) : []),
    [ledger, shown.active, waitingTerminals],
  );
  const { folders, strays } = useMemo(() => {
    if (!foldersView) return { folders: [], strays: [] };
    const all = foldersOf(
      projectFilter.length > 0 ? list.filter((p) => projectFilter.includes(p.id)) : list,
      shown.active,
      groupingCatalog?.groups.map((g) => ({ key: g.key, label: g.label, projectIds: g.members.map((m) => m.project_id) })) ?? null,
      projectSort,
      threadSort,
    );
    const folders = activeOnly ? all.filter((folder) => folder.threads.length > 0) : all;
    // Threads outside every visible folder still need a row.
    const inFolders = new Set(folders.flatMap((folder) => folder.threads.map((thread) => thread.id)));
    return { folders, strays: shown.active.filter((thread) => !inFolders.has(thread.id)) };
  }, [foldersView, projectFilter, list, shown.active, groupingCatalog, projectSort, threadSort, activeOnly]);
  const groupOpen = (id: "working" | "snoozed" | "settled") => closedGroups[id] ?? id !== "settled";
  const drawn = drawnOrder({
    sections: shown, ledger, waiting: waitingTerminals,
    folders: foldersView ? folders : null,
    strays,
    folderOpen: (folder) => closedGroups[`folder:${folder.key}`] !== false,
    groupOpen: (id) => groupOpen(id) || drag !== null,
    settled: settledRows,
  });
  orderedRef.current = drawn;
  const jumpRank = new Map(
    orderedRef.current
      .filter((thread) => !thread.lifecycle?.settled_at)
      .slice(0, 9)
      .map((thread, at) => [thread.id, at + 1]),
  );
  const drawnIdSet = new Set(orderedRef.current.map((thread) => thread.id));
  const disambiguators = useMemo(() => {
    const groups: (readonly Thread[])[] = [shown.pinned, settledRows, shown.snoozed];
    if (ledger) {
      for (const group of ledgerGroups) groups.push(group.rows);
    } else if (foldersView) {
      for (const folder of folders) groups.push(folder.threads);
      groups.push(strays);
    } else {
      groups.push(shown.active);
    }
    return collectDuplicateDisambiguators(groups);
  }, [shown.pinned, settledRows, shown.snoozed, shown.active, ledger, ledgerGroups, foldersView, folders, strays]);
  const drawnIds = orderedRef.current.map((thread) => thread.id).join("\n");
  useEffect(() => {
    useDrawnOrder.getState().set(drawnIds ? drawnIds.split("\n") : []);
  }, [drawnIds]);
  useEffect(() => () => useDrawnOrder.getState().set(null), []);

  const firstRow = orderedRef.current[0]?.id ?? null;
  const rovingId =
    focusId && drawnIdSet.has(focusId) ? focusId : selectedThread && drawnIdSet.has(selectedThread) ? selectedThread : firstRow;

  const row = (
    thread: Thread,
    section: SidebarSection,
    options: { nested?: boolean; showProject?: boolean } = {},
  ) => {
    const { nested = false, showProject = false } = options;
    const dragged = drag?.id === thread.id;
    const verb = dragged
      ? dropVerb(drag.from, drag.target?.section ?? null)
      : sweep?.ids.has(thread.id)
        ? sweep.verb
        : null;
    const bots = threadBots.byThread.get(thread.id);
    return (
      <ThreadRow
        key={thread.id}
        jumpHint={jumpHeld && menu?.threadId !== thread.id ? jumpRank.get(thread.id) ?? null : null}
        thread={thread}
        section={section}
        selected={thread.id === selectedThread}
        multiline={multilineRows}
        multiSelected={selection.has(thread.id)}
        focusable={thread.id === rovingId}
        dragging={dragged}
        highlighted={false}
        nested={nested}
        showProject={showProject}
        ledger={ledger}
        verb={verb}
        actions={actions}
        disambiguator={disambiguators.get(thread.id) ?? null}
        bots={bots}
        menuOpen={menu?.threadId === thread.id}
        snoozeOpen={menu?.threadId === thread.id && menu?.kind === "snooze"}
      />
    );
  };

  const dragTarget = drag?.target?.section ?? null;
  const dragging = drag !== null;
  const noActiveRows = shown.active.length === 0 && emptyProjects.length === 0;
  const hasShelf = !activeOnly && (shown.snoozed.length > 0 || shown.settled.length > 0 || dragging);
  const activeEmpty = activeOnly && shown.pinned.length === 0 && shown.active.length === 0 && folders.length === 0;

  // Navigation changes the selected thread, not the project headers. Keep one current
  // set of headers while drawing thread selection and keyboard state on every pass.
  const folderRows = useMemo(() => {
    const emptyIds = new Set(emptyProjects.map((project) => project.id));
    const setGroupingOverride = (projectId: string, mode: ProjectGroupingMode | null) => {
      const next = { ...projectGroupingOverrides };
      if (mode === null) delete next[projectId];
      else next[projectId] = mode;
      setPrefs({ projectGroupingOverrides: next });
    };
    return folders.map((folder) => {
      const key = `folder:${folder.key}`;
      const hasThreads = folder.threads.length > 0;
      const collapsed = hasThreads ? closedGroups[key] === false : closedGroups[key] !== true;
      const bare = hasThreads ? [] : folder.projects.filter((project) => emptyIds.has(project.id));
      const warnings = bare.filter((project) => !project.trusted)
        .map((project) => <EmptyProjectRow key={project.id} project={project} />);
      if (warnings.length && warnings.length === bare.length) return { header: warnings, threads: [] };
      const summary = summarizeFolder(folder, shown, waitingTerminals);
      const header = [
        ...warnings,
        <FolderHeader
          key={key}
          project={folder.project}
          label={folder.label}
          collapsed={collapsed}
          count={summary.count}
          needs={summary.needs}
          inboxProject={summary.inboxProject ?? null}
          onToggle={() => toggleGroup(key, hasThreads)}
          onMenu={(event) => setMenu({
            x: event.clientX,
            y: event.clientY,
            label: `Actions for ${folder.label}`,
            items: folderMenuItems(folder, { projectGroupingOverrides, projectGrouping, setGroupingOverride }),
          })}
        />,
      ];
      if (!collapsed && !hasThreads) header.push(<li key={`${key}:empty`} className="folder-empty">{summary.emptyLabel}</li>);
      return { header, threads: collapsed ? [] : folder.threads };
    });
  }, [folders, emptyProjects, projectGroupingOverrides, setPrefs, closedGroups, shown, waitingTerminals, toggleGroup, projectGrouping, setMenu]);

  return (
    <nav ref={nav} className="sidebar" aria-label="Workspace" aria-hidden={inert || undefined} inert={inert || undefined}>
      <SidebarTopBar route={route} onQuickJump={() => setPalette("root")} />
      <SidebarNav route={route} />
      <SidebarProjectsHeader
        activeOnly={activeOnly}
        onActiveOnlyChange={setActiveOnly}
        onAddProject={() => setPalette("add-project")}
        filterSlot={<ProjectFilter projects={list} />}
      />
        <div className="sidebar-scroll" ref={tree} onKeyDown={onTreeKey} data-dragging={dragging || undefined}>
          {projectsError && !projectsData ? (
            <ErrorState compact title="Couldn't load projects" failure={projectsError} onRetry={() => void refreshAll()} />
          ) : threadError && !threadsLoaded ? (
            <ErrorState compact title="Couldn't load chats" failure={threadError} onRetry={() => void refreshAll()} />
          ) : !projectsData || (list.length > 0 && !threadsLoaded) ? (
            <Loading label="Loading chats" rows={5} />
          ) : (
            <>
              <ul className="thread-list">
                <DraftRow route={route} />
                {dragging ? <DragBoundary label="Pinned" section="pinned" active={dragTarget === "pinned"} /> : null}
                {shown.pinned.length ? <li className="side-label">Pinned</li> : null}
                {shown.pinned.map((thread) => row(thread, "pinned", { showProject: flatShowProject }))}
                {dragging ? <DragBoundary label="Active" section="active" active={dragTarget === "active"} /> : null}
                {!foldersView && !ledger && shown.active.length ? <li className="side-label">Active chats</li> : null}
                {ledger
                  ? ledgerGroups.map((group) =>
                      group.rows.length === 0
                        ? null
                        : [
                            <li key={`ledger:${group.key}`} className="ledger-head" data-tone={group.tone}>
                              <span>{group.label}</span>
                              <span className="group-count">{group.rows.length}</span>
                            </li>,
                            ...group.rows.map((thread) => row(thread, "active")),
                          ],
                    )
                  : foldersView
                  ? folderRows.map(({ header, threads }) => [
                      ...header,
                      ...threads.map((thread) => row(thread, "active", { nested: true })),
                    ])
                  : shown.active.map((thread) => row(thread, "active", { showProject: flatShowProject }))}
                {strays.map((thread) => row(thread, "active", { showProject: true }))}
                {activeEmpty ? <li className="sidebar-empty">No active chats</li> : null}
                {foldersView ? null : emptyProjects.map((project) => <EmptyProjectRow key={project.id} project={project} />)}
                {dragging && noActiveRows ? (
                  <DropPlaceholder label="Active" section="active" active={dragTarget === "active"} />
                ) : null}
              </ul>
              {hasShelf ? (
                <div className="sidebar-groups">
                  {shown.snoozed.length > 0 ? (
                    <Group id="snoozed" label="Snoozed" count={shown.snoozed.length} defaultOpen>
                      {shown.snoozed.map((thread) => row(thread, "snoozed", { showProject: flatShowProject }))}
                    </Group>
                  ) : null}
                  {shown.settled.length > 0 || dragging ? (
                    <Group
                      id="settled"
                      label="Settled"
                      count={shown.settled.length}
                      defaultOpen={false}
                      dropSection="settled"
                      forceOpen={dragging}
                    >
                      {settledRows.map((thread) => row(thread, "settled", { showProject: flatShowProject }))}
                      {shown.settled.length === 0 ? (
                        <DropPlaceholder label="Settled" section="settled" active={dragTarget === "settled"} />
                      ) : null}
                      {shown.settled.length > settledRows.length ? (
                        <li>
                          <button
                            type="button"
                            className="show-more"
                            onClick={() => setSettledVisible(settledVisible + SETTLED_PAGE)}
                          >
                            Show {Math.min(SETTLED_PAGE, shown.settled.length - settledRows.length)} more
                          </button>
                        </li>
                      ) : null}
                    </Group>
                  ) : null}
                </div>
              ) : null}
            </>
          )}
        </div>
      <SidebarFoot route={route} />
      <SidebarRail />
      <Presence>
        {menu ? <Menu x={menu.x} y={menu.y} label={menu.label} items={menu.items} trigger={menu.trigger} onClose={closeMenu} /> : null}
      </Presence>
      {renamingThread ? (
        <RenameThreadDialog thread={renamingThread} fallbackFocus={threadLinkFallback([renamingThread], () => tree.current)} onClose={() => setRenaming(null)} />
      ) : null}
      {snoozing ? (
        <CustomSnoozeDialog threads={snoozing} fallbackFocus={threadLinkFallback(snoozing, () => tree.current)} onClose={() => setSnoozing(null)} />
      ) : null}
      {deleting ? (
        <Suspense fallback={null}>
          <DeleteThreadsDialog key={deleting.map((thread) => thread.id).join(",")} threads={deleting} onClose={() => setDeletingState(null)} />
        </Suspense>
      ) : null}
    </nav>
  );
}
