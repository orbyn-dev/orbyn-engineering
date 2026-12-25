import { Suspense, lazy, useCallback, useEffect, useState, useSyncExternalStore, type ComponentType } from "react";
import { readToken } from "../api/token";
import { loadAll, loadEngines } from "./shell/loading";
import { bridge } from "../api/bridge";
import { ApiFailure, api, setUnauthorizedHandler } from "../api/client";
import { followEnvironmentTheme } from "../api/environmentEvents";
import { followShell, readShellStatus } from "../api/shell";
import { adoptEnvironmentTheme } from "./environmentTheme";
import { toFailure } from "../lib/useAsync";
import { useUi, applyTheme } from "../product/state/ui";
import { ErrorState, Splash } from "../product/ui/states";
import { onShellEvent, ScreenBoundary, Shell } from "./shell";
import { useConnection, watchConnection } from "../product/state/connection";
import { migrateLegacyModelPrefsOnce } from "../product/state/modelStore";
// eslint-disable-next-line architecture/boundaries -- direct store subpath avoids pulling ide/workspace/repos barrels into initial boot
import { useIdeMode } from "../features/ide/ideModeStore";
import { upgradeToast } from "../product/state/healthToasts";

function DeferredHost({ load }: { load: () => Promise<ComponentType<Record<string, never>>> }) {
  const [Host, setHost] = useState<ComponentType<Record<string, never>> | null>(null);
  useEffect(() => {
    let live = true;
    void load()
      .then((Comp) => { if (live) setHost(() => Comp); })
      .catch(() => undefined);
    return () => { live = false; };
  }, [load]);
  return Host ? <Host /> : null;
}

const loadCodeQuitGuard = () => import("./shell/quit/CodeQuitGuard").then((m) => m.CodeQuitGuard);
const loadSnapshotRuntime = () => import("../features/snapshot").then((m) => m.SnapshotRuntime);
const loadLauncherRuntime = () => import("../features/launcher").then((m) => m.LauncherRuntime);
const LauncherWindowHost = lazy(() => import("../features/launcher").then((module) => ({ default: module.LauncherWindowHost })));
const DesktopOverlayView = lazy(() => import("../features/computer").then((module) => ({ default: module.DesktopOverlayView })));
const LivePillView = lazy(() => import("../features/live-pill").then((module) => ({ default: module.LivePillView })));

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
  | { state: "ready"; preloaded: boolean }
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
  if (__ORBYN_PREVIEWS__ && hash.startsWith("#/preview/")) {
    return <DevPreviewHost hash={hash} fallback={<BootedApp />} />;
  }
  if (isLivePillRoute(hash)) {
    return <LivePillHost />;
  }
  return <>
    {bridge()?.invoke && !matchPreviewWindowRoute(hash) && !launcherWindowRoute(hash) && !isComputerOverlayRoute(hash) ? (
      <DeferredHost load={loadCodeQuitGuard} />
    ) : null}
    <BootedApp />
  </>;
}

function loadDesktopStatus() {
  void readShellStatus().catch(() => undefined);
  void useIdeMode.getState().load();
}

