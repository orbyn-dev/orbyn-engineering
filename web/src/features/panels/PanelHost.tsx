import { Check, CloudOff, FolderOpen, ListChecks, Maximize2, Minimize2, RefreshCw, X } from "lucide-react";
import type { CSSProperties, KeyboardEvent, ReactNode } from "react";
import { flushSync } from "react-dom";
import { captureFocusReturn } from "../../ui/focusReturn";
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { Thread } from "../../api/types";
import { SESSION_TAB, isBotTab, isDynamicTab, isFileTab, isSessionTab, parseBotTab, parseFileTab, useUi, type BuiltinTab, type RightTab } from "../../product/state/ui";
import { IconButton } from "../../ui/controls";
import type { ActivitySections } from "./activity/ActivityPanel";
import { PanelBody } from "./PanelBody";
import { EditorTitleExtras } from "./editor/EditorTitleExtras";
import { SaveChangesDialog } from "./editor/SaveChangesDialog";
import { isDirty, isLocked, saveSession, sessionOfTab, useEditorSessions, type EditorSession } from "./editor/editorSessions";
import { useFileTabMenu, withFileItems } from "./editor/useFileTabMenu";
import { threadPathOf, useExplorer, useFileTabNames } from "../workspace";
import { useWorkspace } from "../../product/state/workspace";
import { api } from "../../api/client";
import { useAsync } from "../../lib/useAsync";
import { closeTabShortcut, commandShortcut, formatShortcut } from "../../product/shell/shortcuts";
import { usePanelShortcuts } from "./usePanelShortcuts";
import { PanelEmpty } from "./strip/PanelEmpty";
import { PanelResizer } from "./strip/PanelResizer";
import "./strip/panelWorkflow.css";
import { PanelTabBar } from "./strip/PanelTabBar";
import { deviceLauncherItem } from "./strip/launcher";
import { moveIndex, useTabDrag } from "./strip/tabDrag";
import { repoLabel, useThreadRepos } from "../repos";
import { FLUSH_TABS, LAUNCHER_COMMANDS, NEEDS_NETWORK, PHONE_CTRL_WIDTH, PHONE_TAB_MIN_WIDTH, PRIMARY_TAB_IDS, RIGHT_TABS, WAITING_LINE, fileTabFolders, orderChanged, tabOf, tabSlots, visibleTabs, type TabSlotPitches } from "./strip/tabs";
import { PANEL_DEFAULT } from "./strip/panelWidth";
import { useConnectionKind } from "../../product/state/connection";
import { useLayoutWidth } from "../../lib/useLayout";
import { Menu, type MenuItem } from "../../ui/Menu";
import { Presence } from "../../ui/Presence";
import { useAgentWaiting, useDevicesEntry } from "../devices";
import { useCrewFlag } from "../crew";

export { PanelResizer };
/** The strip's side padding (8 px each side), and the width of the "..." menu. */
const STRIP_PAD = 16;
const MORE_MENU_WIDTH = 190;
const SECONDARY_ORDER: readonly BuiltinTab[] = ["activity", "tools"];

/**
 * How the panel sits in the window: "docked" beside the thread, "overlay" over its right side under
 * the header (medium and small windows), or "sheet" in place of the thread (phone).
 */
export type PanelMode = "docked" | "overlay" | "sheet";
const TAB_ID = "context-tab-";
/** A tab's DOM id: dynamic tabs (files, bots) can hold arbitrary characters that an id cannot. */
const domId = (id: RightTab) =>
  isDynamicTab(id) ? `${isBotTab(id) ? "b" : "f"}${[...id].reduce((hash, char) => (hash * 31 + char.charCodeAt(0)) >>> 0, 7).toString(36)}` : id;
const tabSelector = (id: RightTab) => `[data-tab="${CSS.escape(id)}"] [role="tab"]`;

