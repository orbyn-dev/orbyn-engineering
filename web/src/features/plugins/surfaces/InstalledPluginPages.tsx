import { RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import type { PluginDescriptor } from "../../../api/types";
import { useAsync } from "../../../lib/useAsync";
import { navigate, routeHref } from "../../../product/state/route";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { ErrorState, Loading } from "../../../product/ui/states";
import { Button, LinkButton } from "../../../ui/controls";
import { StatusPill, ToggleSwitch } from "../../../ui/native";
import { useSignedInAccount } from "../../account";
import { useEngineHosts } from "../../enginehost";
import { ToolsList } from "../../tools";
import { api } from "../api";
import { usePluginsStore } from "../state/pluginsStore";
import { PluginBadge } from "../ui/PluginBadge";
import { PluginDetailChrome } from "../ui/PluginDetailChrome";

const EMPTY_PLUGINS: PluginDescriptor[] = [];

function InstalledPluginRow({ plugin }: { plugin: PluginDescriptor }) {
  const togglePlugin = usePluginsStore((state) => state.togglePlugin);
  const saving = usePluginsStore((state) => state.savingIds[plugin.id] === true);

  return (
    <div className="plugins-grant-row">
      <div className="plugins-grant-meta">
        <div className="plugin-card-title-row">
          <strong>{plugin.name}</strong>
          <PluginBadge plugin={plugin} />
        </div>
        <span>{plugin.description}</span>
      </div>
      <div className="plugins-grant-actions">
        <ToggleSwitch
          className="plugin-card-toggle"
          label={`Enable ${plugin.name}`}
          checked={plugin.enabled}
          disabled={saving}
          onChange={(next) => {
            void togglePlugin(plugin.id, next);
          }}
        />
      </div>
    </div>
  );
}

function OverviewErrorBanner({
  message,
  onRetry,
}: {
  message?: string | null;
  onRetry: () => void;
}) {
  if (!message) return null;
  return (
    <div className="plugins-banner plugins-banner-err" role="alert" data-plugins-error="detail">
      <span>{message}</span>
      <Button small onClick={onRetry}>
        Retry
      </Button>
    </div>
  );
}

function EngineToolsBlock({ engineId, engineName }: { engineId: string; engineName: string }) {
  const tools = useAsync(
    `plugins-engine-tools:${engineId}`,
    (signal) => api.engineTools(engineId, false, signal),
    { keep: true },
  );
  const [refreshing, setRefreshing] = useState(false);

  const refresh = async () => {
    setRefreshing(true);
    try {
      const fresh = await api.engineTools(engineId, true);
      tools.setData(fresh);
    } catch {
      await tools.reload();
    } finally {
      setRefreshing(false);
    }
  };

  return (
    <section className="plugins-detail-card" aria-label={`${engineName} MCP & tools`}>
      <div className="plugins-card-head">
        <h2>{engineName} tools &amp; MCP inspection</h2>
        <Button
          small
          icon={<RefreshCw size={13} aria-hidden />}
          disabled={refreshing}
          onClick={() => void refresh()}
        >
          {refreshing ? "Refreshing…" : "Refresh"}
        </Button>
      </div>
      {tools.status === "loading" ? (
        <Loading label={`Loading tools for ${engineName}`} rows={3} />
      ) : tools.status === "error" ? (
        <ErrorState
          title={`Couldn’t inspect ${engineName} tools`}
          failure={tools.error}
          onRetry={() => void refresh()}
          compact
        />
      ) : (
        <ToolsList tools={tools.data} engineName={engineName} mode="settings" />
      )}
    </section>
  );
}

export function McpPluginsPage() {
  const plugins = usePluginsStore((state) => state.overview?.plugins) ?? EMPTY_PLUGINS;
  const overviewLoaded = usePluginsStore((state) => state.overview !== null);
  const overviewLoading = usePluginsStore((state) => state.loading);
  const storeError = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview);

  const mcpPlugins = plugins.filter(
    (plugin) => plugin.source === "mcp" || plugin.id.startsWith("mcp:"),
  );
  const enginesState = useWorkspace((state) => state.engines);
  const refreshEngines = useWorkspace((state) => state.refreshEngines);

  useEffect(() => {
    if (!enginesState.data && !enginesState.loading && !enginesState.error) {
      void refreshEngines();
    }
  }, [enginesState.data, enginesState.loading, enginesState.error, refreshEngines]);

  const installedEngines = (enginesState.data ?? []).filter(
    (engine) => engine.installed && ["claude", "codex"].includes(engine.instance_of ?? engine.id),
  );

  return (
    <PluginDetailChrome
      pluginId="mcp"
      title="MCP Servers"
      description="Configured Model Context Protocol servers and per-engine tool inspections."
      badge="MCP"
    >
      <OverviewErrorBanner
        message={storeError?.message}
        onRetry={() => void loadOverview()}
      />

      <section className="plugins-detail-card" aria-label="Configured MCP servers">
        <h2>Configured MCP servers</h2>
        {!overviewLoaded && overviewLoading ? (
          <Loading label="Loading MCP servers" rows={2} />
        ) : !overviewLoaded && storeError ? null : mcpPlugins.length === 0 ? (
          <div className="plugins-empty">
            <strong>No MCP servers found</strong>
            <span>Configure an MCP server in Claude Code or Codex to manage it here.</span>
          </div>
        ) : (
          mcpPlugins.map((plugin) => <InstalledPluginRow key={plugin.id} plugin={plugin} />)
        )}
      </section>

      {enginesState.error && !enginesState.data ? (
        <div className="plugins-banner plugins-banner-err" role="alert">
          <span>{enginesState.error.message}</span>
          <Button small onClick={() => void refreshEngines()}>
            Retry
          </Button>
        </div>
      ) : (
        installedEngines.map((engine) => (
          <EngineToolsBlock key={engine.id} engineId={engine.id} engineName={engine.name} />
        ))
      )}
    </PluginDetailChrome>
  );
}

