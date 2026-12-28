import { RefreshCw } from "lucide-react";
import { useEffect, useRef } from "react";
import type { PluginDescriptor } from "../../../api/types";
import { useAsync } from "../../../lib/useAsync";
import { navigate, redirect, routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ErrorState, Loading } from "../../../product/ui/states";
import { Button, LinkButton } from "../../../ui/controls";
import { StatusPill } from "../../../ui/native";
import { CodeModeSetting } from "../../codemode";
import { SnapshotSettingsSection, useSnapshot } from "../../snapshot";
import { api, deviceTools } from "../api";
import { usePluginsStore } from "../state/pluginsStore";
import { PluginDetailChrome, PluginErrorBanner as StoreErrorBanner } from "../ui/PluginDetailChrome";
import { BrowserProfilesPanel } from "./BrowserProfilesPanel";
import { BrowserSettingsGroup } from "./BrowserSettingsGroup";
import { SemStatusPanel } from "./SemStatusPanel";

interface SurfaceProps {
  descriptor?: PluginDescriptor | null;
}

function usePluginToggle(
  pluginId: string,
  descriptor: PluginDescriptor | null | undefined,
  fallbackEnabled: boolean,
) {
  const togglePlugin = usePluginsStore((state) => state.togglePlugin);
  const overviewLoaded = usePluginsStore((state) => state.overview !== null);
  const saving = usePluginsStore((state) => state.savingIds[pluginId] === true);
  const storeError = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview);
  const enabled = descriptor?.enabled ?? fallbackEnabled;
  return {
    enabled,
    saving: saving || !overviewLoaded,
    storeError,
    retryOverview: () => void loadOverview(),
    onToggle: (next: boolean) => {
      void togglePlugin(pluginId, next);
    },
  };
}

export function SnapShotPluginPage({ descriptor }: SurfaceProps) {
  const snapshotEnabled = useUi((state) => state.snapshotEnabled);
  const { enabled, saving, storeError, retryOverview } = usePluginToggle(
    "snap_shot",
    descriptor,
    snapshotEnabled,
  );
  const togglePlugin = usePluginsStore((state) => state.togglePlugin);
  const snapshotStatus = useSnapshot((state) => state.status);
  const snapshotState = useSnapshot((state) => state.state);
  const closeSetup = useSnapshot((state) => state.closeSetup);
  const mountedRef = useRef(true);
  const toggleReqRef = useRef(0);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);
  const desktopUnavailable =
    snapshotStatus === "hidden" || (snapshotStatus === "ready" && !snapshotState?.supported);

  const handleToggle = (next: boolean) => {
    if (desktopUnavailable) return;
    const seq = ++toggleReqRef.current;
    if (!next) {
      closeSetup();
      void togglePlugin("snap_shot", false);
      return;
    }
    void togglePlugin("snap_shot", true).then((updated) => {
      const currentPlugin = usePluginsStore.getState().overview?.plugins.find((p) => p.id === "snap_shot");
      if (!mountedRef.current || seq !== toggleReqRef.current || !updated?.enabled || !currentPlugin?.enabled) return;
      const latest = useSnapshot.getState();
      if (latest.status !== "ready" || !latest.state?.supported) return;
      latest.openSetup(latest.state.needs_setup === "accessibility" ? "accessibility" : "all");
    });
  };

  return (
    <PluginDetailChrome
      pluginId="snap_shot"
      title={descriptor?.name ?? "Point and Chat"}
      description={
        descriptor?.description ?? "Click a window or drag around an area. Your selection goes into a draft."
      }
      badge="Built-in"
      descriptor={descriptor}
      enabled={desktopUnavailable ? false : enabled}
      saving={saving || desktopUnavailable}
      onToggle={handleToggle}
      headerExtra={
        desktopUnavailable ? <StatusPill tone="idle" label="Desktop app required" /> : undefined
      }
    >
      <StoreErrorBanner message={storeError?.message} onRetry={retryOverview} />
      {desktopUnavailable ? (
        <section className="plugins-detail-card" aria-label="Desktop app required">
          <h2>Available in the Orbyn desktop app</h2>
          <p className="plugins-subtitle">
            Point and Chat desktop capture requires the Orbyn desktop app. Open this page in the desktop
            app to configure global shortcuts, region capture, and OS screen-recording permissions.
          </p>
        </section>
      ) : null}
      <SnapshotSettingsSection hideEnableRow />
    </PluginDetailChrome>
  );
}

