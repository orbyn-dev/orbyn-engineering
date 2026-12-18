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
import { resolvePluginDetailPanel } from "./pluginPanelRegistry";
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
  it("resolves all built-in, beta, and installed collection panels by pluginId", () => {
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

    for (const [pluginId, expected] of cases) {
      expect(resolvePluginDetailPanel(pluginId, null)).toBe(expected);
    }
  });

  it("resolves a panel by known client_view metadata when present", () => {
    const descriptor = makeDescriptor({
      id: "sem_alias",
      kernel_plugin_id: "orbyn.vcs.sem",
      client_view: "sem.overview",
      availability: "ready",
    });

    expect(resolvePluginDetailPanel("sem_alias", descriptor)).toBe(SemPluginPage);
  });

  it("falls back cleanly by pluginId when client_view is absent, blank, or unknown", () => {
    expect(resolvePluginDetailPanel("sem", makeDescriptor({ client_view: undefined }))).toBe(
      SemPluginPage,
    );
    expect(resolvePluginDetailPanel("sem", makeDescriptor({ client_view: "   " }))).toBe(
      SemPluginPage,
    );
    expect(
      resolvePluginDetailPanel(
        "sem",
        makeDescriptor({
          kernel_plugin_id: "orbyn.vcs.sem",
          client_view: "sem.future_unknown_view.v99",
          availability: "ready",
        }),
      ),
    ).toBe(SemPluginPage);
  });

  it("returns null for unknown plugin IDs and prefixed installed IDs without client_view", () => {
    expect(resolvePluginDetailPanel("unknown_plugin", null)).toBeNull();
    expect(resolvePluginDetailPanel("mcp:github", null)).toBeNull();
    expect(resolvePluginDetailPanel("constructor", null)).toBeNull();
  });
});
