import { useClearSelectionOnLeave } from "../../lib/clearSelection";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy crew barrel into initial boot
import { CloseLeadDialog } from "../../features/crew/lead/CloseLeadDialog";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy crew barrel into initial boot
import { NeedsYouShared } from "../../features/crew/needsyou/NeedsYouShared";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy crew barrel into initial boot
import { useCrewDigestNotification } from "../../features/crew/notify/useCrewDigestNotification";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy crew barrel into initial boot
import { useCrewNotifications } from "../../features/crew/notify/useCrewNotifications";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { CloneJobs } from "../../features/workspace/app-chrome/CloneJobs";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { FoldersNotice } from "../../features/workspace/app-chrome/FoldersNotice";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { GitHubStarPrompt } from "../../features/workspace/app-chrome/GitHubStarPrompt";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { QuitConfirmation } from "../../features/workspace/app-chrome/QuitConfirmation";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { ProjectOverviewHost } from "../../features/workspace/overview/ProjectOverview";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy workspace barrel into initial boot
import { Sidebar } from "../../features/workspace/sidebar/Sidebar";
import { ChevronLeft } from "lucide-react";
import { lazy, Suspense, useEffect, useLayoutEffect, useRef, useState, type ComponentProps, type CSSProperties } from "react";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy thread barrel into initial boot
import { TranscriptImportHost } from "../../features/thread/transcriptFile/TranscriptImportHost";
import { Loading } from "../../product/ui/states";
import { Toasts } from "../../product/ui/Toasts";
import { usePanelMotionRoot } from "../../product/panels/panelAnimations";
import { useTaskRunNotifications } from "../taskNotifications";
import { useLayoutWidth } from "../../lib/useLayout";
import { closeSettings, goToHash, routeHref, useRoute } from "../../product/state/route";
import { IdeWorkspace, useIdeMode } from "../../features/ide";
import { DRAFT_LAYOUT, useUi } from "../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { TitleBar } from "../TitleBar";
import { useReadingNav } from "../readingNav";
import { useSidebarDrawer } from "../../product/shell/sidebarDrawer";
import { useSidebarWidth } from "../../product/shell/sidebarWidth";
import { tabbables } from "../../ui/focusReturn";
import { Button } from "../../ui/controls";
import { useEscapeClose } from "../../ui/useEscapeClose";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy panels barrel into initial boot
import { useTerminalAttention } from "../../features/panels/terminal/attention/useAttention";
// eslint-disable-next-line architecture/boundaries -- shell chrome subpath avoids pulling the lazy devices barrel into initial boot
import { DevicesFloat } from "../../features/devices/FloatingDevice";
import { startAppDataRefresh } from "./dataRefresh";
import { lastFull, loadAll, loadEngines } from "./loading";
import { startShellPolling } from "./polling";
import { quickFocus } from "../pollSchedule";
import { useGlobalKeys } from "./keys";
import { BackgroundAnnouncer, useThreadNotifications } from "./notifications";
import { useRouteFocus, useToastClearance } from "./focus";
import { RouteView, ScreenPainted, type PageRoute } from "./routes";
import { ScreenBoundary } from "./ScreenBoundary";
import { useCloseOnEscape } from "./closeOnEscape";

