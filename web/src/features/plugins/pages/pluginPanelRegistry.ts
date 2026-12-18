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
  readonly clientView?: string;
  readonly Component: ComponentType<Props>;
}

export type PanelResolutionSource = "client_view" | "id" | "fallback";

export interface PanelResolution<Props> {
  readonly Component: ComponentType<Props> | null;
  readonly source: PanelResolutionSource;
  readonly unavailableReason: string | null;
  readonly availability: string | null;
}

export interface CompiledPanelDescriptor {
  readonly client_view?: string | null;
  readonly availability?: string | null;
  readonly unavailable_reason?: string | null;
}

export interface CompiledPanelRegistry<Id extends string, Props> {
  readonly byId: ReadonlyMap<Id, ComponentType<Props>>;
  readonly byClientView: ReadonlyMap<string, ComponentType<Props>>;
  resolve(
    id: string,
    descriptor?: CompiledPanelDescriptor | null,
    options?: { readonly allowClientView?: boolean },
  ): PanelResolution<Props>;
  resolveById(id: string): ComponentType<Props> | null;
}

const VIEW_ID_MAX_LEN = 96;
const VIEW_ID_PATTERN = /^[a-z0-9]([a-z0-9._-]*[a-z0-9])?$/;

export function createCompiledPanelRegistry<Id extends string, Props>(
  entries: readonly CompiledPanelEntry<Id, Props>[],
): CompiledPanelRegistry<Id, Props> {
  const byId = new Map<Id, ComponentType<Props>>();
  const byClientView = new Map<string, ComponentType<Props>>();

  for (const entry of entries) {
    if (!entry.id || entry.id.trim() !== entry.id) {
      throw new Error(`Compiled panel entry has invalid id "${entry.id}"`);
    }
    if (byId.has(entry.id)) {
      throw new Error(`Duplicate compiled panel id "${entry.id}"`);
    }
    byId.set(entry.id, entry.Component);

    if (entry.clientView !== undefined) {
      if (
        entry.clientView.length === 0 ||
        entry.clientView.length > VIEW_ID_MAX_LEN ||
        !VIEW_ID_PATTERN.test(entry.clientView)
      ) {
        throw new Error(`Invalid clientView "${entry.clientView}" for panel "${entry.id}"`);
      }
      if (byClientView.has(entry.clientView)) {
        throw new Error(`Duplicate compiled panel clientView "${entry.clientView}"`);
      }
      byClientView.set(entry.clientView, entry.Component);
    }
  }

  return {
    byId,
    byClientView,
    resolve(id, descriptor, options) {
      const availability = descriptor?.availability?.trim() || null;
      const unavailableReason = descriptor?.unavailable_reason?.trim() || null;
      if (options?.allowClientView !== false) {
        const clientView = descriptor?.client_view?.trim();
        const byView = clientView ? byClientView.get(clientView) : undefined;
        if (byView) return { Component: byView, source: "client_view", unavailableReason, availability };
      }
      const byIdMatch = byId.get(id as Id) ?? null;
      if (byIdMatch) return { Component: byIdMatch, source: "id", unavailableReason, availability };
      return { Component: null, source: "fallback", unavailableReason, availability };
    },
    resolveById: (id) => byId.get(id as Id) ?? null,
  };
}

export interface CompiledPluginPanelEntry {
  readonly pluginId: string;
  readonly clientView: string;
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
  { pluginId: "streaming_voice", clientView: "voice.overview", Component: StreamingVoicePage },
  { pluginId: "computer_use", clientView: "computer_use.overview", Component: ComputerUsePage },
  { pluginId: "snap_shot", clientView: "snapshot.overview", Component: SnapShotPluginPage },
  { pluginId: "browser", clientView: "browser.overview", Component: BrowserPluginPage },
  { pluginId: "sem", clientView: "sem.overview", Component: SemPluginPage },
  { pluginId: "code_mode", clientView: "code_mode.overview", Component: CodeModePluginPage },
  { pluginId: "devices", clientView: "devices.overview", Component: DevicesPluginPage },
  { pluginId: "labs", clientView: "labs.overview", Component: LabsPluginPage },
  { pluginId: "mcp", clientView: "mcp.overview", Component: McpPluginsPage },
  { pluginId: "connectors", clientView: "connectors.overview", Component: ConnectorsPluginsPage },
  { pluginId: "provider_plugins", clientView: "providers.overview", Component: ProviderPluginsPage },
];

const PLUGIN_PANEL_REGISTRY = createCompiledPanelRegistry<string, PluginDetailPanelProps>(
  COMPILED_PLUGIN_PANELS.map((entry) => ({
    id: entry.pluginId,
    clientView: entry.clientView,
    Component: entry.Component,
  })),
);

export const LEGACY_PANEL_BY_ID: Readonly<Record<string, PluginDetailPanelComponent | undefined>> =
  Object.freeze(
    Object.assign(
      Object.create(null) as Record<string, PluginDetailPanelComponent | undefined>,
      Object.fromEntries(COMPILED_PLUGIN_PANELS.map((entry) => [entry.pluginId, entry.Component])),
    ),
  );

let pluginClientViewResolutionEnabled = true;

export function isPluginClientViewResolutionEnabled(): boolean {
  return pluginClientViewResolutionEnabled;
}

export function setPluginClientViewResolutionEnabledForTest(enabled: boolean): void {
  pluginClientViewResolutionEnabled = enabled;
}

export function resolvePluginPanel(
  pluginId: string,
  descriptor?: PluginDescriptor | null,
): PanelResolution<PluginDetailPanelProps> {
  return PLUGIN_PANEL_REGISTRY.resolve(pluginId, descriptor, {
    allowClientView: pluginClientViewResolutionEnabled,
  });
}

export function resolvePluginDetailPanel(
  pluginId: string,
  descriptor?: PluginDescriptor | null,
): PluginDetailPanelComponent | null {
  return resolvePluginPanel(pluginId, descriptor).Component;
}
