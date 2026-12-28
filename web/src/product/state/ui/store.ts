import { create } from "zustand";
import { useWorkspace } from "../workspace";
import { isRecord, readJson, writeJson } from "../../../lib/storage";
import {
  DEFAULT_SIDEBAR_WIDTH,
  DRAFT_LAYOUT,
  RIGHT_TAB_IDS,
  defaultOrder,
  isDynamicTab,
  isFileTab,
  withTab,
  type BotTab,
  type ContextTab,
  type PaletteStart,
  type Prefs,
  type RightTab,
  type ThemeChoice,
  type ThreadNavigationOrigin,
  type ToastAction,
  type ToastKind,
  type ToastOptions,
} from "./types";
import { fileTabId, type FileTarget } from "./fileTab";
import { PREFS_KEY, currentLayout, defaults, layoutDefaults, withLayout } from "./defaults";
import { foldersMigrated, prefsOf, savedPrefs } from "./savedPrefs";

const TOAST_MS = 4000, MAX_TOASTS = 3;
let toastCounter = 0;
type ToastTimer = { handle: ReturnType<typeof setTimeout> | null; remainingMs: number; startedAt: number | null; paused: boolean };
const toastTimers = new Map<number, ToastTimer>();
const clearToastTimer = (id: number) => { const e = toastTimers.get(id); if (e?.handle != null) clearTimeout(e.handle); toastTimers.delete(id); };
export function syncReduceMotionAttr(panelAnimationMs: number): void {
  if (typeof document === "undefined") return;
  const osReduced = typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true;
  if (panelAnimationMs === 0 || osReduced) document.documentElement.dataset.reduceMotion = "true";
  else delete document.documentElement.dataset.reduceMotion;
}
const DRAFTS_KEY = "orbyn.drafts.v1";

function savedDrafts(): Record<string, string> {
  const raw = readJson<unknown>(DRAFTS_KEY);
  if (!isRecord(raw)) return {};
  return Object.fromEntries(Object.entries(raw).filter((entry): entry is [string, string] => typeof entry[1] === "string"));
}

/** How many closed panel tabs Reopen closed tab remembers for one thread. */
export const CLOSED_TABS_KEPT = 20;
/** The tabs closed last, newest at the end, per thread layout. Kept for this run only, never saved. */
const closedTabs = new Map<string, RightTab[]>();
/** Forgets every remembered closed tab; for tests. */
export const forgetClosedTabs = () => closedTabs.clear();
const rememberClosed = (layoutKey: string, tabs: RightTab[]) => {
  const { recoveryTab } = useUi.getState();
  if (recoveryTab) tabs = tabs.filter((id) => id !== recoveryTab);
  if (tabs.length === 0) return;
  const kept = [...(closedTabs.get(layoutKey) ?? []).filter((id) => !tabs.includes(id)), ...tabs];
  closedTabs.set(layoutKey, kept.slice(-CLOSED_TABS_KEPT));
};

/** Shell requests can precede the route change that mounts their destination panel. */
type PreviewRequest = string | { tabId: string; threadId?: string };