export function BrowserPluginPage({ descriptor }: SurfaceProps) {
  const { enabled, saving, storeError, retryOverview, onToggle } = usePluginToggle(
    "browser",
    descriptor,
    true,
  );
  const computerStatus = useAsync(
    "plugins-browser-status",
    (signal) => api.computerStatus(signal),
    { keep: true },
  );
  const data = computerStatus.data;

  return (
    <PluginDetailChrome
      pluginId="browser"
      title={descriptor?.name ?? "Browser & Page Checks"}
      description={
        descriptor?.description ??
        "Governed browser profiles, CDP inspection, and page checks."
      }
      badge="Built-in"
      descriptor={descriptor}
      enabled={enabled}
      saving={saving}
      onToggle={onToggle}
    >
      <StoreErrorBanner message={storeError?.message} onRetry={retryOverview} />
      <section className="plugins-detail-card" aria-label="Browser control status">
        <div className="plugins-card-head">
          <h2>Browser &amp; CDP status</h2>
          <Button
            small
            icon={<RefreshCw size={13} aria-hidden />}
            onClick={() => computerStatus.reload()}
          >
            Refresh
          </Button>
        </div>
        {computerStatus.status === "loading" ? (
          <Loading label="Checking browser control status" rows={1} />
        ) : computerStatus.status === "error" ? (
          <ErrorState
            title="Could not check browser control status"
            failure={computerStatus.error}
            onRetry={computerStatus.reload}
            compact
          />
        ) : (
          <div className="plugins-kv-grid">
            <div className="plugins-kv-item">
              <span>Browser automation</span>
              <strong>{data?.browser_control ? "Available" : "Unavailable"}</strong>
            </div>
            <div className="plugins-kv-item">
              <span>Desktop control</span>
              <strong>{data?.desktop_control ? "Available" : "Unavailable"}</strong>
            </div>
            <div className="plugins-kv-item">
              <span>Browser path</span>
              <strong>{data?.browser_path ?? "Managed / system default"}</strong>
            </div>
          </div>
        )}
        {data?.problem ? (
          <div className="plugins-banner plugins-banner-err" role="alert">
            <span>{data.problem}</span>
          </div>
        ) : null}
      </section>

      <BrowserSettingsGroup />

      <section className="plugins-detail-card" aria-label="Browser profiles">
        <h2>Browser profiles</h2>
        <BrowserProfilesPanel />
      </section>
    </PluginDetailChrome>
  );
}

export function SemPluginPage({ descriptor }: SurfaceProps) {
  const { enabled, saving, storeError, retryOverview, onToggle } = usePluginToggle(
    "sem",
    descriptor,
    true,
  );

  return (
    <PluginDetailChrome
      pluginId="sem"
      title={descriptor?.name ?? "Semantic Code (sem)"}
      description={
        descriptor?.description ??
        "Structural code entity search, semantic diffs, and impact analysis."
      }
      badge="Built-in"
      descriptor={descriptor}
      enabled={enabled}
      saving={saving}
      onToggle={onToggle}
      headerExtra={<StatusPill tone="done" label="Local helper" />}
    >
      <StoreErrorBanner message={storeError?.message} onRetry={retryOverview} />
      <SemStatusPanel />
    </PluginDetailChrome>
  );
}

export function CodeModePluginPage({ descriptor }: SurfaceProps) {
  const { enabled, saving, storeError, retryOverview, onToggle } = usePluginToggle(
    "code_mode",
    descriptor,
    false,
  );
  const enginesState = useWorkspace((state) => state.engines);
  const refreshEngines = useWorkspace((state) => state.refreshEngines);

  useEffect(() => {
    if (!enginesState.data && !enginesState.loading && !enginesState.error) {
      void refreshEngines();
    }
  }, [enginesState.data, enginesState.loading, enginesState.error, refreshEngines]);

  const capableEngines = (enginesState.data ?? []).filter(
    (engine) => engine.installed && (engine.instance_of ?? engine.id) !== "opencode",
  );

  return (
    <PluginDetailChrome
      pluginId="code_mode"
      title={descriptor?.name ?? "Code Mode (PTC)"}
      description={
        descriptor?.description ?? "Programmatic tool calling script execution sandbox."
      }
      badge="Built-in"
      descriptor={descriptor}
      enabled={enabled}
      saving={saving}
      onToggle={onToggle}
    >
      <StoreErrorBanner message={storeError?.message} onRetry={retryOverview} />

      {enginesState.loading && !enginesState.data ? (
        <Loading label="Loading installed engines" rows={2} />
      ) : enginesState.error && !enginesState.data ? (
        <div className="plugins-banner plugins-banner-err" role="alert">
          <span>{enginesState.error.message}</span>
          <Button small onClick={() => void refreshEngines()}>
            Retry
          </Button>
        </div>
      ) : capableEngines.length === 0 ? (
        <div className="plugins-empty">
          <strong>No installed engines support Code Mode</strong>
          <span>Install a supported engine under Settings → Providers to configure Code Mode.</span>
        </div>
      ) : (
        <section className="plugins-detail-card" aria-label="Engines">
          <div>
            <h2>Engines</h2>
            <p className="plugins-subtitle">
              {enabled
                ? "Let selected engines run short sandboxed multi-tool scripts. Approvals still apply."
                : "Enable Code Mode above to configure per-engine overrides."}
            </p>
          </div>
          <div className="setting-list">
            {capableEngines.map((engine) => (
              <CodeModeSetting key={engine.id} engine={engine} variant="row" disabled={!enabled} />
            ))}
          </div>
        </section>
      )}
    </PluginDetailChrome>
  );
}

