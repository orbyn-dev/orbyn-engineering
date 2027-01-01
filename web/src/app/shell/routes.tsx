import { Activity, lazy, Suspense, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useLayoutWidth } from "../../lib/useLayout";
import { QueueScope } from "../../lib/useQueueReturn";
import { useConnection } from "../../product/state/connection";
import { useThreadStream } from "../../product/state/threadLogs";
import { useWorkspace } from "../../product/state/workspace";
// eslint-disable-next-line architecture/boundaries -- direct store subpath avoids pulling explorer/workspace barrels into initial boot
import { useExplorer } from "../../features/workspace/explorer/store";
import { DraftPreviewScope, previewFiles, type PreviewScope } from "../../product/state/navigation/filePreview";
import { isFileTab, parseFileTab, useUi } from "../../product/state/ui";
import { Empty, Loading, NarrowBack } from "../../product/ui/states";
import { LinkButton } from "../../ui/controls";
import { redirect, routeHref, useRoute, type Route } from "../../product/state/route";
import { ScreenBoundary } from "./ScreenBoundary";

export type PageRoute = Exclude<Route, { name: "settings" }>;

/**
 * Every route screen is a dynamic import, so a cold load runs the shell and the screen of the open
 * address instead of all of them; a screen's code arrives when its address first opens. Each screen
 * comes through its feature's front door, the only module the app may import from a feature, so one
 * import per feature keeps one chunk (see the groups in vite.config.ts), and two screens of the same
 * feature share the request already made for the first.
 */
const DraftView = lazy(() => import("../../features/onboarding").then((module) => ({ default: module.DraftView })));
const EmptyProject = lazy(() => import("../../features/onboarding").then((module) => ({ default: module.EmptyProject })));
const TrustFolder = lazy(() => import("../../features/onboarding").then((module) => ({ default: module.TrustFolder })));
const WelcomeHost = lazy(() => import("../../features/onboarding").then((module) => ({ default: module.WelcomeHost })));
const WelcomePage = lazy(() => import("../../features/onboarding").then((module) => ({ default: module.WelcomePage })));
// eslint-disable-next-line architecture/boundaries -- direct lazy subpath prevents static barrel imports in workspace from pulling CrewSurface into initial boot
const CrewSurface = lazy(() => import("../../features/crew/autopilot/approvals/CrewSurface").then((module) => ({ default: module.CrewSurface })));
// eslint-disable-next-line architecture/boundaries -- direct lazy subpath prevents static barrel imports in workspace from pulling IssuesPage into initial boot
const IssuesPage = lazy(() => import("../../features/issues/list/IssuesPage").then((module) => ({ default: module.IssuesPage })));
// eslint-disable-next-line architecture/boundaries -- direct lazy subpath prevents static barrel imports in workspace/dataRefresh from pulling PullsPage into initial boot
const PullsPage = lazy(() => import("../../features/pulls/list/PullsPage").then((module) => ({ default: module.PullsPage })));
const ArchiveSection = lazy(() => import("../../features/settings").then((module) => ({ default: module.ArchiveSection })));
const ScheduledTasksPage = lazy(() => import("../../features/settings").then((module) => ({ default: module.ScheduledTasksPage })));
// eslint-disable-next-line architecture/boundaries -- direct lazy subpath prevents static barrel imports in workspace from pulling SkillsPage into initial boot
const SkillsPage = lazy(() => import("../../features/skills/SkillsPage").then((module) => ({ default: module.SkillsPage })));
const UsagePage = lazy(() => import("../../features/usage").then((module) => ({ default: module.UsagePage })));
const MemoryPage = lazy(() => import("../../features/memory").then((module) => ({ default: module.MemoryPage })));
const PluginsPage = lazy(() => import("../../features/plugins").then((module) => ({ default: module.PluginsPage })));
// eslint-disable-next-line architecture/boundaries -- direct lazy subpath prevents static barrel imports in ide from pulling GateHistoryPage into initial boot
const GateHistoryPage = lazy(() => import("../../features/panels/gate/GateHistoryPage").then((module) => ({ default: module.GateHistoryPage })));
// eslint-disable-next-line architecture/boundaries -- direct lazy subpath keeps InspectArtifactPage in its lazy chunk
const InspectArtifactPage = lazy(() => import("../../features/tools/inspect/InspectArtifactPage").then((module) => ({ default: module.InspectArtifactPage })));
// eslint-disable-next-line architecture/boundaries -- direct lazy subpath keeps SecurityReviewPage in its lazy chunk
const SecurityReviewPage = lazy(() => import("../../features/tools/security/SecurityReviewPage").then((module) => ({ default: module.SecurityReviewPage })));
const LazyFilePanelAside = lazy(() =>
  // eslint-disable-next-line architecture/boundaries -- lazy subpath avoids pulling the full panels barrel
  import("../../features/panels/FilePanel").then((module) => ({ default: module.FilePanelAside })),
);

