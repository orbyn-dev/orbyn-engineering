import { ArrowLeft } from "lucide-react";
import { Component, type ReactNode } from "react";
import type { PluginDescriptor } from "../../../api/types";
import { navigate, routeHref } from "../../../product/state/route";
import { LinkButton } from "../../../ui/controls";
import { usePluginsStore } from "../state/pluginsStore";
import {
  ConnectorsPluginsPage,
  McpPluginsPage,
  ProviderPluginsPage,
} from "../surfaces/InstalledPluginPages";
import {
  LEGACY_PANEL_BY_ID,
  resolvePluginPanel,
  type PanelResolutionSource,
  type PluginDetailPanelComponent,
} from "./pluginPanelRegistry";

const EMPTY_PLUGINS: PluginDescriptor[] = [];

function PluginPanelUnavailableNotice({ pluginId }: { pluginId: string }) {
  return (
    <div className="plugins-scroll">
      <div className="plugins-stack">
        <div className="plugins-banner" role="status" data-plugin-panel-fallback="unavailable">
          <span>Unable to render plugin panel for “{pluginId}”.</span>
          <LinkButton
            small
            href={routeHref({ name: "plugins" })}
            icon={<ArrowLeft size={14} aria-hidden />}
            onClick={(e) => {
              if (e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
              e.preventDefault();
              navigate({ name: "plugins" });
            }}
          >
            Back to Plugins
          </LinkButton>
        </div>
      </div>
    </div>
  );
}

class FallbackGuard extends Component<{ pluginId: string; children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError = () => ({ failed: true });
  override render() {
    return this.state.failed ? <PluginPanelUnavailableNotice pluginId={this.props.pluginId} /> : this.props.children;
  }
}

export class PluginPanelBoundary extends Component<
  { pluginId: string; descriptor: PluginDescriptor | null; source: PanelResolutionSource; children: ReactNode },
  { failed: boolean }
> {
  override state = { failed: false };
  static getDerivedStateFromError = () => ({ failed: true });
  override render() {
    if (!this.state.failed) return this.props.children;
    const Fallback: PluginDetailPanelComponent | undefined =
      this.props.source === "client_view" ? LEGACY_PANEL_BY_ID[this.props.pluginId] : undefined;
    return Fallback ? (
      <FallbackGuard pluginId={this.props.pluginId}>
        <Fallback descriptor={this.props.descriptor} />
      </FallbackGuard>
    ) : (
      <PluginPanelUnavailableNotice pluginId={this.props.pluginId} />
    );
  }
}

export function PluginDetailRouter({ pluginId }: { pluginId: string }) {
  const plugins = usePluginsStore((state) => state.overview?.plugins) ?? EMPTY_PLUGINS;
  const descriptor = plugins.find((entry) => entry.id === pluginId) ?? null;

  const resolution = resolvePluginPanel(pluginId, descriptor);
  if (resolution.Component) {
    const Panel = resolution.Component;
    return (
      <PluginPanelBoundary
        key={`${pluginId}:${resolution.source}:${descriptor?.client_view ?? ""}`}
        pluginId={pluginId}
        descriptor={descriptor}
        source={resolution.source}
      >
        <Panel descriptor={descriptor} />
      </PluginPanelBoundary>
    );
  }

  if (descriptor?.source === "mcp" || pluginId.startsWith("mcp:")) {
    return <McpPluginsPage />;
  }
  if (descriptor?.source === "connector" || pluginId.startsWith("connector:")) {
    return <ConnectorsPluginsPage />;
  }
  if (
    descriptor?.source === "antigravity" ||
    descriptor?.source === "claude" ||
    pluginId.startsWith("antigravity:") ||
    pluginId.startsWith("claude:")
  ) {
    return <ProviderPluginsPage />;
  }
  const backHref = routeHref({ name: "plugins" });
  return (
    <div className="plugins-scroll">
      <div className="plugins-stack">
        <div className="plugins-empty" role="status">
          <h1 className="plugins-title" data-page-title tabIndex={-1}>
            Plugin not found
          </h1>
          <span>No plugin with ID “{pluginId}” is registered in this workspace.</span>
          <LinkButton
            small
            href={backHref}
            icon={<ArrowLeft size={14} aria-hidden />}
            onClick={(event) => {
              if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
              event.preventDefault();
              navigate({ name: "plugins" });
            }}
          >
            Back to Plugins
          </LinkButton>
        </div>
      </div>
    </div>
  );
}
