import { useClearSelectionOnLeave } from "../../lib/clearSelection";
import { bridge } from "../../api/bridge";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { CloneJobs } from "../../features/workspace/app-chrome/CloneJobs";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { FoldersNotice } from "../../features/workspace/app-chrome/FoldersNotice";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { GitHubStarPrompt } from "../../features/workspace/app-chrome/GitHubStarPrompt";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { QuitConfirmation } from "../../features/workspace/app-chrome/QuitConfirmation";
// eslint-disable-next-line architecture/boundaries -- shell subpath avoids pulling full ProjectOverview into initial boot
import { useOverviewProject } from "../../features/workspace/overview/overviewState";
// eslint-disable-next-line architecture/boundaries -- shell subpath avoids pulling full sidebar/crew barrel
import { setSharedCrewProject } from "../../features/workspace/sidebar/contributions/sidebarWorkContributions";
// eslint-disable-next-line architecture/boundaries -- direct subpath avoids pulling AccountSection into initial boot
import { SyncFooter, useSignedInAccount } from "../../features/account/SyncLine";
// eslint-disable-next-line architecture/boundaries -- slim shared context avoids pulling needs-you/autopilot into initial boot
import { SharedNeedsContext, type SharedNeeds } from "../../features/crew/sharedNeeds";
// eslint-disable-next-line architecture/boundaries -- shell subpath avoids pulling full crew barrel
import { getCrewShell, installAccountSync, installCrewShell, registerCrewShellLoader, registerTranscriptHostLoader, useCloseLeadPendingSafe } from "../../features/workspace/crewShell";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { Sidebar } from "../../features/workspace/sidebar/Sidebar";
import { Component, lazy, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState, type ComponentProps, type CSSProperties, type ReactNode } from "react";
import { Loading } from "../../product/ui/states";
import { Toasts } from "../../product/ui/Toasts";
import { usePanelMotionRoot } from "../../product/panels/panelAnimations";
import { useTaskRunNotifications } from "../taskNotifications";
import { useLayoutWidth, useMediaQuery, useSettingsWide } from "../../lib/useLayout";
import { closeSettings, goToHash, routeHref, useRoute } from "../../product/state/route";
import { useRecentThreads } from "../../product/state/navigation/recentThreads";
// eslint-disable-next-line architecture/boundaries -- direct store subpath avoids pulling the lazy ide workspace into initial boot
import { useIdeMode } from "../../features/ide/ideModeStore";
// eslint-disable-next-line architecture/boundaries -- direct subpath avoids pulling the lazy ide workspace into initial boot
import { chatDrop, useChatDropOffer } from "../../features/ide/tools/chatDrop";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy ide workspace into initial boot
import { clampThreadDockWidth, maxThreadDockWidth, readStoredThreadDockWidth, THREAD_DOCK_DEFAULT_WIDTH, THREAD_DOCK_MIN_WIDTH, viewportCssWidth, writeStoredThreadDockWidth, type CodeNarrowTab } from "../../features/ide/chrome/chromeTypes";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy ide workspace into initial boot
import { NarrowIdeTabs } from "../../features/ide/chrome/NarrowIdeTabs";
import { isAltGraphInput, isMacClient } from "../../lib/platform";
import { PaneSplitter } from "../../ui/native";
import {
  FloatingVoicePill,
  LivePillCoordinator,
  VoiceRuntime,
  useLiveVoiceUiStore,
} from "../../features/voice";
import { DRAFT_LAYOUT, useUi } from "../../product/state/ui";
import { useConnection } from "../../product/state/connection";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { TitleBar } from "../TitleBar";
import { chatAddress } from "./navigation/surface";
import { useSidebarDrawer } from "../../product/shell/sidebarDrawer";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy panels barrel into initial boot
import { useTerminalAttention } from "../../features/panels/terminal/attention/useAttention";
import { AWAKE, registerRefresh } from "../../lib/dataRefresh";
import { startAppDataRefresh } from "./dataRefresh";
import { lastFull, loadAll, loadEngines } from "./loading";
import { startShellPolling } from "./polling";
import { quickFocus } from "../pollSchedule";
import { useGlobalKeys } from "./keys";
import { BackgroundAnnouncer, useThreadNotifications } from "./notifications";
import { useRailFocus } from "./navigation/railFocus";
import { RecentThreadSwitcher } from "./navigation/RecentThreadSwitcher";
import { DockedThreadHeaderContext } from "../../product/shell/dockedThreadHeader";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy ide workspace into initial boot
import { useDockedThreadHeaderValue } from "../../features/ide/chrome/useDockedThreadHeaderValue";
import { useFocusView } from "../../product/shell/focusView";
import { useCommand } from "../../product/shell/shortcuts";
import { useRouteFocus, useToastClearance } from "./focus";
import { RouteView, ScreenPainted, type PageRoute } from "./routes";
import { ScreenBoundary } from "./ScreenBoundary";
import { FileDrop } from "./fileDrop/FileDrop";
import { useCloseOnEscape, useDrawerFocusTrap } from "./closeOnEscape";
import { useScreenSharePrivacy } from "../../lib/privacy/screenSharePrivacy";

