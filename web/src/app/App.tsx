import { Suspense, lazy, useCallback, useEffect, useRef, useState, useSyncExternalStore, type ComponentType } from "react";
import { bridge } from "../api/bridge";
import { ApiFailure, NETWORK_ERROR, api, setUnauthorizedHandler } from "../api/client";
import { followEnvironmentTheme } from "../api/environmentEvents";
import { desktopServiceOrigin } from "../api/origin";
import { followShell, readShellStatus } from "../api/shell";
import { readToken } from "../api/token";
import { adoptEnvironmentTheme } from "./environmentTheme";
import { AWAKE, registerRefresh } from "../lib/dataRefresh";
import { toFailure } from "../lib/useAsync";
import { useUi, applyTheme } from "../product/state/ui";
import { Logo } from "../product/ui/Logo";
import { clearBootPrefetch, useWorkspace } from "../product/state/workspace";
import { ErrorState, Splash } from "../product/ui/states";
import { BootWindowChrome } from "./TitleBar";
import { onShellEvent, ScreenBoundary, Shell } from "./shell";
import { clearCrewPreviewOnProbeFailure, setCrewPreviewFromInfo, useConnection, watchConnection } from "../product/state/connection";
import { migrateLegacyModelPrefsOnce } from "../product/state/modelStore";
// eslint-disable-next-line architecture/boundaries -- direct store subpath avoids pulling ide/workspace/repos barrels into initial boot
import { useIdeMode } from "../features/ide/ideModeStore";
import { upgradeToast } from "../product/state/healthToasts";

export function DeferredHost({
  label,
  load,
  onError,
}: {
  label: string;
  load: () => Promise<ComponentType<Record<string, never>>>;
  onError?: (error: unknown) => void;
}) {
  const [Host, setHost] = useState<ComponentType<Record<string, never>> | null>(null);
  useEffect(() => {
    let live = true;
    void load().then(
      (Comp) => { if (live) setHost(() => Comp); },
      (error: unknown) => {
        if (!live) return;
        console.error(`[DeferredHost] Failed to load ${label}:`, error);
        onError?.(error);
      },
    );
    return () => { live = false; };
  }, [label, load, onError]);
  return Host ? <Host /> : null;
}

const onQuitGuardLoadError = () => {
  useUi.getState().pushToast("Couldn't load the unsaved-changes guard. Reload if closing behaves unexpectedly.");
};

const loadCodeQuitGuard = () => import("./shell/quit/CodeQuitGuard").then((m) => m.CodeQuitGuard);
const loadPointChat = () => import("../features/point-chat").then((m) => m.PointChatRuntime);
const loadSnapshotRuntime = () => import("../features/snapshot").then((m) => m.SnapshotRuntime);
const loadLauncherRuntime = () => import("../features/launcher").then((m) => m.LauncherRuntime);
const LauncherWindowHost = lazy(() => import("../features/launcher").then((module) => ({ default: module.LauncherWindowHost })));
const DesktopOverlayView = lazy(() => import("../features/computer").then((module) => ({ default: module.DesktopOverlayView })));
const LivePillView = lazy(() => import("../features/live-pill").then((module) => ({ default: module.LivePillView })));
const PointChatWindow = lazy(() => import("../features/point-chat"));

/** The sign-in screen is a boot screen as well as a page: it is fetched when a service asks for a key. */
const SignIn = lazy(() => import("../features/onboarding").then((module) => ({ default: module.SignIn })));
/** Detached preview window: only fetched when the window hash opens a preview route. */
const PreviewWindow = lazy(() =>
  import("../features/panels").then((module) => ({ default: module.PreviewWindow })),
);

/** Matches `#/preview/<threadId>/<tabId>` without statically pulling in the panels feature barrel. */
function matchPreviewWindowRoute(hash: string): { threadId: string; tabId: string } | null {
  const match = /^#\/preview\/([A-Za-z0-9_-]{1,128})\/([A-Za-z0-9_-]{1,128})$/.exec(hash);
  return match?.[1] && match[2] ? { threadId: match[1], tabId: match[2] } : null;
}

function isComputerOverlayRoute(hash: string): boolean {
  return hash.startsWith("#/computer-overlay");
}

function launcherWindowRoute(hash: string): "menubar" | "quick-launcher" | null {
  if (hash === "#/menubar") return "menubar";
  if (hash === "#/quick-launcher") return "quick-launcher";
  return null;
}