export function FilePanelGate({ children, projectId }: { children: ReactNode; projectId?: string }) {
  const [draft, setDraft] = useState<PreviewScope | null>(null);
  const scope = projectId ? { projectId, reuse: null } : draft;
  const ideIntegrated = useUi((state) => state.ideIntegrated);
  const open = useUi((state) => state.panelOpen);
  const order = useUi((state) => state.panelTabOrder);
  const owner = open && !ideIntegrated && scope && order.some((id) => {
    const target = isFileTab(id) ? parseFileTab(id) : null;
    return target?.kind === "explorer" && !target.repoId && target.projectId === scope.projectId;
  }) ? scope.projectId : null;
  const kept = useExplorer((state) => owner ? state.worktrees[owner] : undefined);
  // Never mount a saved tab from a previous visit until the current checkout list confirms it.
  const visit = useMemo(() => ({ owner }), [owner]);
  const [verified, setVerified] = useState<typeof visit>();
  useEffect(() => {
    if (!owner) return;
    let active = true;
    const explorer = useExplorer.getState();
    const refresh = () => explorer.loadWorktrees(owner, { thread: null, refresh: true });
    // A fast A → B → A can share the first A request. Drain it before verifying this visit.
    const inFlight = explorer.worktrees[owner]?.loading;
    void refresh().then(async () => {
      if (active && inFlight) await refresh();
      if (active) setVerified(visit);
    });
    return () => { active = false; };
  }, [owner, visit]);
  const files = visit === verified && scope && owner && !kept?.loading && !kept?.error && kept?.data?.project_id === owner
    ? previewFiles(order, scope, kept.data.worktrees) : [];
  const layout = useLayoutWidth();
  const shown = files.length > 0;
  const sheet = shown && layout === "phone";
  return (
    <div className={shown ? "thread-layout" : undefined} style={shown ? undefined : { display: "contents" }}>
      <div className={shown ? "thread-main" : undefined} style={shown ? undefined : { display: "contents" }} hidden={sheet}>
        <DraftPreviewScope.Provider value={setDraft}>{children}</DraftPreviewScope.Provider>
      </div>
      {shown ? (
        <Suspense fallback={null}>
          <LazyFilePanelAside files={files} />
        </Suspense>
      ) : null}
    </div>
  );
}

function GateRouteScreen() {
  const crewPreview = useConnection((state) => state.crewPreview);
  useEffect(() => {
    redirect(crewPreview ? { name: "crew", tab: "review" } : { name: "pulls", tab: "gate" });
  }, [crewPreview]);
  return crewPreview ? <CrewSurface key="review:" tab="review" /> : <GateHistoryPage embeddedInReviews />;
}

function Home({ needsProject }: { needsProject: boolean }) {
  const setupOpen = useUi((state) => state.welcomeStep !== null);
  return (
    <div className="home-stack">
      {setupOpen || needsProject ? <WelcomeHost needsProject={needsProject} /> : <DraftView key="draft" projectId={null} />}
    </div>
  );
}

/**
 * Nothing drawn: reports the moment the screen for an address is on the page. Focus follows the
 * screen, so the shell waits for this rather than moving focus to a page that has not arrived.
 */
export function ScreenPainted({ screenKey, onScreen }: { screenKey: string; onScreen: (key: string) => void }) {
  useEffect(() => {
    onScreen(screenKey);
  }, [screenKey, onScreen]);
  return null;
}

type ThreadComponent = typeof import("../../features/thread").ThreadView;

type ThreadLoadState =
  | { status: "ready"; Component: ThreadComponent }
  | { status: "loading" }
  | { status: "error"; error: unknown };