export function ConnectorsPluginsPage() {
  const plugins = usePluginsStore((state) => state.overview?.plugins) ?? EMPTY_PLUGINS;
  const overviewLoaded = usePluginsStore((state) => state.overview !== null);
  const overviewLoading = usePluginsStore((state) => state.loading);
  const storeError = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview);

  const connectors = plugins.filter(
    (plugin) => plugin.source === "connector" || plugin.id.startsWith("connector:"),
  );
  const offline = useConnection((state) => state.offline);
  const serviceDown = useConnection((state) => state.serviceDown);
  const { hosts } = useEngineHosts();
  const signedIn = useSignedInAccount();
  const providersHref = routeHref({ name: "settings", section: "providers" });

  return (
    <PluginDetailChrome
      pluginId="connectors"
      title="Connectors"
      description="External issue tracker, protocol, and provider-backed connectors."
      badge="Connector"
      headerExtra={
        <LinkButton
          small
          href={providersHref}
          onClick={(event) => {
            if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
            event.preventDefault();
            navigate({ name: "settings", section: "providers" });
          }}
        >
          Settings → Providers
        </LinkButton>
      }
    >
      <OverviewErrorBanner
        message={storeError?.message}
        onRetry={() => void loadOverview()}
      />

      <section className="plugins-detail-card" aria-label="Installed connectors">
        <h2>Installed connectors</h2>
        {!overviewLoaded && overviewLoading ? (
          <Loading label="Loading connectors" rows={2} />
        ) : !overviewLoaded && storeError ? null : connectors.length === 0 ? (
          <div className="plugins-empty">
            <strong>No connectors installed</strong>
            <span>Connect a tracker or provider under Settings → Providers.</span>
          </div>
        ) : (
          connectors.map((plugin) => <InstalledPluginRow key={plugin.id} plugin={plugin} />)
        )}
      </section>

      <section className="plugins-detail-card" aria-label="Host and account status">
        <h2>Host &amp; account status</h2>
        <div className="plugins-kv-grid">
          <div className="plugins-kv-item">
            <span>Orbyn service</span>
            <strong>{offline ? "Offline" : serviceDown ? "Unreachable" : "Connected"}</strong>
          </div>
          <div className="plugins-kv-item">
            <span>Account</span>
            <strong>
              {signedIn ? signedIn.view.session?.email ?? "Signed in" : "Local / not signed in"}
            </strong>
          </div>
          <div className="plugins-kv-item">
            <span>Engine hosts</span>
            <strong>
              {hosts === null
                ? "None reported"
                : `${hosts.filter((row) => row.state === "running").length} of ${hosts.length} running`}
            </strong>
          </div>
        </div>
        {hosts && hosts.length > 0 ? (
          <div className="plugins-form-row">
            {hosts.map((host) => (
              <StatusPill
                key={host.id}
                tone={
                  host.state === "running"
                    ? "done"
                    : host.state === "crashed"
                      ? "failed"
                      : "waiting"
                }
                label={`${host.name}: ${host.state}`}
              />
            ))}
          </div>
        ) : null}
      </section>
    </PluginDetailChrome>
  );
}

export function ProviderPluginsPage() {
  const plugins = usePluginsStore((state) => state.overview?.plugins) ?? EMPTY_PLUGINS;
  const overviewLoaded = usePluginsStore((state) => state.overview !== null);
  const overviewLoading = usePluginsStore((state) => state.loading);
  const storeError = usePluginsStore((state) => state.error);
  const loadOverview = usePluginsStore((state) => state.loadOverview);

  const providerPlugins = plugins.filter(
    (plugin) =>
      plugin.source === "antigravity" ||
      plugin.source === "claude" ||
      plugin.id.startsWith("antigravity:") ||
      plugin.id.startsWith("claude:"),
  );
  const skillsHref = routeHref({ name: "skills" });

  return (
    <PluginDetailChrome
      pluginId="provider_plugins"
      title="Provider Plugins"
      description="Antigravity and Claude plugin bundles installed in your workspace."
      badge="Installed"
      headerExtra={
        <LinkButton
          small
          href={skillsHref}
          onClick={(event) => {
            if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
            event.preventDefault();
            navigate({ name: "skills" });
          }}
        >
          Open Skills →
        </LinkButton>
      }
    >
      <OverviewErrorBanner
        message={storeError?.message}
        onRetry={() => void loadOverview()}
      />

      <section className="plugins-detail-card" aria-label="Installed provider plugins">
        <h2>Installed provider plugins</h2>
        {!overviewLoaded && overviewLoading ? (
          <Loading label="Loading provider plugins" rows={2} />
        ) : !overviewLoaded && storeError ? null : providerPlugins.length === 0 ? (
          <div className="plugins-empty">
            <strong>No provider plugins detected</strong>
            <span>Provider plugins from Antigravity or Claude appear here when installed.</span>
          </div>
        ) : (
          providerPlugins.map((plugin) => <InstalledPluginRow key={plugin.id} plugin={plugin} />)
        )}
      </section>
    </PluginDetailChrome>
  );
}