export function DevicesPluginPage({ descriptor }: SurfaceProps) {
  const { enabled, saving, storeError, retryOverview, onToggle } = usePluginToggle(
    "devices",
    descriptor,
    true,
  );
  const tools = useAsync("plugins-device-tools", (signal) => deviceTools(signal), { keep: true });

  return (
    <PluginDetailChrome
      pluginId="devices"
      title={descriptor?.name ?? "Devices & Simulators"}
      description={
        descriptor?.description ?? "iOS Simulator and Android emulator automation and previews."
      }
      badge="Built-in"
      descriptor={descriptor}
      enabled={enabled}
      saving={saving}
      onToggle={onToggle}
      headerExtra={<StatusPill tone="idle" label="Toolchain status" />}
    >
      <StoreErrorBanner message={storeError?.message} onRetry={retryOverview} />
      <section className="plugins-detail-card" aria-label="Device toolchain status">
        <div className="plugins-card-head">
          <h2>Platform &amp; agent-device toolchain</h2>
          <Button
            small
            icon={<RefreshCw size={13} aria-hidden />}
            onClick={() => tools.reload()}
          >
            Refresh
          </Button>
        </div>

        {tools.status === "loading" ? (
          <Loading label="Checking device tools" rows={3} />
        ) : tools.status === "error" ? (
          <ErrorState
            title="Couldn’t check device tools"
            failure={tools.error}
            onRetry={tools.reload}
            compact
          />
        ) : tools.data.tools.length === 0 ? (
          <div className="plugins-empty">
            <strong>No device tools reported</strong>
            <span>Check that the Orbyn service is running on a supported host.</span>
          </div>
        ) : (
          <div className="set-tbl plugins-devices-table" role="table" aria-label="Device tools">
            <div role="row" className="set-tr h">
              <span role="columnheader">Tool</span>
              <span role="columnheader">Role</span>
              <span role="columnheader">Status</span>
              <span role="columnheader">Details</span>
            </div>
            {tools.data.tools.map((row) => (
              <div key={row.id} role="row" className="set-tr">
                <span role="cell" data-label="Tool">
                  <strong>{row.name}</strong>
                </span>
                <span role="cell" className="t3" data-label="Role">
                  {row.required ? "Required" : "Optional"}
                </span>
                <span role="cell" data-label="Status">
                  <StatusPill
                    tone={
                      row.state === "ready"
                        ? "done"
                        : row.state === "failed"
                          ? "failed"
                          : "waiting"
                    }
                    label={
                      row.state === "ready"
                        ? row.version
                          ? `Ready · v${row.version}`
                          : "Ready"
                        : row.state === "failed"
                          ? "Failed"
                          : "Missing"
                    }
                  />
                </span>
                <span role="cell" className="t3" data-label="Details">
                  {row.note ?? (row.state === "ready" ? "Installed" : "Not installed")}
                </span>
              </div>
            ))}
          </div>
        )}
      </section>
    </PluginDetailChrome>
  );
}

export function LabsPluginPage({ descriptor }: SurfaceProps) {
  useEffect(() => {
    redirect({ name: "settings", section: "general" });
  }, []);

  const generalHref = routeHref({ name: "settings", section: "general" });

  return (
    <PluginDetailChrome
      pluginId="labs"
      title={descriptor?.name ?? "Labs"}
      description="Graduated options now live in Settings → General."
      badge="Retired"
      descriptor={descriptor}
    >
      <section className="plugins-detail-card" aria-label="Redirecting to General settings">
        <div className="plugins-empty">
          <strong>Redirecting to Settings → General…</strong>
          <LinkButton
            small
            href={generalHref}
            onClick={(event) => {
              if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
              event.preventDefault();
              navigate({ name: "settings", section: "general" });
            }}
          >
            Open General settings
          </LinkButton>
        </div>
      </section>
    </PluginDetailChrome>
  );
}
