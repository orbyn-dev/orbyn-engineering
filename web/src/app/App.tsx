import { Suspense, lazy, useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { ApiFailure, api, setUnauthorizedHandler } from "../api/client";
import { followEnvironmentTheme } from "../api/environmentEvents";
import { followShell, readShellStatus } from "../api/shell";
import { adoptEnvironmentTheme } from "./environmentTheme";
import { toFailure } from "../lib/useAsync";
import { useUi, applyTheme } from "../product/state/ui";
import { ErrorState, Splash } from "../product/ui/states";
import { onShellEvent, ScreenBoundary, Shell } from "./shell";
import { useConnection, watchConnection } from "../product/state/connection";
import { upgradeToast } from "../product/state/healthToasts";
import { AttentionPreview, attentionPreviewRoute, CommandBlocksPreview, commandBlocksPreviewRoute, PreviewWindow, previewWindowRoute } from "../features/panels";
import { CrewPreview, crewPreviewRoute } from "../features/crew";
import { PreviewScreen, previewScreenRoute } from "../features/platform";
import { SnapshotPreview, SnapshotRuntime, snapshotPreviewRoute } from "../features/snapshot";
import { LauncherRuntime, LauncherWindowHost, launcherWindowRoute } from "../features/launcher";
import { DevicesPreview, devicesPreviewRoute } from "../features/devices";
import { ConnectionsPreview, connectionsPreviewRoute } from "../features/settings";
import { MemoryPreview, memoryPreviewRoute } from "../features/memory";

/** The sign-in screen is a boot screen as well as a page: it is fetched when a service asks for a key. */
const SignIn = lazy(() => import("../features/onboarding").then((module) => ({ default: module.SignIn })));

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

/** A platform design screen (dev builds only) skips the boot and makes no request. */
export function App() {
  const hash = useSyncExternalStore(subscribeHash, readHash);
  const screen = previewScreenRoute(hash);
  const crewScreen = crewPreviewRoute(hash);
  const snapshotScreen = snapshotPreviewRoute(hash);
  const devicesScreen = devicesPreviewRoute(hash);
  const connectionsScreen = connectionsPreviewRoute(hash);
  if (connectionsScreen && ConnectionsPreview) {
    return (
      <Suspense fallback={null}>
        <ConnectionsPreview frame={connectionsScreen} />
      </Suspense>
    );
  }
  const memoryScreen = memoryPreviewRoute(hash);
  if (snapshotScreen && SnapshotPreview) {
    return (
      <Suspense fallback={null}>
        <SnapshotPreview />
      </Suspense>
    );
  }
  if (crewScreen && CrewPreview) {
    return (
      <Suspense fallback={null}>
        <CrewPreview name={crewScreen} />
      </Suspense>
    );
  }
  if (devicesScreen && DevicesPreview) {
    return (
      <Suspense fallback={null}>
        <DevicesPreview />
      </Suspense>
    );
  }
  if (memoryScreen && MemoryPreview) {
    return (
      <Suspense fallback={null}>
        <MemoryPreview frame={memoryScreen} />
      </Suspense>
    );
  }
  if (commandBlocksPreviewRoute(hash) && CommandBlocksPreview) {
    return (
      <Suspense fallback={null}>
        <CommandBlocksPreview />
      </Suspense>
    );
  }
  if (attentionPreviewRoute(hash) && AttentionPreview) {
    return (
      <Suspense fallback={null}>
        <AttentionPreview />
      </Suspense>
    );
  }
  if (screen && PreviewScreen) {
    return (
      <Suspense fallback={null}>
        <PreviewScreen name={screen} />
      </Suspense>
    );
  }
  return <BootedApp />;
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
    setBoot({ state: "loading" });
    api.info(abort.signal).then(
      (info) => {
        adoptEnvironmentTheme(info.environment_theme);
        useConnection.setState({ remote: info.remote, crewPreview: info.crew_preview === true });
        const upgraded = upgradeToast(info);
        if (upgraded) useUi.getState().pushToast(upgraded);
        setBoot({ state: "ready" });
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
    setUnauthorizedHandler(() => setBoot({ state: "sign-in" }));
    return start();
  }, [start]);

  const ready = boot.state === "ready";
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
    void readShellStatus().catch(() => undefined);
    const preview = previewWindowRoute(window.location.hash);
    const auxiliary = Boolean(preview || launcherWindowRoute(window.location.hash));
    return followShell((event) => {
      if (auxiliary && event.type === "show_preview") return;
      if (!preview) onShellEvent(event);
      else if (event.type === "failed") useUi.getState().pushToast(event.message);
    }, auxiliary);
  }, [ready]);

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
      const preview = previewWindowRoute(window.location.hash);
      const launcherSurface = launcherWindowRoute(window.location.hash);
      if (launcherSurface) return <LauncherWindowHost surface={launcherSurface} />;
      return <><SnapshotRuntime />{preview ? <PreviewWindow {...preview} /> : <><LauncherRuntime /><Shell /></>}</>;
    }
  }
}