installAccountSync({ SyncFooter, useSignedInAccount });
// eslint-disable-next-line architecture/boundaries -- slim shell subpath avoids pulling the full crew barrel
registerCrewShellLoader(() => import("../../features/crew/shell"));
// eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling thread transcript import into initial boot
registerTranscriptHostLoader(() => import("../../features/thread/transcriptFile/TranscriptImportHost"));

/** Settings is a route screen too, drawn by the shell over the page it covers. */
const SettingsPage = lazy(() => import("../../features/settings").then((module) => ({ default: module.SettingsPage })));
const IdeWorkspace = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling the full ide barrel
  import("../../features/ide/IdeWorkspace").then((module) => ({ default: module.IdeWorkspace })),
);
const LazyDockedThreadBar = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling ide handoff/repos/workspace into initial boot
  import("../../features/ide/chrome/DockedThreadBar").then((module) => ({ default: module.DockedThreadBar })),
);
const LazyNativeIdeFallback = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling ide chrome into initial boot
  import("../../features/ide/chrome/NativeIdeFallback").then((module) => ({ default: module.NativeIdeFallback })),
);
const CommandPalette = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- direct lazy subpath prevents static workspace barrel from pulling CommandPalette into initial boot
  import("../../features/workspace/palette/CommandPalette").then((module) => ({ default: module.CommandPalette })),
);
const LazySessionPlanDialog = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling the full thread barrel
  import("../../features/thread/session-plan/SessionPlanDialog").then((module) => ({ default: module.SessionPlanDialog })),
);
const LazyProjectOverviewHost = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling overview/issues/crew into initial boot
  import("../../features/workspace/overview/ProjectOverview").then((module) => ({ default: module.ProjectOverviewHost })),
);
const LazyCloseLeadDialog = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling close-lead dialog into initial boot
  import("../../features/crew/lead/CloseLeadDialog").then((module) => ({ default: module.CloseLeadDialog })),
);
const LazyTranscriptImportHost = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling thread transcript import into initial boot
  import("../../features/thread/transcriptFile/TranscriptImportHost").then((module) => ({ default: module.TranscriptImportHost })),
);
const LazyDevicesFloat = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling devices float into initial boot
  import("../../features/devices/FloatingDevice").then((module) => ({ default: module.DevicesFloat })),
);
const LazyComputerControlBar = lazy(() =>
  import("../../features/computer").then((module) => ({ default: module.ComputerControlBar })),
);
const LazyNeedsYouRuntime = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling needs-you/autopilot into initial boot
  import("../../features/crew/needsyou/NeedsYouShared").then((module) => ({ default: module.NeedsYouRuntime })),
);
class NeedsRuntimeBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError(): { failed: boolean } {
    return { failed: true };
  }
  override render() {
    return this.state.failed ? null : this.props.children;
  }
}
const LazyCrewNotifyHost = lazy(async () => {
  const [notify, digest] = await Promise.all([
    // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling crew notify into initial boot
    import("../../features/crew/notify/useCrewNotifications"),
    // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling crew digest into initial boot
    import("../../features/crew/notify/useCrewDigestNotification"),
  ]);
  return {
    default: function CrewNotifyHost() {
      notify.useCrewNotifications();
      digest.useCrewDigestNotification();
      return null;
    },
  };
});

function SessionPlanDialog(props: ComponentProps<typeof LazySessionPlanDialog>) {
  return (
    <Suspense fallback={null}>
      <LazySessionPlanDialog {...props} />
    </Suspense>
  );
}

