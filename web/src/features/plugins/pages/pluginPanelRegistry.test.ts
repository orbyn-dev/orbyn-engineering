import { afterEach, describe, expect, it } from "vitest";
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
  isPluginClientViewResolutionEnabled,
  resolvePluginDetailPanel,
  resolvePluginPanel,
  setPluginClientViewResolutionEnabledForTest,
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
  afterEach(() => setPluginClientViewResolutionEnabledForTest(true));

  it("resolves all 11 built-in, beta, and installed collection panels uniquely by pluginId and clientView", () => {
    const cases = [
      ["streaming_voice", "voice.overview", StreamingVoicePage],
      ["computer_use", "computer_use.overview", ComputerUsePage],
      ["snap_shot", "snapshot.overview", SnapShotPluginPage],
      ["browser", "browser.overview", BrowserPluginPage],
      ["sem", "sem.overview", SemPluginPage],
      ["code_mode", "code_mode.overview", CodeModePluginPage],
      ["devices", "devices.overview", DevicesPluginPage],
      ["labs", "labs.overview", LabsPluginPage],
      ["mcp", "mcp.overview", McpPluginsPage],
      ["connectors", "connectors.overview", ConnectorsPluginsPage],
      ["provider_plugins", "providers.overview", ProviderPluginsPage],
    ] as const;

    expect(COMPILED_PLUGIN_PANELS).toHaveLength(11);
    for (const [pluginId, clientView, expected] of cases) {
      expect(resolvePluginDetailPanel(pluginId, null)).toBe(expected);
      expect(resolvePluginPanel(pluginId, null)).toEqual({ Component: expected, source: "id", unavailableReason: null, availability: null });
      expect(resolvePluginPanel(`${pluginId}_alias`, makeDescriptor({ id: `${pluginId}_alias`, client_view: clientView, availability: "ready" }))).toEqual({
        Component: expected, source: "client_view", unavailableReason: null, availability: "ready",
      });
    }
  });

  it("falls back cleanly by pluginId when client_view is absent, blank, or unknown", () => {
    expect(resolvePluginDetailPanel("sem", makeDescriptor({ client_view: undefined }))).toBe(SemPluginPage);
    expect(resolvePluginDetailPanel("sem", makeDescriptor({ client_view: "   " }))).toBe(SemPluginPage);
    expect(resolvePluginPanel("sem", makeDescriptor({ client_view: "sem.future_unknown.v99", availability: "unavailable", unavailable_reason: "Helper binary missing" }))).toEqual({
      Component: SemPluginPage, source: "id", availability: "unavailable", unavailableReason: "Helper binary missing",
    });
  });

  it("returns null for unknown plugin IDs, prefixed IDs, and prototype keys", () => {
    for (const id of ["unknown_plugin", "mcp:github", "constructor", "toString"]) {
      expect(resolvePluginDetailPanel(id, null)).toBeNull();
      expect(resolvePluginPanel(id, null).source).toBe("fallback");
    }
  });

  it("supports instant rollback and startup validation", () => {
    expect(isPluginClientViewResolutionEnabled()).toBe(true);
    const desc = makeDescriptor({ id: "sem_alias", client_view: "sem.overview" });
    expect(resolvePluginDetailPanel("sem_alias", desc)).toBe(SemPluginPage);
    setPluginClientViewResolutionEnabledForTest(false);
    expect(resolvePluginDetailPanel("sem_alias", desc)).toBeNull();
    expect(resolvePluginPanel("sem", desc).source).toBe("id");

    const Dummy = () => null;
    expect(() => createCompiledPanelRegistry([{ id: "a", clientView: "a.v", Component: Dummy }, { id: "a", clientView: "b.v", Component: Dummy }])).toThrow(/Duplicate compiled panel id/);
    expect(() => createCompiledPanelRegistry([{ id: "a", clientView: "dup.v", Component: Dummy }, { id: "b", clientView: "dup.v", Component: Dummy }])).toThrow(/Duplicate compiled panel clientView/);
    for (const bad of ["", "Upper.v", ".lead", "trail.", "has space", "a".repeat(97)]) {
      expect(() => createCompiledPanelRegistry([{ id: "a", clientView: bad, Component: Dummy }])).toThrow(/Invalid clientView/);
    }
  });
});