function isLivePillRoute(hash: string): boolean {
  return hash === "#/live-pill" || hash.startsWith("#/live-pill?") || hash.startsWith("#/live-pill/");
}

/**
 * Dev-only preview screens: dynamically loaded only when `__ORBYN_PREVIEWS__` is true and the hash targets a preview route.
 * A Crew preview skips the boot, so it sets the connection's Crew flag itself for its live frames.
 */
function DevPreviewHost({ hash, fallback }: { hash: string; fallback: React.ReactNode }) {
  const [matched, setMatched] = useState<{ hash: string; node: React.ReactNode | null } | null>(null);

  useEffect(() => {
    let active = true;
    let previousCrewPreview: boolean | null = null;
    void (async () => {
      let node: React.ReactNode | null = null;
      if (/^#\/preview\/(?:connections|settings)\//.test(hash)) {
        const { connectionsPreviewRoute, ConnectionsPreview } = await import("../features/settings");
        const frame = connectionsPreviewRoute(hash);
        if (frame && ConnectionsPreview) node = <ConnectionsPreview frame={frame} />;
      } else if (hash.startsWith("#/preview/snapshot")) {
        const { snapshotPreviewRoute, SnapshotPreview } = await import("../features/snapshot");
        if (snapshotPreviewRoute(hash) && SnapshotPreview) node = <SnapshotPreview />;
      } else if (hash.startsWith("#/preview/crew/")) {
        const { crewPreviewRoute, CrewPreview } = await import("../features/crew");
        const name = crewPreviewRoute(hash);
        if (name && CrewPreview) {
          if (!active) return;
          previousCrewPreview = useConnection.getState().crewPreview;
          useConnection.setState({ crewPreview: true });
          node = <CrewPreview name={name} />;
        }
      } else if (hash.startsWith("#/preview/devices")) {
        const { devicesPreviewRoute, DevicesPreview } = await import("../features/devices");
        if (devicesPreviewRoute(hash) && DevicesPreview) node = <DevicesPreview />;
      } else if (hash === "#/preview/memory" || hash.startsWith("#/preview/memory/") || hash.startsWith("#/preview/memory?")) {
        const { memoryPreviewRoute, MemoryPreview } = await import("../features/memory");
        const frame = memoryPreviewRoute(hash);
        if (frame && MemoryPreview) node = <MemoryPreview frame={frame} />;
      } else if (hash.startsWith("#/preview/command-blocks") || hash.startsWith("#/preview/attention")) {
        const { commandBlocksPreviewRoute, CommandBlocksPreview, attentionPreviewRoute, AttentionPreview } = await import("../features/panels");
        if (commandBlocksPreviewRoute(hash) && CommandBlocksPreview) node = <CommandBlocksPreview />;
        else if (attentionPreviewRoute(hash) && AttentionPreview) node = <AttentionPreview />;
      } else if (/^#\/preview\/[a-z-]+$/.test(hash)) {
        const { previewScreenRoute, PreviewScreen } = await import("../features/platform");
        const name = previewScreenRoute(hash);
        if (name && PreviewScreen) node = <PreviewScreen name={name} />;
      }
      if (active) setMatched({ hash, node });
    })();
    return () => {
      active = false;
      if (previousCrewPreview !== null) useConnection.setState({ crewPreview: previousCrewPreview });
    };
  }, [hash]);

  if (!matched || matched.hash !== hash) return null;
  if (matched.node) return <Suspense fallback={null}>{matched.node}</Suspense>;
  return <>{fallback}</>;
}

type Boot =
  | { state: "loading" }
  | { state: "ready" }
  | { state: "sign-in" }
  | { state: "failed"; failure: ApiFailure };

const subscribeHash = (notify: () => void) => {
  window.addEventListener("hashchange", notify);
  return () => window.removeEventListener("hashchange", notify);
};
const readHash = () => window.location.hash;

function LivePillHost() {
  const theme = useUi((state) => state.theme);
  useEffect(() => {
    applyTheme(theme);
    if (theme !== "system") return;
    const query = window.matchMedia("(prefers-color-scheme: dark)");
    const follow = () => applyTheme("system");
    query.addEventListener("change", follow);
    return () => query.removeEventListener("change", follow);
  }, [theme]);
  return (
    <Suspense fallback={null}>
      <LivePillView />
    </Suspense>
  );
}

