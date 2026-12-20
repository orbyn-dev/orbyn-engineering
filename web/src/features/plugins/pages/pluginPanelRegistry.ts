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
  readonly Component: PluginDetailPanelComponent;
}

/** Static compiled registry of plugin detail panels, resolved strictly by `pluginId`. */
export const COMPILED_PLUGIN_PANELS: readonly CompiledPluginPanelEntry[] = [
  { pluginId: "streaming_voice", Component: StreamingVoicePage },
  { pluginId: "computer_use", Component: ComputerUsePage },
  { pluginId: "snap_shot", Component: SnapShotPluginPage },
  { pluginId: "browser", Component: BrowserPluginPage },
  { pluginId: "sem", Component: SemPluginPage },
  { pluginId: "code_mode", Component: CodeModePluginPage },
  { pluginId: "devices", Component: DevicesPluginPage },
  { pluginId: "labs", Component: LabsPluginPage },
  { pluginId: "mcp", Component: McpPluginsPage },
  { pluginId: "connectors", Component: ConnectorsPluginsPage },
  { pluginId: "provider_plugins", Component: ProviderPluginsPage },
];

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

export function resolvePluginDetailPanel(
  pluginId: string,
  descriptor?: PluginDescriptor | null,
): PluginDetailPanelComponent | null {
  return resolvePluginPanel(pluginId, descriptor).Component;
}