function BootedApp() {
  const [boot, setBoot] = useState<Boot>({ state: "loading" });
  const theme = useUi((state) => state.theme);

  useEffect(() => {
    applyTheme(theme);
    if (theme !== "system") return;
    const query = window.matchMedia("(prefers-color-scheme: dark)");
    const follow = () => applyTheme("system");
    query.addEventListener("change", follow);
    return () => query.removeEventListener("change", follow);
  }, [theme]);

  const start = useCallback(() => {
    const abort = new AbortController();
    setUnauthorizedHandler(() => {
      abort.abort();
      setBoot({ state: "sign-in" });
    });
    setBoot({ state: "loading" });
    const infoRequest = api.info(abort.signal);
    const { hostname, hash } = window.location;
    // Only a local launch with a token can start workspace reads ahead of
    // the auth gate. Auxiliary windows never own a workspace poll.
    const local = bridge()?.invoke || ["localhost", "127.0.0.1", "[::1]"].includes(hostname);
    const preloaded = Boolean(local && readToken() && !matchPreviewWindowRoute(hash)
      && !launcherWindowRoute(hash) && !isComputerOverlayRoute(hash));
    if (preloaded) {
      void loadAll();
      void loadEngines();
      loadDesktopStatus();
    }
    infoRequest.then(
      (info) => {
        if (abort.signal.aborted) return;
        adoptEnvironmentTheme(info.environment_theme);
        useConnection.setState({ remote: info.remote, crewPreview: info.crew_preview === true });
        const upgraded = upgradeToast(info);
        if (upgraded) useUi.getState().pushToast(upgraded);
        setBoot({ state: "ready", preloaded });
      },
      (error: unknown) => {
        if (abort.signal.aborted) return;
        const failure = toFailure(error);
        setBoot(failure.status === 401 ? { state: "sign-in" } : { state: "failed", failure });
      },
    );
    return () => abort.abort();
  }, []);

  useEffect(() => {
    const stop = start();
    return () => {
      stop();
      setUnauthorizedHandler(() => undefined);
    };
  }, [start]);

  const ready = boot.state === "ready";
  const preloaded = ready && boot.preloaded;
  useEffect(() => {
    if (!ready) return;
    // The theme streams as it is set; a focus re-check covers a missed frame and Crew Preview switched by a restarted service. A re-check that fails turns the flag off.
    const recheck = () => void api.info().then((info) => { adoptEnvironmentTheme(info.environment_theme); useConnection.setState({ crewPreview: info.crew_preview === true }); }, () => useConnection.setState({ crewPreview: false }));
    const stopTheme = followEnvironmentTheme((theme) => adoptEnvironmentTheme(theme));
    window.addEventListener("focus", recheck);
    return () => {
      window.removeEventListener("focus", recheck);
      stopTheme();
    };
  }, [ready]);
  useEffect(() => {
    if (!ready) return;
    return watchConnection((signal) =>
      api.info(signal).then(
        (info) => useConnection.setState({ crewPreview: info.crew_preview === true }),
        (error: unknown) => {
          // Fail closed: a service that does not answer is not known to run Crew Preview.
          useConnection.setState({ crewPreview: false });
          throw error;
        },
      ),
    );
  }, [ready]);
  useEffect(() => {
    if (!ready) return;
    if (!preloaded) loadDesktopStatus();
    void migrateLegacyModelPrefsOnce().catch(() => undefined);
    const preview = matchPreviewWindowRoute(window.location.hash);
    const auxiliary = Boolean(preview || launcherWindowRoute(window.location.hash) || isComputerOverlayRoute(window.location.hash));
    return followShell((event) => {
      if (auxiliary && event.type === "show_preview") return;
      if (!preview) onShellEvent(event);
      else if (event.type === "failed") useUi.getState().pushToast(event.message);
    }, auxiliary);
  }, [ready, preloaded]);

  switch (boot.state) {
    case "loading":
      return (
        <Splash label="Connecting to Orbyn" />
      );
    case "sign-in":
      // Sign-in is its own chunk, so the boot screen keeps the splash until its code arrives, and a chunk
      // that does not arrive is answered by the boundary rather than by a blank window.
      return (
        <ScreenBoundary>
          <Suspense fallback={<Splash label="Connecting to Orbyn" />}>
            <SignIn onSignedIn={start} />
          </Suspense>
        </ScreenBoundary>
      );
    case "failed":
      return (
        <main className="boot">
          <ErrorState title="Can't reach Orbyn" failure={boot.failure} onRetry={start} />
        </main>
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
          <DeferredHost load={loadSnapshotRuntime} />
          {preview ? (
            <Suspense fallback={null}>
              <PreviewWindow {...preview} />
            </Suspense>
          ) : (
            <>
              <DeferredHost load={loadLauncherRuntime} />
              <Shell preloaded={preloaded} />
            </>
          )}
        </>
      );
    }
  }
}