function isAuxiliaryRoute(hash: string): boolean {
  return Boolean(matchPreviewWindowRoute(hash) || launcherWindowRoute(hash) || isComputerOverlayRoute(hash));
}

/** A platform design screen (dev builds only) skips the boot and makes no request. */
export function App() {
  const hash = useSyncExternalStore(subscribeHash, readHash);
  useEffect(() => {
    const sync = () => useUi.getState().syncReduceMotion();
    sync();
    const query = window.matchMedia?.("(prefers-reduced-motion: reduce)");
    query?.addEventListener?.("change", sync);
    return () => query?.removeEventListener?.("change", sync);
  }, []);
  const auxiliary = isAuxiliaryRoute(hash);
  if (__ORBYN_PREVIEWS__ && hash.startsWith("#/preview/")) {
    return <DevPreviewHost hash={hash} fallback={<BootedApp auxiliary={auxiliary} />} />;
  }
  if (hash.startsWith("#/point-chat/")) {
    const session = hash.slice("#/point-chat/".length);
    if (!/^[A-Za-z0-9-]{16,64}$/.test(session)) return null;
    return <Suspense fallback={null}><PointChatWindow key={session} session={session} /></Suspense>;
  }
  if (isLivePillRoute(hash)) {
    return <LivePillHost />;
  }
  return <>
    {bridge()?.invoke && !auxiliary ? (
      <DeferredHost label="CodeQuitGuard" load={loadCodeQuitGuard} onError={onQuitGuardLoadError} />
    ) : null}
    <BootedApp auxiliary={auxiliary} />
  </>;
}

function isLoopbackHost(host: string): boolean {
  return host === "localhost" || host === "127.0.0.1" || host === "[::1]" || host === "::1" || host.endsWith(".localhost");
}

function canPreflightBoot(): boolean {
  if (typeof window !== "undefined" && isAuxiliaryRoute(window.location.hash)) return false;
  if (readToken() !== null || typeof bridge()?.invoke === "function") return true;
  try {
    if (desktopServiceOrigin(window.location) !== null) return true;
  } catch {
    return false;
  }
  return typeof window !== "undefined" && isLoopbackHost(window.location.hostname);
}

