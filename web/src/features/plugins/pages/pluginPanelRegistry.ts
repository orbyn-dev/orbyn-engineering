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

export interface CompiledPanelEntry<Id extends string, Props> {
  readonly id: Id;
  readonly Component: ComponentType<Props>;
}

export type PanelResolutionSource = "id" | "fallback";

export interface PanelResolution<Props> {
  readonly Component: ComponentType<Props> | null;
  readonly source: PanelResolutionSource;
  readonly unavailableReason: string | null;
  readonly availability: string | null;
}

export interface CompiledPanelDescriptor {
  readonly availability?: string | null;
  readonly unavailable_reason?: string | null;
}

export interface CompiledPanelRegistry<Id extends string, Props> {
  readonly byId: ReadonlyMap<Id, ComponentType<Props>>;
  resolve(
    id: string,
    descriptor?: CompiledPanelDescriptor | null,
  ): PanelResolution<Props>;
  resolveById(id: string): ComponentType<Props> | null;
}

export function createCompiledPanelRegistry<Id extends string, Props>(
  entries: readonly CompiledPanelEntry<Id, Props>[],
): CompiledPanelRegistry<Id, Props> {
  const byId = new Map<Id, ComponentType<Props>>();

  for (const entry of entries) {
    if (!entry.id || entry.id.trim() !== entry.id) {
      throw new Error(`Compiled panel entry has invalid id "${entry.id}"`);
    }
    if (byId.has(entry.id)) {
      throw new Error(`Duplicate compiled panel id "${entry.id}"`);
    }
    byId.set(entry.id, entry.Component);
  }

  return {
    byId,
    resolve(id, descriptor) {
      const availability = descriptor?.availability?.trim() || null;
      const unavailableReason = descriptor?.unavailable_reason?.trim() || null;
      const byIdMatch = byId.get(id as Id) ?? null;
      if (byIdMatch) return { Component: byIdMatch, source: "id", unavailableReason, availability };
      return { Component: null, source: "fallback", unavailableReason, availability };
    },
    resolveById: (id) => byId.get(id as Id) ?? null,
  };
}

export interface CompiledPluginPanelEntry {
  readonly pluginId: string;
  readonly displayName: string;
  readonly Component: PluginDetailPanelComponent;
}

/** Static compiled registry of plugin detail panels, resolved strictly by `pluginId`. */
export const COMPILED_PLUGIN_PANELS: readonly CompiledPluginPanelEntry[] = [
  { pluginId: "streaming_voice", displayName: "Streaming Voice", Component: StreamingVoicePage },
  { pluginId: "computer_use", displayName: "Computer Use", Component: ComputerUsePage },
  { pluginId: "snap_shot", displayName: "Point and Chat", Component: SnapShotPluginPage },
  { pluginId: "browser", displayName: "Browser & Page Checks", Component: BrowserPluginPage },
  { pluginId: "sem", displayName: "Semantic Code (sem)", Component: SemPluginPage },
  { pluginId: "code_mode", displayName: "Code Mode (PTC)", Component: CodeModePluginPage },
  { pluginId: "devices", displayName: "Devices & Simulators", Component: DevicesPluginPage },
  { pluginId: "labs", displayName: "Labs", Component: LabsPluginPage },
  { pluginId: "mcp", displayName: "MCP Servers", Component: McpPluginsPage },
  { pluginId: "connectors", displayName: "Connectors", Component: ConnectorsPluginsPage },
  { pluginId: "provider_plugins", displayName: "Provider Plugins", Component: ProviderPluginsPage },
];

const COMPILED_PLUGIN_DISPLAY_NAMES = new Map<string, string>(
  COMPILED_PLUGIN_PANELS.map((entry) => [entry.pluginId, entry.displayName]),
);

const PLUGIN_PANEL_REGISTRY = createCompiledPanelRegistry<string, PluginDetailPanelProps>(
  COMPILED_PLUGIN_PANELS.map((entry) => ({
    id: entry.pluginId,
    Component: entry.Component,
  })),
);

export function resolvePluginPanel(
  pluginId: string,
  descriptor?: PluginDescriptor | null,
): PanelResolution<PluginDetailPanelProps> {
  return PLUGIN_PANEL_REGISTRY.resolve(pluginId, descriptor);
}

/** Resolve a human-readable display name for a plugin landmark without leaking raw IDs. */
export function resolvePluginDisplayName(
  pluginId: string,
  descriptor?: PluginDescriptor | null,
): string | null {
  const descriptorName = descriptor?.name?.trim();
  if (descriptorName) return descriptorName;
  const compiled = COMPILED_PLUGIN_DISPLAY_NAMES.get(pluginId);
  if (compiled) return compiled;
  if (descriptor?.source === "mcp" || pluginId.startsWith("mcp:")) return "MCP Servers";
  if (descriptor?.source === "connector" || pluginId.startsWith("connector:")) return "Connectors";
  if (
    descriptor?.source === "antigravity" ||
    descriptor?.source === "claude" ||
    pluginId.startsWith("antigravity:") ||
    pluginId.startsWith("claude:")
  ) {
    return "Provider Plugins";
  }
  return null;
}
