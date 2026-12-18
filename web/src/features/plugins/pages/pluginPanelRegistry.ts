import type { ComponentType } from "react";
import type { PluginDescriptor } from "../../../api/types";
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

export interface PluginDetailPanelProps {
  descriptor?: PluginDescriptor | null;
}

export type PluginDetailPanelComponent = ComponentType<PluginDetailPanelProps>;

export interface CompiledPluginPanelEntry {
  readonly pluginId: string;
  readonly clientView?: string;
  readonly Component: PluginDetailPanelComponent;
}

/**
 * Static compiled registry of plugin detail panels.
 *
 * Resolution prefers a known Kernel `client_view` when present on the catalog
 * descriptor, and falls back strictly by `pluginId` when `client_view` is
 * absent or unrecognized.
 */
export const COMPILED_PLUGIN_PANELS: readonly CompiledPluginPanelEntry[] = [
  { pluginId: "streaming_voice", Component: StreamingVoicePage },
  { pluginId: "computer_use", Component: ComputerUsePage },
  { pluginId: "snap_shot", Component: SnapShotPluginPage },
  { pluginId: "browser", Component: BrowserPluginPage },
  { pluginId: "sem", clientView: "sem.overview", Component: SemPluginPage },
  { pluginId: "code_mode", Component: CodeModePluginPage },
  { pluginId: "devices", Component: DevicesPluginPage },
  { pluginId: "labs", Component: LabsPluginPage },
  { pluginId: "mcp", Component: McpPluginsPage },
  { pluginId: "connectors", Component: ConnectorsPluginsPage },
  { pluginId: "provider_plugins", Component: ProviderPluginsPage },
];

const PANELS_BY_PLUGIN_ID = new Map<string, PluginDetailPanelComponent>(
  COMPILED_PLUGIN_PANELS.map((entry) => [entry.pluginId, entry.Component]),
);

const PANELS_BY_CLIENT_VIEW = new Map<string, PluginDetailPanelComponent>(
  COMPILED_PLUGIN_PANELS.flatMap((entry) =>
    entry.clientView ? [[entry.clientView, entry.Component] as const] : [],
  ),
);

export function resolvePluginDetailPanel(
  pluginId: string,
  descriptor?: PluginDescriptor | null,
): PluginDetailPanelComponent | null {
  const clientView = descriptor?.client_view?.trim();
  if (clientView) {
    const byView = PANELS_BY_CLIENT_VIEW.get(clientView);
    if (byView) return byView;
  }
  return PANELS_BY_PLUGIN_ID.get(pluginId) ?? null;
}