function BootedApp({ auxiliary }: { auxiliary: boolean }) {
  const [boot, setBoot] = useState<Boot>({ state: "loading" });
  const theme = useUi((state) => state.theme);
  const preflightedRef = useRef(false);
  const bootAbortRef = useRef<AbortController | null>(null);

  useEffect(() => {
    applyTheme(theme);
    if (theme !== "system") return;
    const query = window.matchMedia("(prefers-color-scheme: dark)");
    const follow = () => applyTheme("system");
    query.addEventListener("change", follow);
    return () => query.removeEventListener("change", follow);
  }, [theme]);

  const start = useCallback(() => {
    bootAbortRef.current?.abort();
    clearBootPrefetch();
    preflightedRef.current = false;
    const abort = new AbortController();
    bootAbortRef.current = abort;
    // Each sign-in or retry owns its 401 handler, including concurrent preflight reads.
    setUnauthorizedHandler(() => {
      if (abort.signal.aborted) return;
      abort.abort();
      clearBootPrefetch();
      preflightedRef.current = false;
      setBoot({ state: "sign-in" });
    });
    setBoot({ state: "loading" });
    const preflight = canPreflightBoot();
    preflightedRef.current = preflight;
    if (preflight) {
      useWorkspace.getState().prefetchBoot(abort.signal);
      void readShellStatus(abort.signal).catch(() => undefined);
      void useIdeMode.getState().load(abort.signal);
    }
    api.info(abort.signal).then(
      (info) => {
        if (abort.signal.aborted) return;
        adoptEnvironmentTheme(info.environment_theme);
        useConnection.setState({ remote: info.remote, crewPreview: info.crew_preview === true, crewPreviewUncertain: false });
        const upgraded = upgradeToast(info);
        if (upgraded) useUi.getState().pushToast(upgraded);
        setBoot({ state: "ready" });
      },
      (error: unknown) => {
        if (abort.signal.aborted) return;
        const failure = toFailure(error);
        abort.abort();
        clearBootPrefetch();
        preflightedRef.current = false;
        setBoot(failure.status === 401 ? { state: "sign-in" } : { state: "failed", failure });
      },
    );
    return () => {
      bootAbortRef.current?.abort();
      clearBootPrefetch();
      preflightedRef.current = false;
    };
  }, []);

  useEffect(start, [start]);

  const ready = boot.state === "ready";
  useEffect(() => {
    if (!ready) return;
    return followEnvironmentTheme((theme) => adoptEnvironmentTheme(theme));
  }, [ready]);
  useEffect(() => {
    if (!ready) return;
    // The theme streams as it is set; a focus re-check covers a missed frame and Crew Preview switched by a restarted service. A re-check that fails turns the flag off.
    const recheck = () =>
      void api.info().then(
        (info) => {
          adoptEnvironmentTheme(info.environment_theme);
          setCrewPreviewFromInfo(info.crew_preview === true);
        },
        () => clearCrewPreviewOnProbeFailure(),
      );
    if (auxiliary) {
      window.addEventListener("focus", recheck);
      return () => window.removeEventListener("focus", recheck);
    }
    return registerRefresh(
      (what) => what === AWAKE,
      (heard) => {
        if (heard.includes(AWAKE)) recheck();
      },
    );
  }, [ready, auxiliary]);
  useEffect(() => {
    if (!ready) return;
    return watchConnection((signal) =>
      api.info(signal).then(
        (info) => setCrewPreviewFromInfo(info.crew_preview === true),
        (error: unknown) => {
          // Fail closed: a service that does not answer is not known to run Crew Preview.
          clearCrewPreviewOnProbeFailure();
          throw error;
        },
      ),
    );
  }, [ready]);
  useEffect(() => {
    if (!ready) return;
    if (!preflightedRef.current) {
      void readShellStatus().catch(() => undefined);
      void useIdeMode.getState().load();
    }
    void migrateLegacyModelPrefsOnce().catch(() => undefined);
    const preview = matchPreviewWindowRoute(window.location.hash);
    const auxiliary = Boolean(preview || launcherWindowRoute(window.location.hash) || isComputerOverlayRoute(window.location.hash));
    return followShell((event) => {
      if (auxiliary && event.type === "show_preview") return;
      if (!preview) onShellEvent(event);
      else if (event.type === "failed") useUi.getState().pushToast(event.message);
    }, auxiliary);
  }, [ready]);

  switch (boot.state) {
    case "loading":
      return (
        <>
          <BootWindowChrome />
          <Splash label="Connecting to Orbyn" />
        </>
      );
    case "sign-in":
      // Sign-in is its own chunk, so the boot screen keeps the splash until its code arrives, and a chunk
      // that does not arrive is answered by the boundary rather than by a blank window.
      return (
        <>
          <BootWindowChrome />
          <ScreenBoundary>
            <Suspense fallback={<Splash label="Connecting to Orbyn" />}>
              <SignIn onSignedIn={start} />
            </Suspense>
          </ScreenBoundary>
        </>
      );
    case "failed":
      return (
        <>
          <BootWindowChrome />
          <main className="standalone">
            <div className="standalone-card">
              <span className="standalone-brand">
                <Logo size={28} />
                Orbyn Engineering
              </span>
              <ErrorState
                heading="h1"
                title="Can't reach Orbyn"
                failure={boot.failure}
                hint={
                  boot.failure.code === "unavailable" || boot.failure.code === NETWORK_ERROR
                    ? "Check that the Orbyn service is running and try again."
                    : undefined
                }
                onRetry={start}
              />
            </div>
          </main>
        </>
      );
    case "ready": {
      if (isComputerOverlayRoute(window.location.hash)) {
        return <Suspense fallback={null}><DesktopOverlayView /></Suspense>;
      }
      const preview = matchPreviewWindowRoute(window.location.hash);
      const launcherSurface = launcherWindowRoute(window.location.hash);
      if (launcherSurface) {
        return <Suspense fallback={null}><LauncherWindowHost surface={launcherSurface} /></Suspense>;
      }
      return (
        <>
          <DeferredHost label="SnapshotRuntime" load={loadSnapshotRuntime} />
          {preview ? (
            <Suspense fallback={null}>
              <PreviewWindow {...preview} />
            </Suspense>
          ) : (
            <>
              <DeferredHost label="PointChatRuntime" load={loadPointChat} />
              <DeferredHost label="LauncherRuntime" load={loadLauncherRuntime} />
              <Shell />
            </>
          )}
        </>
      );
    }
  }
}
