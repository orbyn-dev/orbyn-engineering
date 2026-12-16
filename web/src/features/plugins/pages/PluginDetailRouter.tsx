import { ArrowLeft } from "lucide-react";
import type { PluginDescriptor } from "../../../api/types";
import { navigate, routeHref } from "../../../product/state/route";
import { LinkButton } from "../../../ui/controls";
import { usePluginsStore } from "../state/pluginsStore";
import {
  BrowserPluginPage,
  CodeModePluginPage,
  DevicesPluginPage,
  LabsPluginPage,
  SemPluginPage,
  SnapShotPluginPage,
} from "../surfaces/BuiltinPluginPages";
import {
  ConnectorsPluginsPage,
  McpPluginsPage,
  ProviderPluginsPage,
} from "../surfaces/InstalledPluginPages";
import { ComputerUsePage } from "./ComputerUsePage";
import { StreamingVoicePage } from "./StreamingVoicePage";

const EMPTY_PLUGINS: PluginDescriptor[] = [];

export function PluginDetailRouter({ pluginId }: { pluginId: string }) {
  const plugins = usePluginsStore((state) => state.overview?.plugins) ?? EMPTY_PLUGINS;
  const descriptor = plugins.find((entry) => entry.id === pluginId) ?? null;

  switch (pluginId) {
    case "streaming_voice":
      return <StreamingVoicePage descriptor={descriptor} />;
    case "computer_use":
      return <ComputerUsePage descriptor={descriptor} />;
    case "snap_shot":
      return <SnapShotPluginPage descriptor={descriptor} />;
    case "browser":
      return <BrowserPluginPage descriptor={descriptor} />;
    case "sem":
      return <SemPluginPage descriptor={descriptor} />;
    case "code_mode":
      return <CodeModePluginPage descriptor={descriptor} />;
    case "devices":
      return <DevicesPluginPage descriptor={descriptor} />;
    case "labs":
      return <LabsPluginPage descriptor={descriptor} />;
    case "mcp":
      return <McpPluginsPage />;
    case "connectors":
      return <ConnectorsPluginsPage />;
    case "provider_plugins":
      return <ProviderPluginsPage />;
    default: {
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
  }
}
