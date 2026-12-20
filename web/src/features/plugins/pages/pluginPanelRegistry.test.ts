import { describe, expect, it } from "vitest";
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
import {
  COMPILED_PLUGIN_PANELS,
  createCompiledPanelRegistry,
  resolvePluginDetailPanel,
  resolvePluginPanel,
} from "./pluginPanelRegistry";
import { StreamingVoicePage } from "./StreamingVoicePage";

function makeDescriptor(overrides: Partial<PluginDescriptor>): PluginDescriptor {
  return {
    id: "sem",
    name: "Semantic Code (sem)",
    description: "Structural code entity search, semantic diffs, and impact analysis.",
    group: "builtin",
    beta: false,
    enabled: true,
    always_enableable: true,
    configurable: true,
    source: "builtin",
    status_badge: "Built-in",
    settings_route: "#/plugins/sem",
    ...overrides,
  };
}

describe("pluginPanelRegistry", () => {
  it("resolves all 11 built-in, beta, and installed collection panels uniquely by pluginId", () => {
    const cases = [
      ["streaming_voice", StreamingVoicePage],
      ["computer_use", ComputerUsePage],
      ["snap_shot", SnapShotPluginPage],
      ["browser", BrowserPluginPage],
      ["sem", SemPluginPage],
      ["code_mode", CodeModePluginPage],
      ["devices", DevicesPluginPage],
      ["labs", LabsPluginPage],
      ["mcp", McpPluginsPage],
      ["connectors", ConnectorsPluginsPage],
      ["provider_plugins", ProviderPluginsPage],
    ] as const;

    expect(COMPILED_PLUGIN_PANELS).toHaveLength(11);
    for (const [pluginId, expected] of cases) {
      expect(resolvePluginDetailPanel(pluginId, null)).toBe(expected);
      expect(resolvePluginPanel(pluginId, null)).toEqual({ Component: expected, source: "id", unavailableReason: null, availability: null });
    }
  });

  it("returns trimmed availability metadata by pluginId and drops blank values", () => {
    expect(resolvePluginPanel("sem", makeDescriptor({ availability: "unavailable", unavailable_reason: "Helper binary missing" }))).toEqual({
      Component: SemPluginPage, source: "id", availability: "unavailable", unavailableReason: "Helper binary missing",
    });
    expect(resolvePluginPanel("sem", makeDescriptor({ availability: "  ", unavailable_reason: "  " }))).toEqual({
      Component: SemPluginPage, source: "id", availability: null, unavailableReason: null,
    });
  });

  it("returns null for unknown plugin IDs, prefixed IDs, and prototype keys", () => {
    for (const id of ["unknown_plugin", "sem_alias", "mcp:github", "constructor", "toString"]) {
      expect(resolvePluginDetailPanel(id, null)).toBeNull();
      expect(resolvePluginPanel(id, null).source).toBe("fallback");
    }
  });

  it("validates compiled panel ids at startup", () => {
    const Dummy = () => null;
    expect(() => createCompiledPanelRegistry([{ id: "a", Component: Dummy }, { id: "a", Component: Dummy }])).toThrow(/Duplicate compiled panel id/);
    for (const bad of ["", " lead", "trail "]) {
      expect(() => createCompiledPanelRegistry([{ id: bad, Component: Dummy }])).toThrow(/invalid id/);
    }
  });
});
