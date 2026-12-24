import { ArrowLeft } from "lucide-react";
import { Component, type ReactNode } from "react";
import type { PluginDescriptor } from "../../../api/types";
import { navigate, routeHref } from "../../../product/state/route";
import { NarrowBack } from "../../../product/ui/states";
import { LinkButton } from "../../../ui/controls";
import { usePluginsStore } from "../state/pluginsStore";
import {
  ConnectorsPluginsPage,
  McpPluginsPage,
  ProviderPluginsPage,
} from "../surfaces/InstalledPluginPages";
import {
  resolvePluginPanel,
} from "./pluginPanelRegistry";

const EMPTY_PLUGINS: PluginDescriptor[] = [];

function PluginPanelUnavailableNotice({ pluginId }: { pluginId: string }) {
  const backHref = routeHref({ name: "plugins" });
  return (
    <>
      <header className="plugins-detail-head">
        <div className="plugins-crumb-bar">
          <NarrowBack to={{ name: "plugins" }} />
          <nav className="plugins-crumbs" aria-label="Breadcrumb">
            <a
              href={backHref}
              onClick={(event) => {
                if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                event.preventDefault();
                navigate({ name: "plugins" });
              }}
            >
              Plugins
            </a>
            <span aria-hidden>/</span>
            <span aria-current="page">Unavailable</span>
          </nav>
        </div>
        <div className="plugins-detail-title-row">
          <div className="plugins-detail-title-left">
            <div className="plugins-title-block">
              <h1 data-page-title tabIndex={-1}>
                Plugin unavailable
              </h1>
            </div>
          </div>
        </div>
      </header>
      <div className="plugins-scroll">
        <div className="plugins-stack">
          <div className="plugins-banner" role="status" data-plugin-panel-fallback="unavailable">
            <span>Unable to render plugin panel for “{pluginId}”.</span>
            <LinkButton
              small
              href={backHref}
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
    </>
  );
}

export class PluginPanelBoundary extends Component<
  { pluginId: string; children: ReactNode },
  { failed: boolean }
> {
  override state = { failed: false };
  static getDerivedStateFromError = () => ({ failed: true });
  override render() {
    if (!this.state.failed) return this.props.children;
    return <PluginPanelUnavailableNotice pluginId={this.props.pluginId} />;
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
        key={pluginId}
        pluginId={pluginId}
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
    <>
      <header className="plugins-detail-head">
        <div className="plugins-crumb-bar">
          <NarrowBack to={{ name: "plugins" }} />
          <nav className="plugins-crumbs" aria-label="Breadcrumb">
            <a
              href={backHref}
              onClick={(event) => {
                if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
                event.preventDefault();
                navigate({ name: "plugins" });
              }}
            >
              Plugins
            </a>
            <span aria-hidden>/</span>
            <span aria-current="page">Not found</span>
          </nav>
        </div>
        <div className="plugins-detail-title-row">
          <div className="plugins-detail-title-left">
            <div className="plugins-title-block">
              <h1 data-page-title tabIndex={-1}>
                Plugin not found
              </h1>
            </div>
          </div>
        </div>
      </header>
      <div className="plugins-scroll">
        <div className="plugins-stack">
          <div className="plugins-empty" role="status">
            <strong>Unknown plugin</strong>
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
    </>
  );
}
