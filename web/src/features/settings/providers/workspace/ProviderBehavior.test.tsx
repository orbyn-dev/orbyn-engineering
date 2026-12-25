import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { wireWrites } from "../../../../wire.test-support";
import { ProvidersSection } from "../Providers";
import { BehaviorArea } from "./areas/providerBehaviorArea";
import { api as settingsApi } from "../../api";
import * as readiness from "../../../../product/engines/readiness";
import { useModelStore } from "../../../../product/state/modelStore";

/** Account default behavior readback and writes inside Advanced; RoleDefaults and NativePolicySection are retired from provider tabs. */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("providers");
  useConnection.setState({ offline: false });
  useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "Orbyn App" }, { id: "p-two", name: "Second" }] as never, error: null, loading: false } });
  await useWorkspace.getState().refreshEngines();
});
afterEach(() => {
  useConnection.setState({ offline: false });
});

const openProvider = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  const table = await screen.findByRole("table", { name: "Providers" });
  await user.click(within(table).getByRole("button", { name: `Open ${name}` }));
  return screen.findByRole("heading", { level: 2, name });
};
const openTab = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  await user.click(await screen.findByRole("tab", { name: name === "Behavior" ? "Advanced" : name }));
  return screen.findByRole("tabpanel");
};
const writes = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query"));