interface UiState extends Prefs {
  /** True while the integrated web IDE workspace owns the file editor and terminal panes. Never persisted. */
  ideIntegrated: boolean;
  setIdeIntegrated(on: boolean): void;
  /** Counts saved server preferences, so a mounted reader can read them again. Never persisted. */
  preferencesRevision: number;
  bumpPreferencesRevision(): void;
  terminalReveal: { threadId: string; group: string; nonce: number } | null;
  revealTerminal(threadId: string, group: string): void;
  drafts: Record<string, string>;
  palette: PaletteStart | null;
  setPalette(palette: PaletteStart | null): void;
  lastThreadId: string | null;
  toasts: { id: number; text: string; kind?: ToastKind; action?: ToastAction; busy?: boolean }[];
  pushToast(text: string, kind?: ToastKind, action?: ToastAction, options?: ToastOptions): number;
  dismissToast(id: number): void;
  pauseToast(id: number): void;
  resumeToast(id: number): void;
  syncReduceMotion(): void;
  /** The open welcome step, or null; not saved, so it lasts while the app runs. */
  welcomeStep: number | null;
  setWelcomeStep(step: number | null): void;
  /** True once, when the migration turned project folders on; not saved. */
  foldersNotice: boolean;
  /** Closes the notice; with `undo`, also turns project folders back off. */
  closeFoldersNotice(undo: boolean): void;
  setTheme(theme: ThemeChoice): void;
  /** A file the Files surface should open next, with the line to reveal and the repository of a multi-repository thread it is in. */
  fileReveal: ThreadNavigationOrigin & { path: string; line: number | null; nonce: number; repoId?: string } | null;
  revealFile(path: string, line: number | null, origin: ThreadNavigationOrigin, repoId?: string): void;
  consumeFileReveal(nonce: number): void;
  /** A message to scroll to when its thread is showing. */
  messageReveal: { threadId: string; messageId: string } | null;
  revealMessage(threadId: string, messageId: string): void;
  clearMessageReveal(): void;
  /** A file the Diff surface should scroll to. */
  diffReveal: ThreadNavigationOrigin & { path: string; nonce: number } | null;
  /** A commit the Diff surface should show next. */
  commitReveal: { sha: string; nonce: number } | null;
  revealCommit(sha: string): void;
  revealDiff(path: string, origin: ThreadNavigationOrigin): void;
  consumeDiffReveal(nonce: number): void;
  togglePanel(tab: ContextTab): void;
  /** Takes a surface out of this thread's tab row; closing the open one opens its neighbour, and the last one leaves the panel empty. */
  closePanelTab(tab: RightTab): void;
  recoveryTab?: BotTab;
  recoveryReturnTab?: RightTab | null;
  openRecoveryTab(tab: BotTab): void;
  retireRecoveryTab(): void;
  /** Closes every tab but this one, which opens. */
  closeOtherPanelTabs(tab: RightTab): void;
  /** Closes every tab: the panel stays open, empty. */
  closeAllPanelTabs(): void;
  /** Opens or focuses a surface or file tab without toggling it closed. */
  openPanelTab(tab: RightTab): void;
  /** Reopens the surface closed last, as the reopen shortcut does; false when none is closed. */
  reopenLastClosedPanelTab(): boolean;
  /** Opens a file from the left bar as a tab, or shows the one already open. */
  openFileTab(target: FileTarget): void;
  /** Moves a tab to `index` in the row's order. */
  movePanelTab(tab: RightTab, index: number): void;
  /** The default order. Which tabs are open stays as it is. */
  resetPanelTabs(): void;
  /** A URL to open, or an existing tab to reveal in the Browser panel. */
  previewRequest: PreviewRequest | null;
  /** Captured at enqueue time, before another thread can mount its browser. */
  previewThreadId: string | null;
  showInBrowser(url: PreviewRequest | null): void;
  consumePreview(threadId: string, request: PreviewRequest): boolean;
  closePanel(): void;
  setPanelOpen(open: boolean): void;
  /** On a phone-width window the panel starts closed and what happens there is not remembered. */
  setPanelNarrow(narrow: boolean): void;
  /** The remembered choice, held aside while a phone-width window uses its own. */
  desktopPanelOpen: boolean | null;
  setPanelAnimationMs(ms: number): void;
  setPanelMaximized(maximized: boolean): void;
  setPanelWidth(width: number | null): void;
  /** Shows another thread's layout, restoring what it last had. */
  setLayoutKey(key: string): void;
  /** A sent draft keeps its layout as a thread, and the next draft starts fresh. */
  adoptDraftLayout(threadId: string): void;
  toggleSidebar(): void;
  setSidebarWidth(width: number): void;
  resetSidebarWidth(): void;
  toggleGroup(group: string, fallback: boolean): void;
  setPrefs(
    prefs: Partial<Omit<Prefs, "layouts" | "layoutKey">>,
  ): void;
  setDraft(threadId: string, text: string): void;
  setLastThread(threadId: string): void;
}