/** Settings is a route screen too, drawn by the shell over the page it covers. */
const SettingsPage = lazy(() => import("../../features/settings").then((module) => ({ default: module.SettingsPage })));
const CommandPalette = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- direct lazy subpath prevents static workspace barrel from pulling CommandPalette into initial boot
  import("../../features/workspace/palette/CommandPalette").then((module) => ({ default: module.CommandPalette })),
);
const LazyPreviewFloat = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling the full panels barrel
  import("../../features/panels/preview/PreviewFloat").then((module) => ({ default: module.PreviewFloat })),
);
const LazySessionPlanDialog = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling the full thread barrel
  import("../../features/thread/session-plan/SessionPlanDialog").then((module) => ({ default: module.SessionPlanDialog })),
);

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
  const toggleIdeDock = useIdeMode((state) => state.toggleDock);
  const nativeIdeDocked = Boolean(ideStatus?.available && ideStatus.mode === "ide" && ideStatus.dock === "docked");
  const integratedIde = Boolean(!ideStatus?.available && localMode === "ide");
  useEffect(() => {
    useUi.getState().setIdeIntegrated(integratedIde);
    return () => {
      useUi.getState().setIdeIntegrated(false);
    };
  }, [integratedIde]);
  const collapsed = useUi((state) => state.sidebarCollapsed);
  const sidebarWidth = useSidebarWidth();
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

  const layoutKey =
    route.name === "thread" ? route.id : route.name === "new" || route.name === "home" ? DRAFT_LAYOUT : null;
  useLayoutEffect(() => {
    if (layoutKey) useUi.getState().setLayoutKey(layoutKey);
  }, [layoutKey]);
  const palette = useUi((state) => state.palette);
  const setPalette = useUi((state) => state.setPalette);
  const threadId = route.name === "thread" ? route.id : null;
  const showPreviewFloat = useUi((state) =>
    Boolean(threadId && (state.autoFloatPreview || state.previewFloat?.threadId === threadId)),
  );
  useGlobalKeys(route);
  useThreadNotifications(threadId);
  useTaskRunNotifications();
  useCrewNotifications();
  useCrewDigestNotification();
  useTerminalAttention(threadId);
  // Thread-to-thread switches keep `.sidebar` mounted while `.drawer` and `.context` gate their own
  // entrance via `data-moves`, so flipping `data-panel-motion` on <html> across thread switches is unnecessary.
  usePanelMotionRoot(route.name === "thread" ? "thread" : routeKey);
  useClearSelectionOnLeave(routeKey);
  useToastClearance("shell");

  useEffect(() => {
    void loadAll();
    void loadEngines();
    const stopRefresh = startAppDataRefresh();
    const stopPolling = startShellPolling();
    // Coming back to the window: what changed while it was away, Git state included.
    const onFocus = () => void loadAll(quickFocus(Date.now(), lastFull));
    window.addEventListener("focus", onFocus);
    return () => {
      stopRefresh();
      stopPolling();
      window.removeEventListener("focus", onFocus);
    };
  }, []);

  const needsProject = projects !== null && projects.length === 0;
  const overlay = route.name === "settings";
  const underneath = overlay ? behindSettings.current : route;
  if (!overlay) behindSettings.current = route;
  const reading = useUi((state) => state.workspaceLayout === "reading");
  const readingNav = useReadingNav((state) => state.open);
  const closeReadingNav = useReadingNav((state) => state.close);
  // The sidebar is never docked under 900 px. A small window folds it into a drawer over the thread;
  // the phone (under 600 px, see `phone` above) draws it as its home page, and as a full-screen sheet
  // over any page that is not home (Engineer Designs, "Phone layout (under 600 px)": the sidebar is a
  // full-screen sheet, never docked or overlaid beside the page).
  const small = layout === "small";
  const navDrawer = small || (overlay && layout === "medium");
  const closeDrawer = useSidebarDrawer((state) => state.close);
  const home = underneath.name === "home" && !needsProject && !overlay;
  // The phone's sheet takes the page's place (it is `hidden` under it), so the new screen only takes
  // focus once the sheet is out of the way: a chosen destination's title, never a node the sheet took
  // with it, and never the page while it is still hidden. A screen whose chunk is still arriving is
  // not the page yet either — only its chrome is drawn — so focus waits for the screen itself. The
  // phone's home page (the sidebar is the page there) draws no routed screen, so it waits for nothing.
  const screenKey = overlay ? routeKey : routeHref(underneath);
  const painted = overlay ? settingsOnPage : screenOnPage;
  const waitsForScreen = overlay || !(phone && home);
  // The address of the page actually on the page, which Settings covers rather than stands in for: what
  // opened Settings belongs to that page, whether or not focus has caught up with it yet.
  const coveredKey = routeHref(underneath);
  useRouteFocus(routeKey, route.name, threadReady && !(phone && drawerOpen) && (!waitsForScreen || painted === screenKey), main, coveredKey);
  const showNav = nativeIdeDocked || integratedIde ? false : phone ? home || drawerOpen : navDrawer ? drawerOpen : reading ? readingNav : !collapsed;
  // A docked sidebar stays mounted while collapsed: showing it again must not rebuild every row.
  const docked = !navDrawer && !phone;
  const navMounted = showNav || docked;
  // The overlay form of the sidebar: the drawer on a small window (or medium Settings), the sheet on a page that is not
  // the phone's home. Choosing something closes it, the Esc key closes it, and a window that changes
  // layout leaves nothing open behind.
  const overlaid = drawerOpen && (navDrawer || phone);
  useEffect(() => {
    closeDrawer();
  }, [routeKey, navDrawer, phone, closeDrawer]);
  // Settings links are plain addresses, and a browser navigation would push an entry for each one. Sending
  // them through the router keeps Settings on the single entry it holds, so Close goes back to the page
  // instead of leaving entries behind to back out of.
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
  useEscapeClose(overlaid, closeDrawer, () => document.querySelector<HTMLElement>("[data-sidebar-toggle]"));
  useEscapeClose(reading && readingNav && !overlaid && !navDrawer && !phone, closeReadingNav, () => document.querySelector<HTMLElement>("[data-sidebar-toggle]"));
  const dismissDrawer = () => {
    closeDrawer();
    document.querySelector<HTMLElement>("[data-sidebar-toggle]")?.focus();
  };
  // The phone's sheet takes the page's place, so keyboard focus moves into it; Escape and the Close
  // link give it back to the title bar button, which never leaves the screen.
  const sheetNav = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (phone && drawerOpen && sheetNav.current) tabbables(sheetNav.current)[0]?.focus();
  }, [phone, drawerOpen]);
  // A link in the sidebar is a choice: it closes the drawer or the sheet as well as changing the page.
  const chooseInNav = (event: React.MouseEvent) => {
    if ((event.target as Element).closest("a[href]")) dismissDrawer();
  };

  return (
    <NeedsYouShared>
    <div
      className="shell"
      data-nav={showNav && !navDrawer && !phone && !reading ? "shown" : "hidden"}
      data-nav-mode={navDrawer ? "drawer" : undefined}
      data-drawer={overlaid ? "open" : undefined}
      data-layout={layout}
      data-ide-dock={nativeIdeDocked ? "true" : undefined}
      data-ide-integrated={integratedIde ? "true" : undefined}
      data-reading-nav={!integratedIde && !nativeIdeDocked && reading && docked && readingNav ? "open" : undefined}
      data-page={underneath.name}
      style={{ "--sidebar-w": `${sidebarWidth}px` } as CSSProperties}
    >
      <a className="skip-link" href="#main" onClick={(event) => {
        event.preventDefault();
        main.current?.focus();
      }}>
        Skip to content
      </a>
      <TitleBar layout={layout} navShown={showNav} drawerNav={navDrawer} />
      {navDrawer && drawerOpen ? <div className="drawer-scrim" aria-hidden onClick={dismissDrawer} /> : null}
      {navMounted ? (
        navDrawer ? (
          // Choosing a thread or page closes the drawer, even one already open.
          <div className="sidebar-drawer" onClick={chooseInNav}>
            <Sidebar route={route} inert={docked && !showNav} />
          </div>
        ) : phone && drawerOpen ? (
          <div ref={sheetNav} className="sidebar-sheet" onClick={chooseInNav}>
            <div className="sidebar-sheet-head">
              <Button small tone="quiet" icon={<ChevronLeft size={14} aria-hidden />} onClick={dismissDrawer}>
                Close
              </Button>
            </div>
            <Sidebar route={route} inert={docked && !showNav} />
          </div>
        ) : (
          <Sidebar route={route} inert={docked && !showNav} />
        )
      ) : null}
      <BackgroundAnnouncer />
      <QuitConfirmation />
      <CloseLeadDialog />
      <TranscriptImportHost />
      <ProjectOverviewHost PlanDialog={SessionPlanDialog} />
      {showPreviewFloat ? (
        <Suspense fallback={null}>
          <LazyPreviewFloat threadId={threadId} />
        </Suspense>
      ) : null}
      <DevicesFloat threadId={threadId} />
      <Toasts
        lead={
          <>
            <CloneJobs />
            <FoldersNotice />
            <GitHubStarPrompt />
          </>
        }
      />
      {palette ? (
        <Suspense fallback={null}>
          <CommandPalette start={palette} onClose={() => setPalette(null)} />
        </Suspense>
      ) : null}
      <IdeWorkspace active={integratedIde} route={route} dock={localDock} onToggleDock={toggleIdeDock}>
        {phone && home && !integratedIde ? (
          // The sidebar is this page, so nothing is drawn under it.
          <main id="main" ref={main} aria-label="Workspace content" tabIndex={-1} hidden />
        ) : (
          // The page under the phone's sheet stays mounted, so its scroll and its terminal survive.
          <main id="main" ref={main} aria-label="Workspace content" tabIndex={-1} className="main" hidden={phone && drawerOpen && !integratedIde}>
            {route.name === "settings" ? (
              // Both boundaries hand the answer back to this page: the failure reports Settings' own address,
              // so focus follows the error state as it follows the page, and both the loading state and the
              // failure answer Escape, because the page that owns the key is not up in either.
              <ScreenBoundary screenKey={routeKey} onScreen={setSettingsOnPage} onClose={() => closeSettings(underneath)}>
                <Suspense fallback={<SettingsLoading onClose={() => closeSettings(underneath)} />}>
                  <SettingsPage section={route.section} sub={route.sub} unknown={route.unknown} row={route.row} onClose={() => closeSettings(underneath)} />
                  <ScreenPainted screenKey={routeKey} onScreen={setSettingsOnPage} />
                </Suspense>
              </ScreenBoundary>
            ) : null}
            {/* The page behind settings stays mounted, so a terminal, preview or scroll position survives. `hidden` takes it out of the
                accessibility tree and the tab order while Settings is open, so the open page owns the only h1. Not `inert`: the theme
                editor's element picker shows this page again (`html[data-inspecting]`) and inert content cannot be pointed at. */}
            <div className="main-view" hidden={route.name === "settings"}>
              <RouteView route={underneath} needsProject={needsProject} onScreen={setScreenOnPage} />
            </div>
          </main>
        )}
      </IdeWorkspace>
    </div>
    </NeedsYouShared>
  );
}