describe("behavior readback and account defaults", () => {
  it("provider-behavior: requested comes from the saved account default, sent/confirmed from the last actual turn; save and clear write the service", async () => {
    mock.reset("providers-behavior");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "DeepSeek Harness");
    await openTab(user, "Behavior");
    await user.click(await screen.findByText("Resolution details", { selector: "summary" }));
    const table = await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    const row = (label: string) => within(table).getByText(label, { selector: "b" }).closest("tr") as HTMLElement;
    await waitFor(() => expect(within(row("Reasoning effort")).getAllByText("High").length).toBeGreaterThan(0));
    expect(within(row("Reasoning effort")).getByText("effort=high")).toBeVisible();
    expect(within(row("Model")).getAllByText("deepseek-chat").length).toBeGreaterThan(0);
    expect(within(row("Model")).getByText("model=deepseek-chat")).toBeVisible();
    // The account default layer is applied and the harness default is not.
    const layers = screen.getByRole("table", { name: "Selection layers" });
    const layerRow = (name: string) => within(layers).getByText(name, { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(layerRow("Account default")).getByText("Applied")).toBeVisible();
    expect(within(layerRow("Harness default")).getByText("Not applied")).toBeVisible();
    expect(screen.getByText(/Requested is the saved Orbyn-only account default/)).toBeVisible();

    // Change effort and save: PUT carries model, effort, options and the generation the view was read at.
    await user.selectOptions(screen.getByRole("combobox", { name: "Account default reasoning effort" }), "low");
    await user.click(screen.getByRole("button", { name: "Save account default" }));
    await waitFor(() => expect(screen.getByText("Account default updated")).toBeVisible());
    const saved = writes().find((call) => call.method === "PUT" && call.path === "/api/engines/deepseek/behavior");
    expect(saved?.body).toMatchObject({ model: "deepseek-chat", effort: "low", options: {} });
    expect((saved?.body as { expected_generation?: string }).expected_generation).toMatch(/^sha256:/);
    await waitFor(() => expect(within(row("Reasoning effort")).getByText("Low")).toBeVisible());

    // Clear returns the connection to the harness default.
    await user.click(screen.getByRole("button", { name: "Clear account default" }));
    await waitFor(() => expect(screen.getByText("Account default cleared; the harness default applies again.")).toBeVisible());
    expect(writes().some((call) => call.method === "DELETE" && call.path === "/api/engines/deepseek/behavior")).toBe(true);
    await waitFor(() => expect(within(layerRow("Harness default")).getByText("Applied")).toBeVisible());
    expect(within(layerRow("Account default")).getByText("Not applied")).toBeVisible();
    expect(screen.getByText("No Orbyn-only account default is saved; the harness default applies.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Clear account default" })).toBeDisabled();
  });

  it("provider-behavior-stale: a 409 model_generation_stale is shown and writes nothing; a second save after re-read succeeds", async () => {
    mock.reset("providers-behavior-stale");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "DeepSeek Harness");
    await openTab(user, "Behavior");
    await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    await user.selectOptions(await screen.findByRole("combobox", { name: "Account default reasoning effort" }), "low");
    await user.click(screen.getByRole("button", { name: "Save account default" }));
    expect(await screen.findByText(/The saved model choice changed since it was read/)).toBeVisible();
    expect(screen.getByText(/The new view is shown; review it and save again/)).toBeVisible();
    const first = writes().filter((call) => call.method === "PUT" && call.path === "/api/engines/deepseek/behavior");
    expect(first).toHaveLength(1);
    // The view is re-read; saving again sends the fresh generation and succeeds.
    await user.click(screen.getByRole("button", { name: "Save account default" }));
    await waitFor(() => expect(screen.getByText("Account default updated")).toBeVisible());
    expect(writes().filter((call) => call.method === "PUT" && call.path === "/api/engines/deepseek/behavior")).toHaveLength(2);
  });

  it("provider-behavior: a saved Max no longer offered is preserved, a replacement can be saved, and the warning clears", async () => {
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Pi");
    await openTab(user, "Behavior");
    expect(await screen.findByText("Saved choice Max isn’t offered for example/atlas-coder-2")).toBeVisible();
    await user.click(screen.getByText("Resolution details", { selector: "summary" }));
    const table = await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    const effort = within(table).getByText("Thinking", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(effort).getByText("Max (not offered)")).toBeVisible();
    expect(within(effort).getByText("Not sent — replacement requested")).toBeVisible();
    // The editor lists the current model's own offered thinking values, not the engine-wide matrix.
    const effortSelect = screen.getByRole("combobox", { name: "Account default thinking" });
    expect(within(effortSelect).getByRole("option", { name: "High" })).toBeInTheDocument();
    expect(within(effortSelect).queryByRole("option", { name: "Max" })).toBeNull();
    await user.selectOptions(effortSelect, "low");
    await user.click(screen.getByRole("button", { name: "Save account default" }));
    await waitFor(() => expect(screen.getByText("Account default updated")).toBeVisible());
    const put = writes().find((call) => call.method === "PUT" && call.path === "/api/engines/pi/behavior");
    expect(put?.body).toMatchObject({ model: "example/atlas-coder-2", effort: "low", options: {} });
    await waitFor(() => expect(screen.queryByText(/Saved choice Max isn’t offered/)).toBeNull());
    expect(within(table).getByText("Low")).toBeVisible();
  });

  it("provider-behavior: an unsupported option from the service is shown and nothing is claimed as saved", async () => {
    mock.reset("providers-behavior");
    await useWorkspace.getState().refreshEngines();
    mock.fail("/api/engines/deepseek/behavior", 1, 422, "unsupported_option", "deepseek-chat does not offer max for Reasoning effort. It offers: off, low, medium, high.", "PUT");
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "DeepSeek Harness");
    await openTab(user, "Behavior");
    await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    await user.click(screen.getByRole("button", { name: "Save account default" }));
    expect(await screen.findByText(/deepseek-chat does not offer max for Reasoning effort/)).toBeVisible();
    expect(screen.queryByText("Account default updated")).toBeNull();
  });

  it("does not render retired RoleDefaults or NativePolicySection inside the provider Advanced tab", async () => {
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Claude Code");
    await openTab(user, "Advanced");
    await screen.findByRole("heading", { name: "Account default" });
    expect(screen.queryByRole("table", { name: "Project role defaults" })).toBeNull();
    expect(screen.queryByRole("heading", { name: "Permissions & MCP" })).toBeNull();
  });

  it("shows Warm the next turn in Claude Code's Advanced tab only and saves warm_next_turn", async () => {
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);

    await openProvider(user, "Claude Code");
    await openTab(user, "Advanced");
    const toggle = await screen.findByRole("switch", { name: "Warm the next turn" });
    expect(toggle).toBeVisible();
    await user.click(toggle);
    await waitFor(() =>
      expect(writes()).toContainEqual(
        expect.objectContaining({
          method: "PUT",
          path: "/api/settings/preferences",
          body: expect.objectContaining({ edits: { warm_next_turn: { op: "set", value: true } } }),
        }),
      ),
    );

    await user.click(screen.getByRole("button", { name: "All providers" }));
    await openProvider(user, "Codex");
    await openTab(user, "Advanced");
    await screen.findByRole("heading", { name: "Account default" });
    expect(screen.queryByRole("switch", { name: "Warm the next turn" })).toBeNull();
  });

  it("Pi BehaviorArea prefers selected instance base_url over base engine endpoint_origin and reads thinking exclusions from effectiveMatrix", async () => {
    const basePi = {
      id: "pi",
      name: "Pi",
      available: true,
      endpoint_origin: "https://base.pi.example",
      account: null,
      instance_of: null,
    } as never;
    const altPi = {
      id: "pi-alt",
      name: "Pi Alt",
      available: true,
      endpoint_origin: "https://alt.pi.example",
      account: "alt",
      instance_of: "pi",
    } as never;
    const altInstance = {
      id: "pi-alt",
      engine: "pi",
      name: "Pi Alt",
      base_url: "https://custom.alt.example",
      server_url: null,
    } as never;
    const baseMatrix = {
      engine: "pi",
      family: "pi",
      reasoning: { values: [{ id: "low", label: "Low" }, { id: "high", label: "High" }] },
      controls: [],
    } as never;
    const altMatrix = {
      engine: "pi-alt",
      family: "pi",
      reasoning: { values: [{ id: "low", label: "Low" }, { id: "xhigh", label: "Extra high" }] },
      controls: [],
    } as never;
    const prevModels = useModelStore.getState().byEngine;
    useModelStore.setState((state) => ({
      ...state,
      byEngine: {
        ...state.byEngine,
        "pi-alt": {
          engine: "pi-alt",
          checked_at: "2026-12-01T00:00:00Z",
          source: "engine",
          models: [
            {
              id: "acme/pi-model",
              label: "acme/pi-model",
              options: [{ id: "effort", label: "Reasoning effort", values: [{ id: "low", label: "Low" }] }],
            },
          ],
        } as never,
      },
    }));
    const behaviorSpy = vi.spyOn(settingsApi, "providerBehavior").mockResolvedValue({
      engine: "pi",
      account: "pi-alt",
      model: "acme/pi-model",
      options: [],
      selection: { schema_version: 1, provider: "pi", model: "acme/pi-model", options: {} },
      generation: "g1",
      layers: [],
      readback: "none",
      applies: "next_turn",
    } as never);
    const capSpy = vi.spyOn(readiness, "useEngineCapabilities").mockImplementation((id) => ({
      entry: id === "pi-alt" ? altMatrix : baseMatrix,
      loading: false,
      error: null,
    }));
    let mounted: ReturnType<typeof render> | null = null;
    try {
      mounted = render(
        <BehaviorArea
          engine={basePi}
          engines={[basePi, altPi]}
          instances={[altInstance]}
          matrix={baseMatrix}
          record={null}
          onOpenModels={() => undefined}
          onRefreshModels={() => undefined}
        />,
      );
      await screen.findByText("https://custom.alt.example");
      expect(screen.queryByText("https://base.pi.example")).toBeNull();
      const table = screen.getByRole("table", { name: "Thinking values per model" });
      expect((await within(table).findAllByText("Extra high excluded")).length).toBeGreaterThan(0);
      expect(within(table).queryByText("High excluded")).toBeNull();
    } finally {
      mounted?.unmount();
      useModelStore.setState({ byEngine: prevModels });
      behaviorSpy.mockRestore();
      capSpy.mockRestore();
    }
  });
});