export function PanelHost({
  thread,
  mode,
  closing,
  moves,
  maximized,
  botTabMeta,
  renderBotTab,
  renderSessionPanel,
  activitySections,
  onToggleMaximize,
  onReturn,
}: {
  thread: Thread;
  mode: PanelMode;
  closing: boolean;
  /** False while the panel is part of the page as it first appeared. */
  moves: boolean;
  maximized: boolean;
  botTabMeta?: (botId: string) => { label: string; icon: ReactNode } | null;
  renderBotTab?: (botId: string) => ReactNode;
  renderSessionPanel?: () => ReactNode;
  activitySections?: ActivitySections;
  onToggleMaximize(): void;
  onReturn(): void;
}) {
  const order = useUi((state) => state.panelTabOrder);
  const closedTabs = useUi((state) => state.panelTabsClosed);
  const devices = useDevicesEntry();
  const phone = useLayoutWidth() === "phone";
  const crewPreview = useCrewFlag();
  const devicesShown = devices.state === "ready" && devices.enabled, waiting = useAgentWaiting(devicesShown);
  const checkoutTab = order.some((id) => {
    const file = isFileTab(id) ? parseFileTab(id) : null;
    return (file?.kind === "explorer" || file?.kind === "worktree") && file.projectId === thread.project_id;
  });
  const checkout = useExplorer((state) => checkoutTab ? state.worktrees[thread.project_id] : undefined);
  useLayoutEffect(() => {
    if (checkoutTab && !checkout) void useExplorer.getState().loadWorktrees(thread.project_id, { thread: thread.id });
  }, [checkoutTab, checkout, thread.id, thread.project_id]);
  const rowIds = useMemo(
    () => order.filter((id) => {
      const file = isFileTab(id) ? parseFileTab(id) : null;
      if (file?.kind === "worktree" || file?.kind === "explorer") {
        if (file.projectId !== thread.project_id || (file.kind === "explorer" && file.repoId) || !checkout?.data
          || checkout.data.project_id !== thread.project_id) return false;
        const row = checkout.data.worktrees.find((entry) => entry.id === file.worktreeId);
        if (!row) return false;
        const ownManaged = thread.worktree != null && (
          row.threads.some((entry) => entry.id === thread.id) || thread.worktree.path === row.path
        );
        if (file.kind === "worktree") return ownManaged;
        if (threadPathOf(row.path, thread.cwd, file.path) === null) return false;
        return row.read_only_reason !== "missing" || ownManaged;
      }
      if (isDynamicTab(id)) return !isSessionTab(id) || crewPreview;
      return !closedTabs.includes(id) && (id !== "devices" || devicesShown) && (id !== "crew" || crewPreview);
    }),
    [order, closedTabs, devicesShown, crewPreview, checkout, thread.id, thread.project_id, thread.cwd, thread.worktree],
  );
  // With no surface chosen yet, or the chosen one closed, the panel shows the first in the row; with none open, it is empty.
  const chosen = useUi((state) => state.panelTab);
  const tab: RightTab | null = chosen && rowIds.includes(chosen) ? chosen : (rowIds[0] ?? null);
  const toggle = useUi((state) => state.togglePanel);
  const closeTab = useUi((state) => state.closePanelTab);
  const reopenTab = useUi((state) => state.reopenPanelTab);
  const moveTab = useUi((state) => state.movePanelTab);
  const closeOthers = useUi((state) => state.closeOtherPanelTabs);
  const closeAll = useUi((state) => state.closeAllPanelTabs);
  const resetTabs = useUi((state) => state.resetPanelTabs);
  const width = useUi((state) => state.panelWidth);
  const reading = useUi((state) => state.workspaceLayout === "reading");
  const readingDrawer = reading && mode === "docked";

  const list = useRef<HTMLDivElement>(null);
  const strip = useRef<HTMLElement>(null);
  const kind = useConnectionKind();
  const keymap = useAsync("keybindings", (signal) => api.keybindings(signal));
  // Every tab keeps its width until the strip is full; overflow tabs fold into "..." and the open tab always shows.
  const [slots, setSlots] = useState(Number.POSITIVE_INFINITY);
  const [promoted, setPromoted] = useState<RightTab | null>(null);
  const [said, setSaid] = useState("");
  const [plusMenu, setPlusMenu] = useState<{ x: number; y: number } | null>(null);
  const [moreMenu, setMoreMenu] = useState<{ x: number; y: number } | null>(null);
  const [tabMenu, setTabMenu] = useState<{ x: number; y: number } | null>(null);
  const count = rowIds.length;
  // A file of another repository names its repository on its tab and under its title; the thread's repositories are asked only while one is open.
  const hasRepoTab = rowIds.some((id) => { const file = parseFileTab(id); return file?.kind === "thread" && file.repoId !== undefined; });
  const threadRepos = useThreadRepos(thread.id, 0, hasRepoTab).repos;
  const repoName = useCallback((repoId: string): string | undefined => {
    const found = threadRepos?.find((repo) => repo.repo_id === repoId);
    return found ? repoLabel(found.name) : undefined;
  }, [threadRepos]);
  // The line beside the open file's name: the worktree it is in, and for another project's, which project.
  const target = tab ? parseFileTab(tab) : null;
  // An issue or attachment tab has no folder: only a file of another worktree has names to look up.
  const placed = target && (target.kind === "explorer" || target.kind === "worktree") ? target : null;
  const names = useFileTabNames(placed ? placed.projectId : "", placed ? placed.worktreeId : "", thread.id);
  // A folder outside Git has nothing to compare with: Changes is offered greyed out, and the empty panel says why.
  // A Jujutsu checkout is no Git repository either, but has changes to show: only a folder with neither is gitless.
  const notGit = useWorkspace((state) => state.projects.data?.find((one) => one.id === thread.project_id)?.is_git === false);
  const jj = useAsync(`jj-gate:${thread.id}:${notGit}`, (signal) => (notGit ? api.jjStatus(thread.id, signal) : Promise.resolve(null)));
  const gitless = notGit && jj.status === "ready" && jj.data === null;
  const subtitle =
    target === null ? null
    : target.kind === "attachment" ? "Attachment"
    : target.kind === "thread" ? (target.repoId !== undefined ? (repoName(target.repoId) ?? null) : (thread.worktree?.branch ?? null))
    : placed === null || !names.worktree ? null
    : placed.projectId === thread.project_id || !names.project ? names.worktree : `${names.project} · ${names.worktree}`;
  const latest = useRef({ count });
  latest.current = { count };
  const refit = useCallback(() => {
    const head = strip.current;
    if (!head) return;
    // A strip with no width yet (not laid out, or hidden) folds nothing.
    if (head.clientWidth === 0) {
      setSlots((prev) => (prev === Number.POSITIVE_INFINITY ? prev : Number.POSITIVE_INFINITY));
      return;
    }
    const end = head.querySelector<HTMLElement>(".ctx-end");
    // A docked panel's strip also stops short of the title bar's end, so its real padding can exceed the usual 16 px.
    const style = getComputedStyle(head);
    const pad = Math.max(STRIP_PAD, (parseFloat(style.paddingLeft) || 0) + (parseFloat(style.paddingRight) || 0));
    const room = head.clientWidth - pad - (end?.offsetWidth ?? 0);
    const gap = parseFloat(style.columnGap) || 2;
    const coarseOrNarrow = typeof window !== "undefined" && window.matchMedia("(max-width: 640px), (pointer: coarse)").matches;
    const addBtn = head.querySelector<HTMLElement>(".ctx-add");
    const tabEl = head.querySelector<HTMLElement>(".ctx-tab");
    const pitches: TabSlotPitches | undefined = coarseOrNarrow
      ? {
          tabMinWidth: tabEl ? Math.max(PHONE_TAB_MIN_WIDTH, parseFloat(getComputedStyle(tabEl).minWidth) || 0) : PHONE_TAB_MIN_WIDTH,
          addWidth: addBtn && addBtn.offsetWidth > 0 ? addBtn.offsetWidth : PHONE_CTRL_WIDTH,
          moreWidth: PHONE_CTRL_WIDTH,
        }
      : undefined;
    const next = tabSlots(room, latest.current.count, gap, pitches);
    setSlots((prev) => (prev === next ? prev : next));
  }, []);
  useLayoutEffect(() => {
    const head = strip.current;
    if (!head) return;
    refit();
    let raf = 0;
    const scheduleRefit = () => {
      if (raf !== 0) return;
      raf = requestAnimationFrame(() => {
        raf = 0;
        refit();
      });
    };
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(scheduleRefit);
    observer?.observe(head);
    const barEnd = document.querySelector(".titlebar-end");
    if (barEnd) observer?.observe(barEnd);
    const titlebar = head.closest(".shell")?.querySelector(":scope > .titlebar");
    const mutations = titlebar && typeof MutationObserver !== "undefined" ? new MutationObserver(scheduleRefit) : null;
    if (titlebar) mutations?.observe(titlebar, { attributes: true, attributeFilter: ["data-nav", "data-bar"] });
    const coarseMedia = typeof window !== "undefined" && typeof window.matchMedia === "function"
      ? window.matchMedia("(max-width: 640px), (pointer: coarse)")
      : null;
    coarseMedia?.addEventListener?.("change", scheduleRefit);
    return () => {
      if (raf !== 0) cancelAnimationFrame(raf);
      observer?.disconnect();
      mutations?.disconnect();
      coarseMedia?.removeEventListener?.("change", scheduleRefit);
    };
  }, [refit]);
  useLayoutEffect(refit, [count, mode, maximized, reading, refit]);
  // A hidden tab that became the open one by any route keeps the slot it took.
  const { shown, hidden, holder } = useMemo(() => visibleTabs(rowIds, tab, promoted, slots), [rowIds, tab, promoted, slots]);
  useLayoutEffect(() => {
    if (holder !== promoted) setPromoted(holder);
  }, [holder, promoted]);
  const folded = hidden.length > 0;
  const { drag, start: startDrag, wasDrag } = useTabDrag({
    list,
    shown,
    onMove: (id, to) => {
      moveTab(id, moveIndex(order, shown, id, to));
      setSaid("Tab moved");
    },
  });

  const cwd = useWorkspace((state) => state.threads[thread.id]?.cwd ?? "");
  // Primitive dirty-key selector so typing in an already-dirty file triggers zero PanelHost re-renders.
  const dirtyKey = useEditorSessions((state) => {
    let key = "";
    for (const id of order) {
      if (!isFileTab(id)) continue;
      if (isDirty(sessionOfTab(state.sessions, thread.id, cwd, id))) key += `${id}\0`;
    }
    return key;
  });
  const dirtySet = useMemo(() => {
    const set = new Set<string>();
    if (dirtyKey) {
      for (const id of dirtyKey.split("\0")) if (id) set.add(id);
    }
    return set;
  }, [dirtyKey]);
  // Read-only previews say so once in their banner and offer Open in Code; drop the duplicate header filename and pill.
  const lockedTab = useEditorSessions((state) => (tab !== null && isFileTab(tab) ? isLocked(state.locked, thread.id, tab) : false));
  // Closed file tabs leave the order, so this includes every file folded into More tabs too.
  const folders = useMemo(() => fileTabFolders(order, repoName), [order, repoName]);
  const tabMeta = useCallback((id: RightTab) => {
    const botId = parseBotTab(id);
    const custom = botId !== null ? botTabMeta?.(botId) : null;
    const fallback = tabOf(id, repoName);
    const file = parseFileTab(id);
    const path = file && "path" in file ? file.path : file?.kind === "attachment" ? file.name : undefined;
    const folder = folders.get(id);
    const label = custom?.label ?? (folder ? `${folder} · ${fallback.label}` : fallback.label);
    const dirty = dirtySet.has(id);
    const count = id === "devices" && waiting > 0 ? waiting : undefined;
    return {
      label, title: path, hideIcon: Boolean(folder), icon: fallback.icon, iconNode: custom?.icon, dirty, waiting: count,
      ariaLabel: dirty ? `${label}, unsaved changes` : count ? `${label}, ${count} request${count === 1 ? "" : "s"} waiting` : label,
    };
  }, [botTabMeta, repoName, folders, dirtySet, waiting]);
  const focusTab = useCallback((id: RightTab) => requestAnimationFrame(() => list.current?.querySelector<HTMLElement>(tabSelector(id))?.focus()), []);
  const hiddenAttention = hidden.some((id) => (id === "devices" && waiting > 0) || dirtySet.has(id));
  const hiddenTabs = useMemo<MenuItem[]>(() => hidden.map((id) => {
    const { label, title, ariaLabel, dirty, waiting: requests, icon: Icon, iconNode } = tabMeta(id);
    return {
      label: ariaLabel,
      title,
      icon: iconNode ?? <Icon size={14} aria-hidden />,
      content: <span className="panel-menu-row">
        <span>{label}</span>
        {dirty || requests ? <span className="panel-menu-status" data-attention>{dirty ? "Unsaved" : "Waiting"}</span> : null}
      </span>,
      onSelect: () => {
        setPromoted(id);
        toggle(id);
        focusTab(id);
      },
    };
  }), [hidden, tabMeta, toggle, focusTab]);
  const launcher = useMemo<MenuItem[]>(() => {
    const markOpen = (id: RightTab, item: MenuItem): MenuItem => {
      if (!rowIds.includes(id)) return item;
      const current = id === tab;
      return {
        ...item,
        selected: current,
        title: item.disabled ? item.title : current ? "Current tab" : "Open",
        content: <span className="panel-menu-row">
          {item.content ?? <span>{item.label}</span>}
          {current ? <Check size={14} aria-hidden /> : <span className="panel-menu-status">Open</span>}
        </span>,
      };
    };
    // The "+" lists everything that can be opened; choosing one already open shows it. Reset tab order shows once the order has changed.
    // A phone does not show the Devices row; a missing route or no tools draws it disabled, a failure leaves it out.
    const devicesItem: MenuItem[] = phone || devices.state === "loading" || devices.state === "failed" ? [] : [markOpen("devices", {
      ...deviceLauncherItem(devices.enabled, devices.reason),
      onSelect: () => reopenTab("devices"),
    })];
    const launcherItem = (id: BuiltinTab): MenuItem | null => {
      const entry = RIGHT_TABS.find((one) => one.id === id);
      if (!entry) return null;
      const Icon = entry.icon;
      const key = LAUNCHER_COMMANDS[id] ? commandShortcut(keymap.data?.rules, LAUNCHER_COMMANDS[id]!) : null;
      return markOpen(id, {
        label: entry.label,
        icon: <Icon size={14} aria-hidden />,
        shortcut: key ? formatShortcut(key) : undefined,
        disabled: gitless && id === "diff",
        onSelect: () => reopenTab(id),
      });
    };
    const openFileItem: MenuItem = {
      label: "Open file…",
      icon: <FolderOpen size={14} aria-hidden />,
      shortcut: formatShortcut(commandShortcut(keymap.data?.rules, "filePicker.toggle") ?? ""),
      onSelect: () => useUi.getState().setPalette("files"),
    };
    // The 8 built-in tabs stay in the merged order; Session, Open file and Reset tab order follow them.
    const builtIns = [
      ...PRIMARY_TAB_IDS.map(launcherItem),
      ...SECONDARY_ORDER.map(launcherItem),
      ...(crewPreview ? [launcherItem("crew")] : []),
      ...devicesItem,
    ].filter((item): item is MenuItem => item !== null);
    const extras: MenuItem[] = [
      ...(crewPreview ? [markOpen(SESSION_TAB, {
        label: "Session",
        icon: <ListChecks size={14} aria-hidden />,
        onSelect: () => reopenTab(SESSION_TAB),
      })] : []),
      openFileItem,
    ].map((item, at) => (at === 0 && builtIns.length > 0 ? { ...item, separatorBefore: true } : item));
    const reset: MenuItem = { label: "Reset tab order", icon: <RefreshCw size={14} aria-hidden />, separatorBefore: true, onSelect: resetTabs };
    return [
      ...builtIns,
      ...extras,
      ...(orderChanged(order) ? [reset] : []),
    ];
  }, [rowIds, tab, phone, devices, keymap.data?.rules, gitless, crewPreview, order, reopenTab, resetTabs]);
  const plusButton = usePanelShortcuts(setPlusMenu, mode !== "sheet" && !closing ? onToggleMaximize : null, !closing);
  // A file with unsaved changes asks before its tab goes, one file at a time: Save, Don't save or Cancel. Closing several asks for each.
  const [pending, setPending] = useState<{
    ids: RightTab[]; then(): void; discard: Map<string, string>; scope: string;
  } | null>(null);
  const pendingSessions = useEditorSessions((state) => (pending !== null ? state.sessions : null));
  const scope = JSON.stringify([thread.id, cwd]);
  const closingScope = useRef<string | null>(null);
  useLayoutEffect(() => {
    closingScope.current = scope;
    setPending(null);
    return () => { closingScope.current = null; };
  }, [scope]);
  const guardClose = useCallback((ids: RightTab[], then: () => void) => {
    const liveSessions = useEditorSessions.getState().sessions;
    const liveSession = (id: RightTab) => (isFileTab(id) ? sessionOfTab(liveSessions, thread.id, cwd, id) : undefined);
    if (ids.some((id) => liveSession(id)?.saving)) {
      setSaid("A file is saving. Try closing it again after saving finishes.");
      return;
    }
    if (ids.some((id) => isDirty(liveSession(id)))) setPending({ ids, then, discard: new Map(), scope });
    else then();
  }, [thread.id, cwd, scope]);
  /** Closes a tab, then moves focus by the shared rule: the neighbouring tab, else the "+", never the page. */
  const closeNow = useCallback((id: RightTab) => {
    const at = rowIds.indexOf(id);
    const neighbour = rowIds[at + 1] ?? rowIds[at - 1];
    // A neighbour folded into "..." has no slot to hold focus: the tab that opens takes the last slot.
    const hiddenNext = neighbour !== undefined && !shown.includes(neighbour);
    const target =
      (neighbour ? list.current?.querySelector<HTMLElement>(tabSelector(neighbour)) : null) ?? plusButton.current ?? list.current;
    const back = captureFocusReturn(target);
    flushSync(() => closeTab(id));
    back.restore();
    if (hiddenNext) requestAnimationFrame(() => list.current?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')?.focus());
    setSaid("Tab closed");
  }, [rowIds, shown, plusButton, closeTab]);
  const closeWithFocus = useCallback((id: RightTab) => guardClose([id], () => closeNow(id)), [guardClose, closeNow]);
  // One Tab stop: the chosen tab. Arrows move between tabs, Delete closes one, Alt+Shift+Arrow moves it.
  const onTabKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const at = tab ? shown.indexOf(tab) : -1;
    const current = (event.target as HTMLElement).closest<HTMLElement>("[data-tab]")?.dataset.tab as RightTab | undefined;
    if (!current) return;
    if (event.altKey && event.shiftKey && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
      const neighbour = shown[shown.indexOf(current) + (event.key === "ArrowLeft" ? -1 : 1)];
      if (!neighbour) return;
      event.preventDefault();
      moveTab(current, order.indexOf(neighbour));
      setSaid("Tab moved");
      focusTab(current);
      return;
    }
    if ((event.key === "Delete" || event.key === "Backspace") && rowIds.length > 0) {
      event.preventDefault();
      closeWithFocus(current);
      return;
    }
    const next =
      event.key === "ArrowRight" ? (at + 1) % shown.length
      : event.key === "ArrowLeft" ? (at - 1 + shown.length) % shown.length
      : event.key === "Home" ? 0
      : event.key === "End" ? shown.length - 1
      : -1;
    const target = shown[next];
    if (!target) return;
    event.preventDefault();
    // The tab already open stays open: toggle would close the panel.
    if (target === tab) return;
    toggle(target);
    focusTab(target);
  };
  const closeKey = closeTabShortcut(keymap.data?.rules);
  const tabMenuItems = useMemo<MenuItem[]>(() => {
    if (tab === null) return [];
    const maximise: MenuItem[] =
      mode === "sheet" ? [] : [{ label: maximized ? "Restore" : "Maximise panel", icon: maximized ? <Minimize2 size={14} aria-hidden /> : <Maximize2 size={14} aria-hidden />, onSelect: onToggleMaximize }];
    return [
      ...(rowIds.length > 0
        ? [
            { label: "Close tab", icon: <X size={14} aria-hidden />, shortcut: closeKey, onSelect: () => closeWithFocus(tab) },
            ...(rowIds.length > 1
              ? [
                  { label: "Close other tabs", icon: <X size={14} aria-hidden />, onSelect: () => guardClose(rowIds.filter((one) => one !== tab), () => { closeOthers(tab); setSaid("Other tabs closed"); focusTab(tab); }) },
                  { label: "Close all tabs", icon: <X size={14} aria-hidden />, onSelect: () => guardClose(rowIds, () => { closeAll(); setSaid("All tabs closed. Nothing is open."); plusButton.current?.focus(); }) },
                ]
              : []),
          ]
        : []),
      ...maximise.map((item, at) => (at === 0 && rowIds.length > 0 ? { ...item, separatorBefore: true } : item)),
    ];
  }, [tab, mode, maximized, onToggleMaximize, rowIds, closeKey, closeWithFocus, guardClose, closeOthers, focusTab, closeAll, plusButton]);
  // A file's own items come first and the tab's own menu stays whole after them; the tab's repository name (its worktree's folder in the task folder) gives the file menu its absolute path.
  const fileItems = useFileTabMenu(thread.id, tab, () => tab && closeWithFocus(tab), closeKey, target?.kind === "thread" && target.repoId !== undefined ? threadRepos?.find((repo) => repo.repo_id === target.repoId)?.name : undefined);
  const menuItems = withFileItems(fileItems, tabMenuItems);
  // A discard only covers the text the person saw. Recheck every tab after
  // each decision so a late save or another edit cannot close a newer buffer.
  const unconfirmed = (current: Record<string, EditorSession>, discard: Map<string, string>) => {
    for (const id of pending?.ids ?? []) {
      if (!isFileTab(id)) continue;
      const file = sessionOfTab(current, thread.id, cwd, id);
      if (file && (file.saving || (isDirty(file) && discard.get(file.key) !== file.text))) return file;
    }
    return undefined;
  };
  const askedSession = pending?.scope === scope && pendingSessions ? unconfirmed(pendingSessions, pending.discard) : undefined;
  const nextAsked = (discard: Map<string, string>) => {
    if (!pending || closingScope.current !== pending.scope) return;
    const state = useEditorSessions.getState();
    if (unconfirmed(state.sessions, discard)) setPending({ ...pending, discard });
    else {
      setPending(null);
      for (const [key, text] of discard) {
        if (state.sessions[key]?.text === text) state.drop(key);
      }
      pending.then();
    }
  };
  return (
    <>
      {mode === "overlay" && !maximized ? <button type="button" className="context-scrim" tabIndex={-1} aria-label="Dismiss side panel" data-closing={closing || undefined} onClick={onReturn} /> : null}
      <aside
        className="context"
        inert={closing}
        aria-label="Thread context"
        data-closing={closing || undefined}
        data-moves={moves || undefined}
        data-maximized={maximized || undefined}
        data-mode={mode}
        style={mode !== "sheet" && !maximized && !readingDrawer ? { width: width ?? PANEL_DEFAULT, "--panel-request": `${width ?? PANEL_DEFAULT}px` } as CSSProperties : undefined}
      >
      {mode === "sheet" || maximized || readingDrawer ? null : <PanelResizer key={mode} />}
      <PanelTabBar
        stripRef={strip}
        listRef={list}
        shown={shown}
        active={tab}
        tabMeta={tabMeta}
        hiddenCount={hidden.length}
        hiddenAttention={hiddenAttention}
        domId={domId}
        panelPrefix="context-"
        drag={drag}
        onStartDrag={startDrag}
        wasDrag={wasDrag}
        onSelectTab={(id) => {
          if (tab !== id) toggle(id);
        }}
        onCloseTab={closeWithFocus}
        onTabKey={onTabKey}
        onTabContextMenu={(id, x, y) => {
          if (tab !== id) toggle(id);
          setTabMenu({ x, y });
        }}
        folded={folded}
        moreOpen={moreMenu !== null}
        onToggleMore={(rect) => setMoreMenu(moreMenu ? null : { x: rect.right - MORE_MENU_WIDTH, y: rect.bottom + 4 })}
        plusRef={plusButton}
        plusOpen={plusMenu !== null}
        onTogglePlus={(rect) => setPlusMenu(plusMenu ? null : { x: rect.right - 200, y: rect.bottom + 4 })}
        endControls={
          <>
            {mode !== "sheet" ? (
              <IconButton
                label="Maximise panel"
                title={maximized ? "Restore panel" : "Maximise panel"}
                pressed={maximized}
                onClick={onToggleMaximize}
              >
                {maximized ? <Minimize2 size={14} aria-hidden /> : <Maximize2 size={14} aria-hidden />}
              </IconButton>
            ) : null}
            <IconButton label="Close side panel" onClick={onReturn}>
              <X size={14} aria-hidden />
            </IconButton>
          </>
        }
      />
      {tab !== null && isFileTab(tab) ? (
        <div className="ctx-title">
          {lockedTab ? null : <b title={tabMeta(tab).title}>{tabOf(tab, repoName).label}</b>}
          {subtitle ? <span className="ctx-sub">{subtitle}</span> : null}
          {lockedTab ? null : <EditorTitleExtras threadId={thread.id} tabId={tab} onSave={() => { const own = sessionOfTab(useEditorSessions.getState().sessions, thread.id, cwd, tab); return own ? saveSession(own.key) : undefined; }} />}
        </div>
      ) : null}
      <Presence>{plusMenu ? <Menu x={plusMenu.x} y={plusMenu.y} label="Open a tab" heading="Open a tab" items={launcher} onClose={() => setPlusMenu(null)} /> : null}</Presence>
      <Presence>{moreMenu ? <Menu x={moreMenu.x} y={moreMenu.y} label="More tabs" items={hiddenTabs} onClose={() => setMoreMenu(null)} /> : null}</Presence>
      <Presence>{tabMenu ? <Menu x={tabMenu.x} y={tabMenu.y} label="Tab menu" items={menuItems} onClose={() => setTabMenu(null)} /> : null}</Presence>
      <div className="context-body" data-connection={kind ?? undefined}>
        {kind === "offline" && tab !== null && tab !== "browser" && NEEDS_NETWORK.includes(tab) ? (
          <p className="conn-banner conn-panel-banner" role="status">
            <CloudOff size={13} aria-hidden />
            <span>You’re offline.</span>
          </p>
        ) : null}
        {tab === null ? (
          <PanelEmpty onOpen={reopenTab} gitless={gitless} />
        ) : kind === "service-down" && tab !== "browser" ? (
          <div className="conn-wait">
            <b>Waiting for the Orbyn service</b>
            {isFileTab(tab) ? (
              <span>Files open again as soon as it is back.</span>
            ) : isBotTab(tab) ? (
              <span>Bot sessions open again as soon as it is back.</span>
            ) : isSessionTab(tab) ? (
              <span>Session shows again as soon as it is back.</span>
            ) : WAITING_LINE[tab as BuiltinTab] ? (
              <span>{WAITING_LINE[tab as BuiltinTab]}</span>
            ) : null}
          </div>
        ) : (
          <div id={`context-${domId(tab)}`} role="tabpanel" aria-labelledby={`${TAB_ID}${domId(tab)}`} className="tabpanel" data-flush={isDynamicTab(tab) || FLUSH_TABS.has(tab) || undefined}>
            <PanelBody
              tab={tab}
              thread={thread}
              renderBotTab={renderBotTab}
              renderSessionPanel={renderSessionPanel}
              activitySections={activitySections}
              repoName={target?.kind === "thread" && target.repoId !== undefined ? threadRepos?.find((repo) => repo.repo_id === target.repoId)?.name : undefined}
              onCloseTab={closeWithFocus}
            />
          </div>
        )}
      </div>
      <span className="sr-only" role="status" aria-live="polite">
        {said}
      </span>
      {pending && askedSession ? (
        <SaveChangesDialog
          key={askedSession.key}
          path={[askedSession.cwd, askedSession.repoName, askedSession.path].filter(Boolean).join("/")}
          saving={askedSession.saving}
          failed={!!askedSession.trouble}
          onCancel={() => setPending(null)}
          onDiscard={() => nextAsked(new Map(pending.discard).set(askedSession.key, askedSession.text))}
          onSave={() => {
            void saveSession(askedSession.key).then((saved) => {
              if (saved) nextAsked(pending.discard);
            });
          }}
        />
      ) : null}
    </aside>
    </>
  );
}