export const useUi = create<UiState>((set, get) => {
  let navigationNonce = 0;
  const recoverySibling = () => {
    const { recoveryReturnTab: tab, recoveryTab, panelTabOrder, panelTabsClosed } = get();
    return tab && tab !== recoveryTab && panelTabOrder.includes(tab)
      && (isDynamicTab(tab) || !panelTabsClosed.includes(tab)) ? tab : null;
  };
  const savePrefs = () => {
    // A failed attempt is authorized by the live roster only. Never persist its bot-only tab.
    const { recoveryTab, ...state } = get();
    if (recoveryTab) {
      state.panelTabOrder = state.panelTabOrder.filter((id) => id !== recoveryTab);
      if (state.panelTab === recoveryTab) state.panelTab = recoverySibling();
    }
    const layouts = withLayout(state.layouts, state.layoutKey, currentLayout(state));
    set({ layouts });
    writeJson(PREFS_KEY, prefsOf({ ...state, layouts }));
  };
  const focusTabFields = (state: Pick<UiState, "panelTabOrder" | "panelTabsClosed">, tab: RightTab) => ({
    panelOpen: true,
    panelTab: tab,
    panelTabOrder: withTab(state.panelTabOrder, tab),
    panelTabsClosed: state.panelTabsClosed.filter((id) => id !== tab),
  });
  return {
    ...defaults,
    ...savedPrefs(),
    foldersNotice: foldersMigrated,
    closeFoldersNotice(undo) {
      set({ foldersNotice: false });
      if (undo) get().setPrefs({ projectFolders: false });
    },
    welcomeStep: null,
    setWelcomeStep(welcomeStep) {
      set({ welcomeStep });
    },
    terminalReveal: null,
    revealTerminal(threadId, group) {
      set((state) => ({
        ...focusTabFields(state, "terminal"),
        terminalReveal: { threadId, group, nonce: (state.terminalReveal?.nonce ?? 0) + 1 },
      }));
      savePrefs();
    },
    drafts: savedDrafts(),
    palette: null,
    setPalette(palette) {
      set({ palette });
    },
    lastThreadId: null,
    toasts: [],
    pushToast(text, kind, action, options) {
      const busy = options?.busy === true, durationMs = options?.durationMs ?? TOAST_MS, current = get().toasts;
      const schedule = (toastId: number, ms: number) => {
        clearToastTimer(toastId);
        toastTimers.set(toastId, { handle: setTimeout(() => get().dismissToast(toastId), ms), remainingMs: ms, startedAt: Date.now(), paused: false });
      };
      for (const timerId of toastTimers.keys()) if (!current.some((toast) => toast.id === timerId)) clearToastTimer(timerId);
      const existing = current.find((toast) => toast.text === text);
      if (existing) {
        const updated = { id: existing.id, text, kind, ...(action ? { action } : {}), ...(busy ? { busy } : {}) };
        set({ toasts: current.map((toast) => (toast.id === existing.id ? updated : toast)) });
        if (busy) clearToastTimer(existing.id);
        else if (toastTimers.get(existing.id)?.paused) toastTimers.set(existing.id, { handle: null, remainingMs: durationMs, startedAt: null, paused: true });
        else schedule(existing.id, durationMs);
        return existing.id;
      }
      const id = ++toastCounter, next = [...current, { id, text, kind, ...(action ? { action } : {}), ...(busy ? { busy } : {}) }];
      while (next.length > MAX_TOASTS) {
        const evictIdx = next.findIndex((toast, idx) => !toast.busy && idx < next.length - 1);
        if (evictIdx === -1) break;
        clearToastTimer(next.splice(evictIdx, 1)[0]!.id);
      }
      set({ toasts: next });
      if (!busy) schedule(id, durationMs);
      return id;
    },
    dismissToast(id) { clearToastTimer(id); set((state) => ({ toasts: state.toasts.filter((toast) => toast.id !== id) })); },
    pauseToast(id) {
      const entry = toastTimers.get(id);
      if (!entry || entry.paused) return;
      if (entry.handle !== null) clearTimeout(entry.handle);
      const elapsed = entry.startedAt !== null ? Math.max(0, Date.now() - entry.startedAt) : 0;
      toastTimers.set(id, { handle: null, remainingMs: Math.max(0, entry.remainingMs - elapsed), startedAt: null, paused: true });
    },
    resumeToast(id) {
      const entry = toastTimers.get(id);
      if (!entry || !entry.paused) return;
      if (!get().toasts.some((toast) => toast.id === id)) { clearToastTimer(id); return; }
      clearToastTimer(id);
      toastTimers.set(id, { handle: setTimeout(() => get().dismissToast(id), entry.remainingMs), remainingMs: entry.remainingMs, startedAt: Date.now(), paused: false });
    },
    setTheme(theme) {
      set({ theme });
      savePrefs();
    },
    diffReveal: null,
    commitReveal: null,
    revealCommit(sha) {
      set({
        commitReveal: { sha, nonce: Date.now() },
        ...focusTabFields(get(), "diff"),
      });
    },
    revealDiff(path, origin) {
      set({
        diffReveal: { ...origin, path, nonce: ++navigationNonce },
        fileReveal: null,
        ...focusTabFields(get(), "diff"),
      });
    },
    consumeDiffReveal(nonce) {
      set((state) => state.diffReveal?.nonce === nonce ? { diffReveal: null } : state);
    },
    fileReveal: null,
    messageReveal: null,
    revealMessage(threadId, messageId) {
      set({ messageReveal: { threadId, messageId } });
    },
    clearMessageReveal() {
      set({ messageReveal: null });
    },
    revealFile(path, line, origin, repoId) {
      const id = fileTabId(repoId === undefined ? { kind: "thread", path } : { kind: "thread", path, repoId });
      set({
        fileReveal: { ...origin, path, line, ...(repoId === undefined ? {} : { repoId }), nonce: ++navigationNonce },
        diffReveal: null,
        panelOpen: true,
        panelTab: id,
        panelTabOrder: withTab(get().panelTabOrder, id),
      });
      savePrefs();
    },
    openFileTab(target) {
      const id = fileTabId(target);
      set({ panelOpen: true, panelTab: id, panelTabOrder: withTab(get().panelTabOrder, id) });
      savePrefs();
    },
    consumeFileReveal(nonce) {
      set((state) => state.fileReveal?.nonce === nonce ? { fileReveal: null } : state);
    },
    previewRequest: null,
    previewThreadId: null,
    consumePreview(threadId, request) {
      const { previewRequest, previewThreadId } = get();
      if (previewRequest !== request || (previewThreadId !== null && previewThreadId !== threadId)) return false;
      set({ previewRequest: null, previewThreadId: null });
      return true;
    },
    showInBrowser(url) {
      if (url === null) {
        set({ previewRequest: null, previewThreadId: null });
        return;
      }
      const state = get();
      const destination = typeof url === "object" ? url.threadId : undefined;
      set({
        previewRequest: url,
        previewThreadId: destination ?? state.layoutKey,
        ...focusTabFields(state, "browser"),
      });
    },
    togglePanel(tab) {
      const state = get();
      set(
        state.panelOpen === true && state.panelTab === tab
          ? { panelOpen: false, panelMaximized: false }
          : {
              ...focusTabFields(state, tab),
              terminalOpen: false,
            },
      );
      savePrefs();
    },
    openRecoveryTab(tab) {
      get().retireRecoveryTab();
      const { layoutKey } = get();
      closedTabs.set(layoutKey, (closedTabs.get(layoutKey) ?? []).filter((id) => id !== tab));
      set({ ...focusTabFields(get(), tab), recoveryTab: tab, recoveryReturnTab: get().panelTab });
      savePrefs();
    },
    retireRecoveryTab() {
      const { recoveryTab } = get();
      if (!recoveryTab) return;
      // Automatic retirement restores the previous choice. Explicit tab closes
      // still follow the neighbouring tab selected by keyboard focus handling.
      const sibling = recoverySibling();
      if (sibling && get().panelTab === recoveryTab) set({ panelTab: sibling });
      get().closePanelTab(recoveryTab);
      set({ recoveryTab: undefined, recoveryReturnTab: undefined });
    },
    closePanelTab(tab) {
      const { panelTabOrder, panelTabsClosed, panelTab } = get();
      const row = panelTabOrder.filter((id) => isDynamicTab(id) || !panelTabsClosed.includes(id));
      if (!row.includes(tab)) return;
      const at = row.indexOf(tab);
      const shown = panelTab && row.includes(panelTab) ? panelTab : row[0];
      rememberClosed(get().layoutKey, [tab]);
      set({
        // A surface of the panel's own stays in the order, closed; a dynamic tab (file or bot) is simply gone.
        ...(isDynamicTab(tab)
          ? { panelTabOrder: panelTabOrder.filter((id) => id !== tab) }
          : { panelTabsClosed: [...panelTabsClosed, tab] }),
        ...(shown === tab ? { panelTab: row[at + 1] ?? row[at - 1] ?? null } : {}),
      });
      savePrefs();
    },
    closeOtherPanelTabs(tab) {
      const { panelTabOrder, panelTabsClosed } = get();
      if (!isDynamicTab(tab) && panelTabsClosed.includes(tab)) return;
      rememberClosed(get().layoutKey, panelTabOrder.filter((id) => id !== tab && (isDynamicTab(id) || !panelTabsClosed.includes(id))));
      set({
        panelTabsClosed: RIGHT_TAB_IDS.filter((id) => id !== tab),
        panelTabOrder: panelTabOrder.filter((id) => !isDynamicTab(id) || id === tab),
        panelTab: tab,
      });
      savePrefs();
    },
    closeAllPanelTabs() {
      const { panelTabOrder, panelTabsClosed } = get();
      rememberClosed(get().layoutKey, panelTabOrder.filter((id) => isDynamicTab(id) || !panelTabsClosed.includes(id)));
      set({ panelTabsClosed: [...RIGHT_TAB_IDS], panelTabOrder: get().panelTabOrder.filter((id) => !isDynamicTab(id)), panelTab: null });
      savePrefs();
    },
    openPanelTab(tab) {
      set(focusTabFields(get(), tab));
      savePrefs();
    },
    reopenLastClosedPanelTab() {
      const stack = closedTabs.get(get().layoutKey) ?? [];
      // The tab closed last comes back first; one that is back already (opened again by hand) is skipped.
      while (stack.length > 0) {
        const tab = stack.pop()!;
        const { panelTabOrder, panelTabsClosed } = get();
        if (isDynamicTab(tab) ? panelTabOrder.includes(tab) : !panelTabsClosed.includes(tab)) continue;
        get().openPanelTab(tab);
        return true;
      }
      const last = get().panelTabsClosed.at(-1);
      if (last === undefined) return false;
      get().openPanelTab(last);
      return true;
    },
    movePanelTab(tab, index) {
      const order = get().panelTabOrder.filter((id) => id !== tab);
      order.splice(Math.max(0, Math.min(index, order.length)), 0, tab);
      set({ panelTabOrder: order });
      savePrefs();
    },
    resetPanelTabs() {
      set({ panelTabOrder: defaultOrder(get().panelTabOrder) });
      savePrefs();
    },
    closePanel() {
      set({ panelOpen: false, panelMaximized: false });
      savePrefs();
    },
    desktopPanelOpen: null,
    setPanelNarrow(narrow) {
      const { desktopPanelOpen, panelOpen } = get();
      if (narrow && desktopPanelOpen === null) {
        set({ desktopPanelOpen: panelOpen, panelOpen: false, panelMaximized: false });
      } else if (!narrow && desktopPanelOpen !== null) {
        set({ panelOpen: desktopPanelOpen, desktopPanelOpen: null });
      }
    },
    setPanelOpen(open) {
      if (!open) return get().closePanel();
      set({ panelOpen: true });
      savePrefs();
    },
    syncReduceMotion() { syncReduceMotionAttr(get().panelAnimationMs); },
    setPanelAnimationMs(ms) {
      const clamped = Math.min(Math.max(ms, 0), 400);
      set({ panelAnimationMs: clamped });
      syncReduceMotionAttr(clamped);
      savePrefs();
    },
    setPanelMaximized(maximized) {
      set({ panelMaximized: maximized });
      savePrefs();
    },
    setPanelWidth(width) {
      set({ panelWidth: width });
      savePrefs();
    },
    setLayoutKey(key) {
      if (key === get().layoutKey) return;
      get().retireRecoveryTab();
      const state = get();
      const layouts = withLayout(state.layouts, state.layoutKey, currentLayout(state));
      const next = layouts[key] ?? layoutDefaults;
      set({ layouts, layoutKey: key, ...next });
      writeJson(PREFS_KEY, prefsOf({ ...get(), layouts }));
    },
    adoptDraftLayout(threadId) {
      const state = get();
      if (state.layoutKey !== DRAFT_LAYOUT) return;
      const { [DRAFT_LAYOUT]: _draft, ...others } = state.layouts;
      // The draft can hold previews for several checkouts. Never turn one of those or a legacy
      // ownerless path into an editable tab on the newly created thread.
      const hasFiles = state.panelTabOrder.some(isFileTab);
      set({
        layouts: hasFiles ? withLayout(others, DRAFT_LAYOUT, currentLayout(state)) : others,
        layoutKey: threadId,
        ...(state.previewThreadId === DRAFT_LAYOUT ? { previewThreadId: threadId } : {}),
        ...(hasFiles ? {
          panelTabOrder: state.panelTabOrder.filter((id) => !isFileTab(id)),
          panelTab: isFileTab(state.panelTab) ? null : state.panelTab,
        } : {}),
      });
      savePrefs();
    },
    ideIntegrated: false,
    setIdeIntegrated(ideIntegrated) {
      set({ ideIntegrated });
    },
    preferencesRevision: 0,
    bumpPreferencesRevision() {
      set((state) => ({ preferencesRevision: state.preferencesRevision + 1 }));
    },
    toggleSidebar() {
      set((state) => ({ sidebarCollapsed: !state.sidebarCollapsed }));
      savePrefs();
    },
    setSidebarWidth(width) {
      set({ sidebarWidth: width, sidebarWidthCustom: true });
      savePrefs();
    },
    resetSidebarWidth() {
      set({ sidebarWidth: DEFAULT_SIDEBAR_WIDTH, sidebarWidthCustom: false });
      savePrefs();
    },
    toggleGroup(group, fallback) {
      set((state) => ({ groups: { ...state.groups, [group]: !(state.groups[group] ?? fallback) } }));
      savePrefs();
    },
    setPrefs(prefs) {
      set(prefs);
      savePrefs();
    },
    setDraft(threadId, text) {
      set((state) => {
        const drafts = { ...state.drafts };
        if (text) drafts[threadId] = text;
        else delete drafts[threadId];
        return { drafts };
      });
      writeJson(DRAFTS_KEY, get().drafts);
    },
    setLastThread(threadId) {
      set({ lastThreadId: threadId });
    },
  };
});

if (typeof document !== "undefined") syncReduceMotionAttr(useUi.getState().panelAnimationMs);
// Navigation cancellation must outlive a closed/unmounted surface. These intents
// are transient and are never written by savePrefs.
const cancelPathNavigation = () => useUi.setState({ fileReveal: null, diffReveal: null });
if (typeof window !== "undefined") window.addEventListener("hashchange", cancelPathNavigation);
const unsubscribePathNavigation = useWorkspace.subscribe((state) => {
  const { fileReveal, diffReveal, consumeFileReveal, consumeDiffReveal } = useUi.getState();
  if (fileReveal && state.threads[fileReveal.threadId]?.cwd !== fileReveal.cwd) consumeFileReveal(fileReveal.nonce);
  if (diffReveal && state.threads[diffReveal.threadId]?.cwd !== diffReveal.cwd) consumeDiffReveal(diffReveal.nonce);
});
import.meta.hot?.dispose(() => {
  if (typeof window !== "undefined") window.removeEventListener("hashchange", cancelPathNavigation);
  unsubscribePathNavigation();
});
