import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useWorkspace } from "../../../../product/state/workspace";
import { ProvidersSection } from "../Providers";
import { BehaviorArea } from "./areas/providerBehaviorArea";
import { resolveModelSwitchDraft, type BehaviorRow } from "./areas/providerBehaviorModel";
import { clearProviderDrafts } from "./state/providerDrafts";
import { ApiFailure, api as settingsApi } from "../../api";
import * as readiness from "../../../../product/engines/readiness";
import { useModelStore } from "../../../../product/state/modelStore";
import { installProvidersMockLifecycle, mutationWrites as writes, openProvider, openWorkspaceTab as openTab } from "./tests/test-support";

/** Account default behavior readback and writes inside Advanced; RoleDefaults and NativePolicySection are retired from provider tabs. */
const mock = installProvidersMockLifecycle({
  onBeforeRefresh: () => {
    useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "Orbyn App" }, { id: "p-two", name: "Second" }] as never, error: null, loading: false } });
  },
});
afterEach(() => clearProviderDrafts());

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
    const saveBtn = screen.getByRole("button", { name: "Save account default" });
    expect(saveBtn).toHaveFocus();
    const first = writes().filter((call) => call.method === "PUT" && call.path === "/api/engines/deepseek/behavior");
    expect(first).toHaveLength(1);
    // The view is re-read; saving again sends the fresh generation and succeeds, keeping focus on Save.
    await user.click(saveBtn);
    await waitFor(() => expect(screen.getByText("Account default updated")).toBeVisible());
    expect(saveBtn).toHaveFocus();
    expect(writes().filter((call) => call.method === "PUT" && call.path === "/api/engines/deepseek/behavior")).toHaveLength(2);
  });

  it("UX-547: does not steal focus if the user moves elsewhere during an in-flight Save account default", async () => {
    mock.reset("providers-behavior");
    await useWorkspace.getState().refreshEngines();
    let finishSave: (() => void) | null = null;
    const saveSpy = vi.spyOn(settingsApi, "setProviderBehavior").mockImplementation(() => new Promise((resolve) => { finishSave = () => resolve({} as never); }));
    try {
      const user = userEvent.setup();
      render(<><button type="button">Outside</button><ProvidersSection /></>);
      await openProvider(user, "DeepSeek Harness");
      await openTab(user, "Behavior");
      await user.click(await screen.findByRole("button", { name: "Save account default" }));
      await waitFor(() => expect(finishSave).not.toBeNull());
      const outside = screen.getByRole("button", { name: "Outside" });
      outside.focus();
      finishSave!();
      await waitFor(() => expect(screen.getByText("Account default updated")).toBeVisible());
      expect(outside).toHaveFocus();
    } finally { saveSpy.mockRestore(); }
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

  it("reports post-save and stale-generation refresh failures instead of swallowing them", async () => {
    const engine = { id: "codex", name: "Codex", tier: "native", installed: true, auth: "logged_in", capabilities: {} } as never;
    const initialView = {
      engine: "codex",
      model: "gpt-6-astra",
      options: [{ id: "model", label: "Model", offered: ["gpt-6-astra"], requested: "gpt-6-astra" }],
      selection: { schema_version: 1, provider: "codex", model: "gpt-6-astra", options: {} },
      generation: "g1",
      layers: [],
      readback: "none",
      applies: "next_turn",
    };
    const behaviorSpy = vi.spyOn(settingsApi, "providerBehavior")
      .mockResolvedValueOnce(initialView as never)
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Behavior refresh offline.", 503))
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Stale refresh offline.", 503));
    const saveSpy = vi.spyOn(settingsApi, "setProviderBehavior")
      .mockResolvedValueOnce({} as never)
      .mockRejectedValueOnce(new ApiFailure("model_generation_stale", "stale", 409));
    try {
      const user = userEvent.setup();
      render(
        <BehaviorArea
          engine={engine}
          engines={[engine]}
          instances={[]}
          matrix={null}
          record={null}
          onOpenModels={() => undefined}
          onRefreshModels={() => undefined}
        />,
      );
      const saveBtn = await screen.findByRole("button", { name: "Save account default" });
      await user.click(saveBtn);
      expect(await screen.findByText("Account default updated")).toBeVisible();
      expect(screen.queryByText("Account default wasn’t saved")).toBeNull();
      expect(await screen.findByText("Couldn’t refresh behavior view")).toBeVisible();
      expect(screen.getByText("Behavior refresh offline.")).toBeVisible();

      await user.click(saveBtn);
      expect(await screen.findByText("Account default wasn’t saved")).toBeVisible();
      expect(screen.getByText(/refreshing the latest view failed/i)).toBeVisible();
      expect(screen.queryByText(/The new view is shown/)).toBeNull();

      // Clicking Retry after a stale-generation refresh failure clears both the refresh warning and the stale-refresh error.
      behaviorSpy.mockResolvedValueOnce({ ...initialView, generation: "g2" } as never);
      await user.click(screen.getByRole("button", { name: "Retry" }));
      await waitFor(() => expect(screen.queryByText("Couldn’t refresh behavior view")).toBeNull());
      expect(screen.queryByText(/refreshing the latest view failed/i)).toBeNull();
    } finally {
      behaviorSpy.mockRestore();
      saveSpy.mockRestore();
    }
  });

  it("ignores a late reloadView failure from account A after switching to account B", async () => {
    const accountA = { id: "codex", name: "Codex A", tier: "native", installed: true, auth: "logged_in", account: "a@example.com", capabilities: {} } as never;
    const accountB = { id: "codex-b", name: "Codex B", tier: "native", installed: true, auth: "logged_in", account: "b@example.com", instance_of: "codex", capabilities: {} } as never;
    const viewFor = (model: string, account?: string) => ({
      engine: "codex",
      ...(account ? { account } : {}),
      model,
      options: [{ id: "model", label: "Model", offered: [model], requested: model }],
      selection: { schema_version: 1, provider: "codex", model, options: {} },
      generation: "g1",
      layers: [],
      readback: "none",
      applies: "next_turn",
    }) as never;

    const deferredA: { reject: ((reason?: unknown) => void) | null } = { reject: null };
    let reloadASignal: AbortSignal | undefined;
    let accountACalls = 0;
    const behaviorSpy = vi.spyOn(settingsApi, "providerBehavior").mockImplementation((_engineId, query, signal) => {
      if (query?.account === "codex-b") return Promise.resolve(viewFor("gpt-6-b", "codex-b"));
      accountACalls += 1;
      if (accountACalls === 1) return Promise.resolve(viewFor("gpt-6-a"));
      reloadASignal = signal;
      return new Promise((_, reject) => {
        deferredA.reject = reject;
      });
    });
    const saveSpy = vi.spyOn(settingsApi, "setProviderBehavior").mockResolvedValueOnce({} as never);
    try {
      const user = userEvent.setup();
      render(
        <BehaviorArea
          engine={accountA}
          engines={[accountA, accountB]}
          instances={[]}
          matrix={null}
          record={null}
          onOpenModels={() => undefined}
          onRefreshModels={() => undefined}
        />,
      );
      const saveBtn = await screen.findByRole("button", { name: "Save account default" });
      await user.click(saveBtn);
      await waitFor(() => expect(deferredA.reject).not.toBeNull());

      // Switch to Account B while Account A's post-save reloadView is still pending.
      await user.click(screen.getByRole("button", { name: "Codex B" }));
      await waitFor(() => expect(screen.getByRole("button", { name: "Codex B" })).toHaveAttribute("aria-pressed", "true"));
      expect(reloadASignal?.aborted).toBe(true);

      // Even if Account A's underlying promise rejects late, Account B must not show A's refreshError.
      deferredA.reject?.(new ApiFailure("unavailable", "Account A reload exploded.", 503));
      await Promise.resolve();
      await Promise.resolve();
      await waitFor(() => expect(screen.getByRole("combobox", { name: "Account default model" })).toHaveValue("gpt-6-b"));
      expect(screen.queryByText("Couldn’t refresh behavior view")).toBeNull();
      expect(screen.queryByText("Account A reload exploded.")).toBeNull();
    } finally {
      behaviorSpy.mockRestore();
      saveSpy.mockRestore();
    }
  });

  it("UX-530: preserves compatible options and restores per-model unsaved effort, service tier, and OpenCode variant when switching back", async () => {
    const mkEngine = (id: string, name: string) => ({ id, name, tier: "native", installed: true, auth: "logged_in", capabilities: {} }) as never;
    const mkOpt = (id: string, label: string, ids: string[]) => ({ id, label, values: ids.map((v) => ({ id: v, label: v[0]!.toUpperCase() + v.slice(1) })) });
    const mkView = (engine: string, model: string, options: unknown[], generation: string) => ({
      engine, model, options, selection: { schema_version: 1, provider: engine, model, options: {} }, generation, layers: [], readback: "none", applies: "next_turn",
    }) as never;
    const claude = mkEngine("claude", "Claude Code");
    const opencode = mkEngine("opencode", "OpenCode");
    const claudeMatrix = {
      engine: "claude", family: "claude", controls: [],
      reasoning: { kind: "enumeration", option_id: "effort", label: "Reasoning effort", values: [{ id: "low", label: "Low" }, { id: "high", label: "High" }] },
      service_tier: { values: [{ id: "flex", label: "Flex" }, { id: "priority", label: "Priority" }] },
    } as never;
    const opencodeMatrix = {
      engine: "opencode", family: "opencode", controls: [],
      reasoning: { kind: "named_variant", option_id: "effort", label: "Variant", values: [] },
    } as never;
    const prevModels = useModelStore.getState().byEngine;
    useModelStore.setState((state) => ({
      ...state,
      byEngine: {
        ...state.byEngine,
        claude: {
          engine: "claude", checked_at: "2026-12-01T00:00:00Z", source: "engine",
          models: [
            { id: "claude-opus-4", label: "Claude Opus 4", options: [mkOpt("effort", "Reasoning effort", ["low", "high"]), mkOpt("service_tier", "Service tier", ["flex", "priority"])] },
            { id: "claude-haiku-4", label: "Claude Haiku 4", options: [mkOpt("effort", "Reasoning effort", ["low"]), mkOpt("service_tier", "Service tier", ["priority"])] },
            { id: "claude-sonnet-4", label: "Claude Sonnet 4", options: [mkOpt("effort", "Reasoning effort", ["low", "high"]), mkOpt("service_tier", "Service tier", ["flex", "priority"])] },
          ],
        } as never,
        opencode: {
          engine: "opencode", checked_at: "2026-12-01T00:00:00Z", source: "engine",
          models: [
            { id: "atlas-coder-2", label: "Atlas Coder 2", options: [mkOpt("effort", "Variant", ["balanced", "deep"])] },
            { id: "atlas-fast-1", label: "Atlas Fast 1", options: [mkOpt("effort", "Variant", ["fast"])] },
          ],
        } as never,
      },
    }));
    const behaviorSpy = vi.spyOn(settingsApi, "providerBehavior").mockImplementation((id) => Promise.resolve(id === "opencode"
      ? mkView("opencode", "atlas-coder-2", [
        { id: "model", label: "Model", offered: ["atlas-coder-2", "atlas-fast-1"], requested: "atlas-coder-2" },
        { id: "effort", label: "Variant", offered: ["balanced", "deep"] },
      ], "g-oc")
      : mkView("claude", "claude-opus-4", [
        { id: "model", label: "Model", offered: ["claude-opus-4", "claude-haiku-4", "claude-sonnet-4"], requested: "claude-opus-4" },
        { id: "effort", label: "Reasoning effort", offered: ["low", "high"] },
        { id: "service_tier", label: "Service tier", offered: ["flex", "priority"] },
      ], "g-cl")));
    const capSpy = vi.spyOn(readiness, "useEngineCapabilities").mockImplementation((id) => ({ entry: id === "opencode" ? opencodeMatrix : claudeMatrix, loading: false, error: null }));

    let mounted: ReturnType<typeof render> | null = null;
    try {
      const user = userEvent.setup();
      mounted = render(<BehaviorArea engine={claude} engines={[claude]} instances={[]} matrix={claudeMatrix} record={null} onOpenModels={() => undefined} onRefreshModels={() => undefined} />);
      const modelSelect = await screen.findByRole("combobox", { name: "Account default model" });
      const effortSelect = screen.getByRole("combobox", { name: "Account default reasoning effort" });
      const tierSelect = screen.getByRole("combobox", { name: "Account default service tier" });
      await user.selectOptions(effortSelect, "high");
      await user.selectOptions(tierSelect, "flex");

      await user.selectOptions(modelSelect, "claude-haiku-4");
      expect(effortSelect).toHaveValue("default");
      expect(tierSelect).toHaveValue("default");
      // Unmount/remount keeps per-model unsaved choices via BehaviorDraft.byModel.
      mounted.unmount();
      mounted = render(<BehaviorArea engine={claude} engines={[claude]} instances={[]} matrix={claudeMatrix} record={null} onOpenModels={() => undefined} onRefreshModels={() => undefined} />);
      const modelRemount = await screen.findByRole("combobox", { name: "Account default model" });
      const effortRemount = screen.getByRole("combobox", { name: "Account default reasoning effort" });
      const tierRemount = screen.getByRole("combobox", { name: "Account default service tier" });
      await user.selectOptions(modelRemount, "claude-opus-4");
      expect(effortRemount).toHaveValue("high");
      expect(tierRemount).toHaveValue("flex");

      await user.selectOptions(modelRemount, "claude-sonnet-4");
      expect(effortRemount).toHaveValue("high");
      expect(tierRemount).toHaveValue("flex");
      await user.selectOptions(effortRemount, "low");
      await user.selectOptions(modelRemount, "claude-opus-4");
      expect(effortRemount).toHaveValue("high");
      await user.selectOptions(modelRemount, "claude-sonnet-4");
      expect(effortRemount).toHaveValue("low");
      mounted.unmount();

      mounted = render(<BehaviorArea engine={opencode} engines={[opencode]} instances={[]} matrix={opencodeMatrix} record={null} onOpenModels={() => undefined} onRefreshModels={() => undefined} />);
      const ocModel = await screen.findByRole("combobox", { name: "Account default model" });
      const ocVariant = screen.getByRole("combobox", { name: "Account default variant" });
      await user.selectOptions(ocVariant, "balanced");
      await user.selectOptions(ocModel, "atlas-fast-1");
      expect(ocVariant).toHaveValue("default");
      await user.selectOptions(ocModel, "atlas-coder-2");
      expect(ocVariant).toHaveValue("balanced");
    } finally {
      mounted?.unmount();
      useModelStore.setState({ byEngine: prevModels });
      behaviorSpy.mockRestore();
      capSpy.mockRestore();
    }
  });

  it("UX-530: isolates per-account drafts, clears byModel on save/clear, and never restores invalidSaved effort", async () => {
    const accountA = { id: "claude", name: "Claude A", tier: "native", installed: true, auth: "logged_in", account: "a@example.com", capabilities: {} } as never;
    const accountB = { id: "claude-b", name: "Claude B", tier: "native", installed: true, auth: "logged_in", account: "b@example.com", instance_of: "claude", capabilities: {} } as never;
    const claudeMatrix = { engine: "claude", family: "claude", controls: [], reasoning: { kind: "enumeration", option_id: "effort", label: "Reasoning effort", values: [{ id: "low", label: "Low" }, { id: "high", label: "High" }] } } as never;
    const sharedModels = {
      checked_at: "2026-12-01T00:00:00Z", source: "engine",
      models: [
        { id: "model-a", label: "Model A", options: [{ id: "effort", label: "Reasoning effort", values: [{ id: "low", label: "Low" }, { id: "high", label: "High" }] }] },
        { id: "model-b", label: "Model B", options: [{ id: "effort", label: "Reasoning effort", values: [{ id: "low", label: "Low" }] }] },
      ],
    };
    const prevModels = useModelStore.getState().byEngine;
    useModelStore.setState((state) => ({
      ...state,
      byEngine: { ...state.byEngine, claude: { engine: "claude", ...sharedModels } as never, "claude-b": { engine: "claude-b", ...sharedModels } as never },
    }));

    let savedModel = "model-a";
    let savedGen = "g1";
    const viewFor = (model: string, generation: string, account?: string) => ({
      engine: "claude", ...(account ? { account } : {}), model, generation, layers: [], readback: "none", applies: "next_turn",
      selection: { schema_version: 1, provider: "claude", model, options: {} },
      options: [
        { id: "model", label: "Model", offered: ["model-a", "model-b"], ...(generation === "none" ? {} : { requested: model }) },
        { id: "effort", label: "Reasoning effort", offered: ["low", "high"] },
      ],
    }) as never;

    const behaviorSpy = vi.spyOn(settingsApi, "providerBehavior").mockImplementation((_id, query) =>
      Promise.resolve(query?.account === "claude-b" ? viewFor("model-b", "gb1", "claude-b") : viewFor(savedModel, savedGen)),
    );
    const saveSpy = vi.spyOn(settingsApi, "setProviderBehavior").mockImplementation(async (_id, body) => { savedModel = body.model ?? "model-b"; savedGen = "g2"; return {} as never; });
    const clearSpy = vi.spyOn(settingsApi, "clearProviderBehavior").mockImplementation(async () => { savedModel = "model-b"; savedGen = "none"; return {} as never; });
    const capSpy = vi.spyOn(readiness, "useEngineCapabilities").mockReturnValue({ entry: claudeMatrix, loading: false, error: null });

    let mounted: ReturnType<typeof render> | null = null;
    try {
      const user = userEvent.setup();
      mounted = render(<BehaviorArea engine={accountA} engines={[accountA, accountB]} instances={[]} matrix={claudeMatrix} record={null} onOpenModels={() => undefined} onRefreshModels={() => undefined} />);
      const modelBox = () => screen.getByRole("combobox", { name: "Account default model" });
      const effortBox = () => screen.getByRole("combobox", { name: "Account default reasoning effort" });

      await waitFor(() => expect(modelBox()).toHaveValue("model-a"));
      await user.selectOptions(effortBox(), "high");
      await user.selectOptions(modelBox(), "model-b");
      // Account B with the same model IDs must not inherit Account A's unsaved choices.
      await user.click(screen.getByRole("button", { name: "Claude B" }));
      await waitFor(() => expect(modelBox()).toHaveValue("model-b"));
      await user.selectOptions(modelBox(), "model-a");
      expect(effortBox()).toHaveValue("default");

      // Returning to Account A preserves A's own draft; saving clears byModel so returning to model-a stays default.
      await user.click(screen.getByRole("button", { name: "Claude A" }));
      await waitFor(() => expect(screen.getByRole("button", { name: "Claude A" })).toHaveAttribute("aria-pressed", "true"));
      await waitFor(() => expect(modelBox()).toHaveValue("model-b"));
      await user.selectOptions(modelBox(), "model-a");
      expect(effortBox()).toHaveValue("high");
      await user.selectOptions(modelBox(), "model-b");
      await user.click(screen.getByRole("button", { name: "Save account default" }));
      await waitFor(() => expect(screen.getByText("Account default updated")).toBeVisible());
      await user.selectOptions(modelBox(), "model-a");
      expect(effortBox()).toHaveValue("default");

      // Clearing default also clears byModel so returning to model-a stays default.
      await user.selectOptions(effortBox(), "high");
      await user.selectOptions(modelBox(), "model-b");
      await user.click(screen.getByRole("button", { name: "Clear account default" }));
      await waitFor(() => expect(screen.getByText("Account default cleared; the harness default applies again.")).toBeVisible());
      await user.selectOptions(modelBox(), "model-a");
      expect(effortBox()).toHaveValue("default");
      mounted.unmount();

      // invalidSaved guard: an invalid saved effort on model-a is never restored when stashed is absent, while a valid saved effort is.
      const baseRow = { key: "effort", label: "Reasoning effort", offeredIds: ["low", "high"], offeredText: "", defaultLabel: null, requested: "High", requestedRaw: "high", sent: "", confirmed: { tone: "muted", label: "" }, applies: "Next turn", raw: { id: "effort", label: "Reasoning effort", offered: ["low", "high"] } } as unknown as BehaviorRow;
      const modelsArg = useModelStore.getState().byEngine.claude ?? null;
      expect(resolveModelSwitchDraft({ nextModel: "model-a", current: { effortChoice: "default", optionChoices: {} }, stashed: undefined, savedModel: "model-a", reasoningRow: { ...baseRow, invalidSaved: "high" }, otherRows: [], models: modelsArg, matrix: claudeMatrix }).effortChoice).toBe("default");
      expect(resolveModelSwitchDraft({ nextModel: "model-a", current: { effortChoice: "default", optionChoices: {} }, stashed: undefined, savedModel: "model-a", reasoningRow: { ...baseRow, invalidSaved: null }, otherRows: [], models: modelsArg, matrix: claudeMatrix }).effortChoice).toBe("high");
    } finally {
      mounted?.unmount();
      useModelStore.setState({ byEngine: prevModels });
      behaviorSpy.mockRestore();
      saveSpy.mockRestore();
      clearSpy.mockRestore();
      capSpy.mockRestore();
    }
  });
});