/**
 * What the Settings chunk draws while it arrives. Nothing of Settings is mounted yet, so the page's own
 * Escape-to-close listener is not there either, and a chunk slow to arrive would hold a person on Settings
 * with no way back: this answers Escape itself, with the page's own guard for a dialog, which owns the key
 * even when its focused button has just been disabled. The page takes over the moment it is on the page.
 * Exported for its test, which presses the key.
 */
export function SettingsLoading({ onClose }: { onClose(): void }) {
  useCloseOnEscape(onClose);
  return <Loading label="Opening Settings" />;
}

export function Shell() {
  const route = useRoute();
  const layout = useLayoutWidth();
  const projects = useVisibleProjects();
  const ideStatus = useIdeMode((state) => state.status);
  const localMode = useIdeMode((state) => state.localMode);
  const localDock = useIdeMode((state) => state.localDock);
  // Select only narrow primitive flags so typing or cursor moves in CodeMirror never re-render Shell.
  const narrowTerminalOpen = useIdeMode((state) => Boolean(state.chrome?.terminalOpen));
  const narrowExplorerOpen = useIdeMode((state) => Boolean(state.chrome?.explorerOpen));
  const codeBrowserReadOnly = useIdeMode((state) => Boolean(state.chrome?.browserReadOnly));
  const narrowThreadActive = useIdeMode((state) => state.narrowThreadActive);
  const dropHint = useChatDropOffer();
  const nativeCode = Boolean(ideStatus?.available && ideStatus.mode === "ide");
  const focusThread = useFocusView((state) => state.threadId);
  const focused = focusThread !== null && route.name === "thread" && route.id === focusThread
    && layout !== "small" && layout !== "phone" && !nativeCode && localMode !== "ide";
  useLayoutEffect(() => {
    if (focusThread !== null && !focused) useFocusView.getState().leave();
  }, [focused, focusThread]);
  const integratedIde = Boolean(!ideStatus?.available && localMode === "ide");
  const narrowViewport = useMediaQuery("(max-width: 720px)");
  const narrowIde = layout === "phone" || layout === "small" || narrowViewport;
  const threadDockOpen = localDock === "docked";
  const uiSize = useUi((state) => state.typography?.uiSize ?? 16);
  const [viewportWidth, setViewportWidth] = useState(viewportCssWidth);
  useEffect(() => { const sync = () => setViewportWidth(viewportCssWidth()); sync(); window.addEventListener("resize", sync); return () => window.removeEventListener("resize", sync); }, [uiSize]);
  const threadDockMax = maxThreadDockWidth(viewportWidth);
  const [threadDockWidth, setThreadDockWidth] = useState(() => readStoredThreadDockWidth());
  const clampedDockWidth = clampThreadDockWidth(threadDockWidth, viewportWidth);
  const threadDockWidthRef = useRef(clampedDockWidth);
  threadDockWidthRef.current = clampedDockWidth;
  const resizeThreadDock = (width: number) => {
    // Keyboard resizing commits in the same event, before the next render.
    threadDockWidthRef.current = clampThreadDockWidth(width, viewportWidth);
    setThreadDockWidth(threadDockWidthRef.current);
  };
  const ignoreRouteScreen = useCallback(() => undefined, []);
  useLayoutEffect(() => {
    // Keep ideIntegrated true while Settings overlays Code (TitleBar resets code={false} separately)
    // so hidden ThreadView stays suppressed and its PanelHost/useEscapeClose cannot steal Escape from Settings.
    useUi.getState().setIdeIntegrated(integratedIde);
    if (integratedIde) useUi.getState().setPalette(null);
    return () => {
      useUi.getState().setIdeIntegrated(false);
    };
  }, [integratedIde]);
  const collapsed = useUi((state) => state.sidebarCollapsed);
  const sidebarWidth = useUi((state) => state.sidebarWidth);
  const settingsWide = useSettingsWide();
  const behindSettings = useRef<PageRoute>({ name: "home" });
  const main = useRef<HTMLElement>(null);
  const routeKey = routeHref(route);
  // The address whose screen is on the page: the routed page's, and Settings' own. Focus waits for the
  // screen itself, never for the chunk it loads from; two slots, so Settings never stands in for the
  // page it covers and closing it needs no second report from a page that never left.
  const [screenOnPage, setScreenOnPage] = useState<string | null>(null);
  const [settingsOnPage, setSettingsOnPage] = useState<string | null>(null);
  const threadReady = useWorkspace((state) => route.name !== "thread" || state.threads[route.id] !== undefined);
  const phone = layout === "phone";
  const drawerOpen = useSidebarDrawer((state) => state.open);
  const handedOffToPill = useLiveVoiceUiStore((state) => state.handedOffToPill);
  const isDesktopTauri = typeof bridge()?.invoke === "function";

  const layoutKey =
    route.name === "thread" ? route.id : route.name === "new" || route.name === "home" ? DRAFT_LAYOUT : null;
  useLayoutEffect(() => {
    if (layoutKey) useUi.getState().setLayoutKey(layoutKey);
  }, [layoutKey]);
  useEffect(() => {
    if (route.name === "thread") useRecentThreads.getState().recordVisit(route.id);
  }, [route]);
  const palette = useUi((state) => state.palette);
  const setPalette = useUi((state) => state.setPalette);
  const activeThreadId = !nativeCode && route.name === "thread" ? route.id : null;
  const threadId = !integratedIde ? activeThreadId : null;
  const showDevicesFloat = useUi((state) => Boolean(threadId && state.devices.float));
  const crewPreview = useConnection((state) => state.crewPreview);
  const crewNotifications = useUi((state) => state.crewNotifications);
  const [sharedNeeds, setSharedNeeds] = useState<SharedNeeds | null>(null);
  const sharedProject = crewPreview ? (sharedNeeds?.project ?? null) : null;
  useEffect(() => {
    setSharedCrewProject(sharedProject);
    return () => setSharedCrewProject(null);
  }, [sharedProject]);
  const overviewProject = useOverviewProject();
  const hasCloseLeadPending = useCloseLeadPendingSafe();
  useEffect(() => {
    if (getCrewShell()) return;
    let live = true;
    // eslint-disable-next-line architecture/boundaries -- slim shell subpath avoids pulling crew/bot-faces into initial boot
    void import("../../features/crew/shell")
      .then((mod) => { if (live) installCrewShell(mod); })
      .catch(() => undefined);
    return () => { live = false; };
  }, []);
  useGlobalKeys(route);
  useScreenSharePrivacy();
  useThreadNotifications(threadId);
  useTaskRunNotifications();
  useTerminalAttention(threadId);
  // Thread-to-thread switches keep `.sidebar` mounted while `.drawer` and `.context` gate their own
  // entrance via `data-moves`, so flipping `data-panel-motion` on <html> across thread switches is unnecessary.
  usePanelMotionRoot(integratedIde ? "code" : route.name === "thread" ? "thread" : routeKey);
  useClearSelectionOnLeave(routeKey);
  useToastClearance("shell");

  useEffect(() => {
    void loadAll();
    void loadEngines();
    const stopRefresh = startAppDataRefresh();
    const stopPolling = startShellPolling({ handleVisibility: false });
    // Coming back to the window: what changed while it was away, Git state included.
    const stopAwake = registerRefresh(
      (what) => what === AWAKE,
      (heard) => {
        if (!heard.includes(AWAKE)) return;
        void loadAll(quickFocus(Date.now(), lastFull));
      },
    );
    return () => {
      stopRefresh();
      stopPolling();
      stopAwake();
    };
  }, []);

  const needsProject = projects !== null && projects.length === 0;
  const overlay = route.name === "settings";
  const underneath = overlay ? behindSettings.current : route;
  if (!overlay) behindSettings.current = route;
  useLayoutEffect(() => {
    if (nativeCode) setScreenOnPage(null);
  }, [nativeCode]);
  const navDrawer = layout === "small" || phone;
  const closeDrawer = useSidebarDrawer((state) => state.close);
  const settingsVisible = overlay;
  const settingsSidebarShown = settingsVisible && settingsWide && !collapsed;
  const ownsNavigation = !(settingsVisible || integratedIde || nativeCode || focused);
  const docked = !navDrawer;
  const showNav = ownsNavigation && (docked ? !collapsed : drawerOpen);
  const navMounted = ownsNavigation && (showNav || docked);
  const overlaid = showNav && !docked;
  const coveredKey = integratedIde ? "code" : routeHref(underneath);
  const screenKey = overlay ? routeKey : coveredKey;
  const ready = overlay ? settingsOnPage === screenKey : (integratedIde || threadReady) && screenOnPage === screenKey;
  useRouteFocus(screenKey, integratedIde && !overlay ? "code" : route.name, ready && !overlaid, main, coveredKey);
  useRailFocus(screenKey, ready && !overlaid, overlay);
  useEffect(() => {
    closeDrawer();
  }, [routeKey, navDrawer, phone, integratedIde, closeDrawer]);
  // Send Settings links through the router so Close can skip the Crew detail return step
  // and go back to the workspace without leaving Settings entries behind.
  useEffect(() => {
    const intercept = (event: MouseEvent) => {
      if (event.defaultPrevented || event.button !== 0) return;
      if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
      const anchor = (event.target as Element | null)?.closest<HTMLAnchorElement>('a[href^="#/settings"]');
      const href = anchor?.getAttribute("href");
      if (!href) return;
      event.preventDefault();
      goToHash(href.slice(1));
    };
    document.addEventListener("click", intercept);
    return () => document.removeEventListener("click", intercept);
  }, []);
  const dismissDrawer = useCallback(() => {
    closeDrawer();
    document.querySelector<HTMLElement>("[data-sidebar-toggle]")?.focus();
  }, [closeDrawer]);
  // The narrow/phone drawer sits over the page, so keyboard focus moves into it and stays trapped
  // with the sidebar toggle; Escape and the scrim give it back to the toggle button.
  const sheetNav = useRef<HTMLDivElement>(null);
  useDrawerFocusTrap(overlaid, sheetNav, dismissDrawer);

  const toggleCodeChat = useCallback(() => {
    if (settingsVisible) return true;
    if (narrowIde) {
      const state = useIdeMode.getState();
      state.setNarrowThreadActive(!state.narrowThreadActive);
    } else {
      useIdeMode.getState().toggleThreadDock();
    }
    return true;
  }, [narrowIde, settingsVisible]);

  useCommand("ide.toggleChat", toggleCodeChat, () => integratedIde);

  // Mod+Alt+B toggles the docked Thread pane while integrated Code mode is active (matching rightPanel.toggle in Chat).
  useEffect(() => {
    if (!integratedIde || settingsVisible) return undefined;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.shiftKey || isAltGraphInput(event)) return;
      const mac = isMacClient();
      const mod = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
      // macOS Option+B produces "∫" in event.key, so match event.code === "KeyB" too.
      if (!mod || !event.altKey || (event.key.toLowerCase() !== "b" && event.code !== "KeyB")) return;
      if (document.querySelector('dialog[open], [aria-modal="true"]')) return;
      event.preventDefault();
      toggleCodeChat();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [integratedIde, settingsVisible, toggleCodeChat]);

  const activeNarrowTab: CodeNarrowTab = narrowThreadActive
    ? "thread"
    : narrowTerminalOpen
      ? "terminal"
      : narrowExplorerOpen
        ? "explorer"
        : "editor";

  const selectNarrowTab = (tab: CodeNarrowTab) => {
    if (tab === "thread") {
      useIdeMode.getState().setNarrowThreadActive(true);
      return;
    }
    useIdeMode.getState().setNarrowThreadActive(false);
    const chrome = useIdeMode.getState().chrome;
    if (tab === "explorer") chrome?.openExplorer();
    else if (tab === "terminal") chrome?.openTerminal();
    else chrome?.openEditor();
  };

  const dockedThreadId = underneath.name === "thread" ? underneath.id : null;
  const dockedHeaderValue = useDockedThreadHeaderValue({ integratedIde, dockedThreadId, narrowIde });

  if (nativeCode) {
    return (
      <Suspense fallback={null}>
        <LazyNativeIdeFallback status={ideStatus} narrow={layout === "phone" || layout === "small"} />
      </Suspense>
    );
  }
  const threadPaneHidden = integratedIde && (narrowIde ? activeNarrowTab !== "thread" : !threadDockOpen);
  const workspacePaneHidden = integratedIde && narrowIde && activeNarrowTab === "thread";
  const shellContent = (
    <div
      className="shell"
      data-nav={(settingsVisible ? settingsSidebarShown : showNav && docked) ? "shown" : "hidden"}
      data-settings={settingsVisible ? "true" : undefined}
      data-nav-mode={navDrawer ? "drawer" : undefined}
      data-drawer={overlaid ? "open" : undefined}
      data-layout={layout}
      data-ide-integrated={integratedIde ? "true" : undefined}
      data-work-rail={showNav && !chatAddress(underneath) ? "true" : undefined}
      data-page={integratedIde && !settingsVisible ? "code" : underneath.name}
      style={{ "--sidebar-w": `${sidebarWidth}px` } as CSSProperties}
    >
      <a className="skip-link" href="#main" onClick={(event) => {
        event.preventDefault();
        main.current?.focus();
      }}>
        Skip to content
      </a>
      <TitleBar layout={layout} navShown={settingsVisible ? settingsSidebarShown : showNav} drawerNav={navDrawer} drawerOpen={navDrawer && overlaid} code={integratedIde && !settingsVisible} settings={settingsVisible} />
      {navDrawer && overlaid ? <button type="button" className="drawer-scrim" aria-label="Close navigation" tabIndex={-1} onClick={dismissDrawer} /> : null}
      {navMounted ? (
        navDrawer ? (
          // Choosing a thread or page closes the drawer, even one already open.
          <div ref={sheetNav} className="sidebar-drawer" role="dialog" aria-modal={overlaid ? "true" : undefined} aria-label="Navigation">
            <Sidebar route={underneath} inert={docked && !showNav} />
          </div>
        ) : (
          <Sidebar route={underneath} inert={docked && !showNav} />
        )
      ) : null}
      {/* Code owns its own workspace and dock targets. */}
      {!integratedIde && (!isDesktopTauri || ["thread", "new", "home"].includes(route.name)) ? (
        <FileDrop key={isDesktopTauri ? routeKey : "browser"} desktop={isDesktopTauri} route={route} draftShown={route.name === "new" || (route.name === "home" && !phone)} />
      ) : null}
      <BackgroundAnnouncer />
      {crewPreview && crewNotifications ? (
        <Suspense fallback={null}><LazyCrewNotifyHost /></Suspense>
      ) : null}
      <QuitConfirmation />
      {!integratedIde ? (
        <>
          {hasCloseLeadPending ? (
            <Suspense fallback={null}><LazyCloseLeadDialog /></Suspense>
          ) : null}
          <Suspense fallback={null}><LazyTranscriptImportHost /></Suspense>
          {overviewProject !== null ? (
            <Suspense fallback={null}><LazyProjectOverviewHost PlanDialog={SessionPlanDialog} /></Suspense>
          ) : null}
          {showDevicesFloat ? (
            <Suspense fallback={null}><LazyDevicesFloat threadId={threadId} /></Suspense>
          ) : null}
        </>
      ) : null}
      <Suspense fallback={null}>
        <VoiceRuntime threadId={activeThreadId ?? undefined} />
        <LivePillCoordinator threadId={activeThreadId ?? undefined} />
        {!integratedIde &&
        !isDesktopTauri &&
        !handedOffToPill &&
        !["new", "home", "thread", "project", "welcome"].includes(route.name) ? (
          <FloatingVoicePill />
        ) : null}
      </Suspense>
      <Suspense fallback={null}><LazyComputerControlBar /></Suspense>
      <Toasts
        lead={
          <>
            <CloneJobs />
            {!integratedIde && !overlay && ["new", "home", "thread", "project"].includes(route.name) ? <FoldersNotice /> : null}
            {!integratedIde ? <GitHubStarPrompt /> : null}
          </>
        }
      />
      {palette && !integratedIde ? (
        <Suspense fallback={null}>
          <CommandPalette start={palette} onClose={() => setPalette(null)} />
        </Suspense>
      ) : null}
      {!integratedIde ? <RecentThreadSwitcher route={route} /> : null}
      <main id="main" ref={main} aria-label="Workspace content" tabIndex={-1} className="main" inert={overlaid}>
        {route.name === "settings" ? (
          // Both boundaries hand the answer back to this page: the failure reports Settings' own address,
          // so focus follows the error state as it follows the page, and both the loading state and the
          // failure answer Escape, because the page that owns the key is not up in either.
          <ScreenBoundary screenKey={routeKey} onScreen={setSettingsOnPage} onClose={() => closeSettings(underneath)}>
            <Suspense fallback={<SettingsLoading onClose={() => closeSettings(underneath)} />}>
              <SettingsPage section={route.section} unknown={route.unknown} row={route.row} onClose={() => closeSettings(underneath)} />
              <ScreenPainted screenKey={routeKey} onScreen={setSettingsOnPage} />
            </Suspense>
          </ScreenBoundary>
        ) : null}
        {/* The page behind settings stays mounted, so a terminal, preview or scroll position survives. `hidden` takes it out of the
            accessibility tree and the tab order while Settings is open, so the open page owns the only h1. */}
        <div className="main-view" hidden={route.name === "settings"}>
          <div
            className="ide-stage"
            data-ide-active={integratedIde ? "true" : undefined}
            data-dock={integratedIde ? (threadDockOpen ? "docked" : "hidden") : undefined}
            data-narrow={integratedIde && narrowIde ? "true" : undefined}
          >
            <div className="ide-stage-panes">
              {integratedIde ? (
                <div
                  className="ide-workspace-pane"
                  hidden={workspacePaneHidden}
                  inert={workspacePaneHidden || undefined}
                >
                  <ScreenBoundary screenKey="code" onScreen={setScreenOnPage}>
                    <Suspense fallback={<Loading label="Opening Code" />}>
                      <IdeWorkspace hosted />
                      <ScreenPainted screenKey="code" onScreen={setScreenOnPage} />
                    </Suspense>
                  </ScreenBoundary>
                </div>
              ) : null}
              {integratedIde && threadDockOpen && !narrowIde ? (
                <div
                  className="ide-dock-splitter"
                  onDoubleClick={() => { setThreadDockWidth(THREAD_DOCK_DEFAULT_WIDTH); threadDockWidthRef.current = clampThreadDockWidth(THREAD_DOCK_DEFAULT_WIDTH, viewportWidth); writeStoredThreadDockWidth(THREAD_DOCK_DEFAULT_WIDTH); }}
                >
                  <PaneSplitter
                    orientation="vertical" label="Resize docked chat"
                    value={clampedDockWidth} min={THREAD_DOCK_MIN_WIDTH} max={threadDockMax} valueText={`${Math.round(clampedDockWidth)} px`}
                    onDelta={(delta) => resizeThreadDock(threadDockWidthRef.current - delta)}
                    onResizeEnd={() => writeStoredThreadDockWidth(threadDockWidthRef.current)}
                  />
                </div>
              ) : null}
              <div
                className="ide-thread-pane"
                style={integratedIde && threadDockOpen && !narrowIde ? { width: `${clampedDockWidth}px` } : undefined}
                hidden={threadPaneHidden}
                inert={threadPaneHidden || undefined}
                data-drop-active={integratedIde && dropHint.active ? "true" : undefined}
                onDragOver={integratedIde ? chatDrop : undefined}
                onDrop={integratedIde ? chatDrop : undefined}
              >
                {integratedIde && dockedThreadId === null ? (
                  <Suspense fallback={null}>
                    <LazyDockedThreadBar
                      threadId={dockedThreadId}
                      narrow={narrowIde}
                      onClose={() => useIdeMode.getState().setThreadDock("hidden")}
                    />
                  </Suspense>
                ) : null}
                {integratedIde && dockedThreadId !== null && dropHint.active ? (
                  <div className="ide-dock-drop-hint" role="status">
                    {dropHint.label}
                  </div>
                ) : null}
                <div className="ide-thread-body">
                  <DockedThreadHeaderContext.Provider value={dockedHeaderValue}>
                    <RouteView
                      route={underneath}
                      needsProject={needsProject}
                      onScreen={integratedIde ? ignoreRouteScreen : setScreenOnPage}
                    />
                  </DockedThreadHeaderContext.Provider>
                </div>
              </div>
            </div>
            {integratedIde && narrowIde ? (
              <NarrowIdeTabs
                activeTab={activeNarrowTab}
                terminalDisabled={codeBrowserReadOnly}
                onSelect={selectNarrowTab}
              />
            ) : null}
          </div>
        </div>
      </main>
    </div>
  );
  return (
    <SharedNeedsContext.Provider value={crewPreview ? sharedNeeds : null}>
      {shellContent}
      {crewPreview ? (
        <NeedsRuntimeBoundary>
          <Suspense fallback={null}>
            <LazyNeedsYouRuntime onChange={setSharedNeeds} />
          </Suspense>
        </NeedsRuntimeBoundary>
      ) : null}
    </SharedNeedsContext.Provider>
  );
}