// Retain only the imported component, never chat data. A warm route mounts
// synchronously even when Code has unmounted the whole route frame.
let loadedThread: ThreadComponent | undefined;

// React can throttle consecutive Suspense reveals during launch. Resolve only
// the requested chat chunk in a normal update, keeping the shell interactive
// and reporting focus readiness after the conversation has actually mounted.
function ThreadScreen({ id, screenKey, onScreen }: { id: string; screenKey: string; onScreen: (key: string) => void }) {
  // Start replay alongside the chunk. The route stays inside Activity, so Inbox still stops it.
  const activeRunId = useWorkspace((state) => {
    const thread = state.threads[id];
    return thread ? (thread.active_run?.id ?? null) : undefined;
  });
  useThreadStream(id, activeRunId);
  const [loadState, setLoadState] = useState<ThreadLoadState>(() =>
    loadedThread ? { status: "ready", Component: loadedThread } : { status: "loading" },
  );

  useEffect(() => {
    if (loadState.status !== "loading") return;
    let cancelled = false;
    import("../../features/thread")
      .then((module) => {
        loadedThread = module.ThreadView;
        if (!cancelled) setLoadState({ status: "ready", Component: module.ThreadView });
      })
      .catch((error: unknown) => {
        if (!cancelled) setLoadState({ status: "error", error });
      });
    return () => {
      cancelled = true;
    };
  }, [loadState.status]);

  if (loadState.status === "error") throw loadState.error;
  if (loadState.status === "loading") return <Loading label="Opening the page" />;
  const ThreadView = loadState.Component;
  return (
    <>
      <ThreadView key={id} id={id} />
      <ScreenPainted screenKey={screenKey} onScreen={onScreen} />
    </>
  );
}

export function RouteView({
  route,
  needsProject,
  onScreen,
}: {
  route: PageRoute;
  needsProject: boolean;
  onScreen: (key: string) => void;
}) {
  // Chat and Inbox keep each other's surface mounted while one of them is showing, so switching
  // between them keeps ThreadView and CrewSurface's local state (draft, composer, panel, tab,
  // scroll) and never remounts either. Any other address leaves both behind.
  const kept = useRef<{
    thread: Extract<PageRoute, { name: "thread" }> | null;
    crew: Extract<PageRoute, { name: "crew" }> | null;
  }>({ thread: null, crew: null });
  const keeping = route.name === "thread" || route.name === "crew";
  if (!keeping) {
    kept.current.thread = null;
    kept.current.crew = null;
  } else if (route.name === "thread") {
    kept.current.thread = route;
  } else {
    kept.current.crew = route;
  }

  const renderScreen = (r: PageRoute) => {
    const screenKey = routeHref(r);
    const page = (
      // The boundary sits outside Suspense, so a chunk that does not arrive is answered here instead of taking
      // the whole app down, and it is keyed by the address, so moving to another screen tries that one. It
      // reports that address itself when the screen fails, so focus follows the error state as it follows a
      // screen that arrived.
      <ScreenBoundary
        key={r.name === "pulls" || r.name === "issues" || r.name === "security-review" ? r.name : screenKey}
        screenKey={screenKey}
        onScreen={onScreen}
      >
        {/* The boundary sits inside the page's own frame, so the file panel, the title bar and the
            sidebar stay put while a screen's chunk loads, and Loading draws nothing at all unless the
            wait outlasts 400 ms. */}
        <Suspense fallback={<Loading label="Opening the page" />}>
          {r.name === "thread" ? (
            <ThreadScreen id={r.id} screenKey={screenKey} onScreen={onScreen} />
          ) : (
            <>
              <PageScreen route={r} needsProject={needsProject} />
              <ScreenPainted screenKey={screenKey} onScreen={onScreen} />
            </>
          )}
        </Suspense>
      </ScreenBoundary>
    );
    if (r.name === "issues") return <QueueScope key="issues">{page}</QueueScope>;
    if (r.name === "pulls") return <QueueScope key="pulls">{page}</QueueScope>;
    return r.name === "home" || r.name === "new" || r.name === "project" ? (
      <FilePanelGate key={screenKey} {...(r.name === "project" ? { projectId: r.projectId } : {})}>{page}</FilePanelGate>
    ) : (
      page
    );
  };

  if (keeping) {
    const thread = kept.current.thread;
    const crew = kept.current.crew;
    return (
      // display: contents keeps the shell's layout exactly as if the slot wrappers were not there.
      <div style={{ display: "contents" }}>
        {thread ? (
          <KeepAlive key="thread" active={route.name === "thread"}>
            {renderScreen(thread)}
          </KeepAlive>
        ) : null}
        {crew ? (
          <KeepAlive key="crew" active={route.name === "crew"}>
            {renderScreen(crew)}
          </KeepAlive>
        ) : null}
      </div>
    );
  }
  return renderScreen(route);
}

/**
 * One kept surface. Hidden, it leaves the accessibility tree, the tab order and page-level
 * queries; React's Activity then unmounts its effects, so subscriptions and timers stop instead
 * of running twice, and re-runs them once when the surface shows again. React state and DOM stay.
 */
function KeepAlive({ active, children }: { active: boolean; children: ReactNode }) {
  return (
    <div hidden={!active} inert={!active} style={{ display: "contents" }}>
      <Activity mode={active ? "visible" : "hidden"}>{children}</Activity>
    </div>
  );
}

function ArchiveRoute() {
  const route = useRoute();
  useEffect(() => {
    if (/^#\/settings\/archive(?:\/|\?|$)/.test(window.location.hash)) redirect({ name: "archive" });
  }, [route]);
  return (
    <section className="archive-history">
      <header className="archive-history-head">
        <NarrowBack />
        <h1 data-page-title tabIndex={-1}>Archived chats</h1>
      </header>
      <ArchiveSection />
    </section>
  );
}

function UsageRoute() {
  const route = useRoute();
  useEffect(() => {
    if (/^#\/settings\/(?:budgets|usage|usage-budgets)(?:\/|\?|$)/.test(window.location.hash)) redirect({ name: "usage" });
  }, [route]);
  return <UsagePage />;
}

function TasksRoute({ route }: { route: Extract<PageRoute, { name: "tasks" }> }) {
  useEffect(() => {
    if (/^#\/settings\/tasks(?:\/|\?|$)/.test(window.location.hash)) redirect(route);
  }, [route]);
  return <ScheduledTasksPage />;
}

function PluginsRoute({ route }: { route: Extract<PageRoute, { name: "plugins" }> }) {
  useEffect(() => {
    if (/^#\/settings\/(?:tools|labs|browser)(?:\/|\?|$)/.test(window.location.hash)) redirect(route);
  }, [route]);
  return <PluginsPage plugin={route.plugin} />;
}

function PageScreen({ route, needsProject }: { route: Exclude<PageRoute, { name: "thread" }>; needsProject: boolean }) {
  switch (route.name) {
    case "archive":
      return <ArchiveRoute />;
    case "home":
      return <Home needsProject={needsProject} />;
    case "pulls":
      return route.tab === "gate" ? <GateHistoryPage embeddedInReviews /> : <PullsPage />;
    case "issues":
      return <IssuesPage />;
    case "usage":
      return <UsageRoute />;
    case "welcome":
      return <WelcomePage />;
    case "skills":
      return <SkillsPage skill={route.skill} />;
    case "tasks":
      return <TasksRoute route={route} />;
    case "memory":
      return <MemoryPage />;
    case "gate":
      return <GateRouteScreen />;
    case "inspect":
      return <InspectArtifactPage />;
    case "plugins":
      return <PluginsRoute route={route} />;
    case "security-review":
      return <SecurityReviewPage />;
    case "crew":
      return <CrewSurface key={`${route.tab}:${route.task ?? ""}`} tab={route.tab} task={route.task} />;
    case "new":
      return <DraftView key={route.projectId ?? "draft"} projectId={route.projectId} />;
    case "project":
      return <EmptyProject key={route.projectId} projectId={route.projectId} />;
    case "trust":
      return <TrustFolder projectId={route.projectId} threadId={route.threadId} />;
    case "not-found":
      // An address that names no screen says so, in the same empty state every page already uses for a
      // subject that is not there (Engineer Designs, "Loading, empty and error": a plain empty state with
      // one action). No not-found frame exists in the designs, so nothing new is drawn here.
      return (
        <div className="page page-centered">
          <Empty heading="h1" title="Page not found">
            <LinkButton href={routeHref({ name: "home" })}>Back to workspace</LinkButton>
          </Empty>
        </div>
      );
  }
}
