import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { EngineModels, EngineStatus, ModelInfo, Project } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { CrewSettingsPage } from "../../settings/CrewSettingsPage";
import { CrewProjectSetup } from "../CrewProjectSetup";
import { effortOptionsForModel, fromWireProvider, toWireProvider } from "../crewProfileCodec";
import { CREW_PROVIDERS, normalizeProviderName } from "../crewProfileModel";
import { isAuthoritativeEngineModels, useCrewProfiles } from "../crewProfileStore";
import { chooseSide, CrewModelPicker, placeFloating } from "./CrewModelPicker";

const project: Project = {
  id: "p-picker",
  name: "orbyn-picker",
  path: "/fixture/picker",
  trusted: true,
  is_git: true,
  managed: false,
  scratch: false,
  created_at: "2026-12-01T00:00:00Z",
};

const makeEngine = (id: string, name: string): EngineStatus =>
  ({
    id,
    name,
    tier: "cli",
    installed: true,
    path: `/usr/local/bin/${id}`,
    version: "1.0.0",
    auth: "logged_in",
    installer: "npm",
    latest: null,
    support: "supported",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
    capabilities: {},
  }) as unknown as EngineStatus;

const claudeCatalog: EngineModels = {
  favorites: [],
  engine: "claude",
  source: "engine",
  fallback: false,
  error: null,
  checked_at: "2026-12-14T00:00:00Z",
  models: [
    {
      id: "claude-opus-4-6",
      label: "Claude Opus 4.6",
      description: "Flagship reasoning",
      is_default: true,
      custom: false,
      options: [
        {
          id: "effort",
          label: "Effort",
          values: [
            { id: "low", label: "Low", default: false },
            { id: "medium", label: "Medium", default: true },
            { id: "high", label: "High", default: false },
            { id: "max", label: "Max", default: false },
          ],
        },
      ],
    },
    {
      id: "claude-sonnet-4-6",
      label: "Claude Sonnet 4.6",
      description: "Fast daily coding",
      is_default: false,
      custom: false,
      options: [],
    },
  ],
};

const codexCatalog: EngineModels = {
  favorites: [],
  engine: "codex",
  source: "engine",
  fallback: false,
  error: null,
  checked_at: "2026-12-14T00:00:00Z",
  models: [
    {
      id: "gpt-5.3-codex",
      label: "GPT-5.3 Codex",
      description: "Autonomous code edits",
      is_default: true,
      custom: false,
      options: [
        {
          id: "effort",
          label: "Effort",
          values: [
            { id: "low", label: "Low", default: false },
            { id: "medium", label: "Medium", default: false },
            { id: "high", label: "High", default: true },
            { id: "xhigh", label: "Extra high", default: false },
          ],
        },
      ],
    },
  ],
};

const opencodeCatalog: EngineModels = {
  favorites: [],
  engine: "opencode",
  source: "engine",
  fallback: false,
  error: null,
  checked_at: "2026-12-14T00:00:00Z",
  models: [
    {
      id: "opencode/big-pickle",
      label: "Big Pickle",
      description: null,
      is_default: true,
      custom: false,
      options: [],
    },
  ],
};

const geminiCatalog: EngineModels = {
  favorites: [],
  engine: "gemini",
  source: "engine",
  fallback: false,
  error: null,
  checked_at: "2026-12-14T00:00:00Z",
  models: [
    {
      id: "gemini-2.5-pro",
      label: "Gemini 2.5 Pro",
      description: "Long-context analysis",
      is_default: true,
      custom: false,
      options: [],
    },
  ],
};

let mock: MockApi;

function seedCatalogs() {
  mock.setEngineModels("claude", claudeCatalog);
  mock.setEngineModels("codex", codexCatalog);
  mock.setEngineModels("opencode", opencodeCatalog);
  mock.setEngineModels("gemini", geminiCatalog);
  useModelStore.setState({
    byEngine: {
      claude: claudeCatalog,
      codex: codexCatalog,
      opencode: opencodeCatalog,
      gemini: geminiCatalog,
    },
    loading: {},
    errors: {},
  });
}

async function pickFromDialog(
  user: ReturnType<typeof userEvent.setup>,
  triggerLabel: string,
  provider: string,
  optionLabel: string | RegExp,
) {
  await user.click(screen.getByRole("button", { name: new RegExp(`^${triggerLabel}:`) }));
  const dialog = screen.getByRole("dialog", { name: triggerLabel });
  const group = within(dialog).getByRole("group", { name: provider });
  await user.click(within(group).getByRole("option", { name: optionLabel }));
}

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  window.location.hash = "#/crew/setup?project=p-picker";
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  useWorkspace.setState({
    projects: { data: [project], error: null, loading: false },
    engines: {
      data: [
        makeEngine("claude", "Claude Code"),
        makeEngine("codex", "Codex"),
        makeEngine("opencode", "OpenCode"),
        makeEngine("gemini", "Gemini CLI"),
      ],
      error: null,
      loading: false,
    },
  });
  seedCatalogs();
});

describe("CrewModelPicker", () => {
  it("supports live search, provider chips, unrecognized models, and full keyboard navigation", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    const liveModelsFor = (provider: string): readonly ModelInfo[] | undefined => {
      const entry = useModelStore.getState().byEngine[toWireProvider(provider)];
      return isAuthoritativeEngineModels(entry) ? entry.models : undefined;
    };

    render(
      <CrewModelPicker
        provider="Claude SDK"
        model="legacy-pinned-model"
        providerOptions={["Claude SDK", "Codex", "OpenCode", "Gemini CLI"]}
        liveModelsFor={liveModelsFor}
        ariaLabel="Chief of Staff model"
        onSelect={onSelect}
      />,
    );

    const trigger = screen.getByRole("button", { name: "Chief of Staff model: legacy-pinned-model (unrecognized)" });
    expect(trigger).toHaveAttribute("aria-haspopup", "dialog");
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).toHaveTextContent("legacy-pinned-model (unrecognized)");

    await user.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");

    const dialog = screen.getByRole("dialog", { name: "Chief of Staff model" });
    const search = within(dialog).getByRole("combobox", { name: "Search models" });
    expect(search).toHaveFocus();
    const listbox = within(dialog).getByRole("listbox", { name: "Models" });
    expect(search).toHaveAttribute("aria-controls", listbox.id);
    expect(search).not.toHaveAttribute("aria-activedescendant");

    // Every provider group includes Provider default, and active provider preserves unrecognized model.
    const claudeGroup = within(dialog).getByRole("group", { name: "Claude Code" });
    expect(
      within(claudeGroup).getByRole("option", { name: "legacy-pinned-model (unrecognized)" }),
    ).toHaveAttribute("aria-selected", "true");
    expect(within(claudeGroup).getByRole("option", { name: "Provider default" })).toBeInTheDocument();
    expect(
      within(within(dialog).getByRole("group", { name: "Gemini CLI" })).getByRole("option", {
        name: "Provider default",
      }),
    ).toBeInTheDocument();

    // Provider filter chips filter groups and support ArrowRight / End / Home roving tabindex.
    const chipBar = within(dialog).getByRole("toolbar", { name: "Provider" });
    const allChip = within(chipBar).getByRole("button", { name: "All" });
    expect(allChip).toHaveAttribute("aria-pressed", "true");
    allChip.focus();
    await user.keyboard("{ArrowRight}");
    const claudeChip = within(chipBar).getByRole("button", { name: "Claude Code" });
    expect(claudeChip).toHaveFocus();
    expect(claudeChip).toHaveAttribute("aria-pressed", "true");
    expect(within(dialog).queryByRole("group", { name: "Codex" })).toBeNull();

    await user.keyboard("{End}");
    const geminiChip = within(chipBar).getByRole("button", { name: "Gemini CLI" });
    expect(geminiChip).toHaveFocus();
    expect(within(dialog).getByRole("group", { name: "Gemini CLI" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("group", { name: "Claude Code" })).toBeNull();

    await user.keyboard("{Home}");
    expect(allChip).toHaveFocus();
    expect(within(dialog).getByRole("group", { name: "Codex" })).toBeInTheDocument();

    // Live multi-word search filters across provider name, label, and model id.
    await user.click(search);
    await user.type(search, "codex 5.3");
    expect(within(dialog).getAllByRole("option")).toHaveLength(1);
    expect(within(dialog).getByRole("option", { name: /GPT-5\.3 Codex/ })).toBeInTheDocument();

    await user.clear(search);
    await user.type(search, "no-such-model-xyz");
    expect(within(dialog).getByRole("status")).toHaveTextContent("No models found");

    // Escape closes and returns focus to trigger.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Chief of Staff model" })).toBeNull());
    expect(trigger).toHaveFocus();

    // Reopen and verify ArrowDown/ArrowUp wrapping, aria-activedescendant updates, and Enter selection.
    await user.click(trigger);
    const reopened = screen.getByRole("dialog", { name: "Chief of Staff model" });
    const search2 = within(reopened).getByRole("combobox", { name: "Search models" });
    await user.type(search2, "gemini");
    // Matching options: [0] Provider default, [1] Gemini 2.5 Pro
    const geminiOpts = within(reopened).getAllByRole("option");
    expect(geminiOpts).toHaveLength(2);
    expect(search2).toHaveAttribute("aria-activedescendant", geminiOpts[0]!.id);
    await user.keyboard("{ArrowUp}");
    expect(search2).toHaveAttribute("aria-activedescendant", geminiOpts[1]!.id);
    await user.keyboard("{ArrowDown}");
    expect(search2).toHaveAttribute("aria-activedescendant", geminiOpts[0]!.id);
    await user.keyboard("{ArrowUp}{Enter}");
    expect(onSelect).toHaveBeenCalledWith("Gemini CLI", "gemini-2.5-pro");

    // Outside click dismisses the popover via usePopover.
    await user.click(trigger);
    expect(screen.getByRole("dialog", { name: "Chief of Staff model" })).toBeInTheDocument();
    await user.click(document.body);
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Chief of Staff model" })).toBeNull());
  });

  it("lazily loads unseeded providers on open and places the popover below or above based on offsetHeight", async () => {
    const user = userEvent.setup();
    const loadSpy = vi.spyOn(useModelStore.getState(), "load").mockResolvedValue(undefined);
    useModelStore.setState({ byEngine: { claude: claudeCatalog }, loading: {}, errors: {} });

    render(
      <CrewModelPicker
        provider="Claude SDK"
        model="default"
        providerOptions={["Claude SDK", "Gemini CLI"]}
        liveModelsFor={(p) => {
          const entry = useModelStore.getState().byEngine[toWireProvider(p)];
          return isAuthoritativeEngineModels(entry) ? entry.models : undefined;
        }}
        ariaLabel="Lazy load model"
        onSelect={vi.fn()}
      />,
    );

    expect(loadSpy).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: /^Lazy load model:/ }));
    expect(loadSpy).toHaveBeenCalledWith("gemini");
    expect(loadSpy).not.toHaveBeenCalledWith("claude");
    loadSpy.mockRestore();

    const viewport = { width: 1280, height: 800 };
    const topAnchor = { left: 200, top: 180, right: 420, bottom: 212, width: 220, height: 32 } as DOMRect;
    expect(chooseSide(topAnchor, 390, viewport)).toBe("below");
    expect(placeFloating(topAnchor, { width: 380, height: 390 }, viewport)).toEqual({
      left: 200,
      top: 216,
      origin: "top left",
    });

    const bottomAnchor = { left: 200, top: 680, right: 420, bottom: 712, width: 220, height: 32 } as DOMRect;
    expect(chooseSide(bottomAnchor, 390, viewport)).toBe("above");
    expect(placeFloating(bottomAnchor, { width: 380, height: 390 }, viewport)).toEqual({
      left: 200,
      top: 286,
      origin: "bottom left",
    });
  });

  it("atomically switches providers, models, and effort in CrewProjectSetup and persists on Save", async () => {
    const user = userEvent.setup();
    render(<CrewProjectSetup projectId="p-picker" />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());

    // Chief starts on Claude SDK -> switch to Codex (GPT-5.3 Codex), pick Extra high effort.
    await pickFromDialog(user, "Chief of Staff model", "Codex", /GPT-5\.3 Codex/);
    expect(screen.getByRole("button", { name: /^Chief of Staff model:/ })).toHaveAttribute("data-provider", "Codex");
    expect(screen.getByRole("button", { name: /^Chief of Staff model:/ })).toHaveAttribute("data-model", "gpt-5.3-codex");
    await user.click(screen.getByLabelText("Chief of Staff effort"));
    await user.click(screen.getByRole("option", { name: "Extra high" }));
    expect(screen.getByLabelText("Chief of Staff effort")).toHaveTextContent("Extra high");

    // Switch Chief from Codex (Extra high) to OpenCode (Big Pickle) -> effort resets to Default.
    await pickFromDialog(user, "Chief of Staff model", "OpenCode", "Big Pickle");
    expect(screen.getByRole("button", { name: "Chief of Staff model: Big Pickle" })).toHaveAttribute("data-provider", "OpenCode");
    expect(screen.getByLabelText("Chief of Staff effort")).toHaveTextContent("Default");

    // Switch Chief from OpenCode to Gemini CLI (Gemini 2.5 Pro) -> effort stays Default.
    await pickFromDialog(user, "Chief of Staff model", "Gemini CLI", /Gemini 2\.5 Pro/);
    expect(screen.getByRole("button", { name: /^Chief of Staff model:/ })).toHaveAttribute("data-provider", "Gemini CLI");
    expect(screen.getByRole("button", { name: /^Chief of Staff model:/ })).toHaveAttribute("data-model", "gemini-2.5-pro");
    expect(screen.getByLabelText("Chief of Staff effort")).toHaveTextContent("Default");

    // Switch Builder from Codex to Claude SDK (Claude Opus 4.6) -> effort stays valid and Max is selectable.
    await pickFromDialog(user, "Builder model", "Claude Code", /Claude Opus 4\.6/);
    await user.click(screen.getByLabelText("Builder effort"));
    await user.click(screen.getByRole("option", { name: "Max" }));

    await user.click(screen.getByRole("button", { name: "Save team setup" }));
    await waitFor(() => expect(window.location.hash).toBe("#/crew/team"));

    const saved = useCrewProfiles.getState().getProjectProfile("p-picker");
    expect(saved.roles.find((r) => r.id === "chief")).toMatchObject({
      provider: "Gemini CLI",
      model: "gemini-2.5-pro",
      effort: "Default",
    });
    expect(saved.roles.find((r) => r.id === "build")).toMatchObject({
      provider: "Claude SDK",
      model: "claude-opus-4-6",
      effort: "Max",
    });
  });

  it("persists cross-provider selection cleanly in CrewSettingsPage", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);

    await pickFromDialog(user, "Model for Builder", "Gemini CLI", /Gemini 2\.5 Pro/);
    expect(useCrewProfiles.getState().global.roles.find((r) => r.id === "build")).toMatchObject({
      provider: "Gemini CLI",
      model: "gemini-2.5-pro",
      effort: "Default",
    });

    await waitFor(() => {
      const saved = mock.crewChannel.handle("GET", "/api/crew/settings")?.body as
        | { default_roster?: Array<{ id: string; provider: string; model: string }> }
        | undefined;
      expect(saved?.default_roster?.find((b) => b.id === "build")).toMatchObject({
        provider: "gemini",
        model: "gemini-2.5-pro",
      });
    });
  });

  it("explains why only Provider default is shown when a provider has no live engine catalog", async () => {
    const user = userEvent.setup();
    const documentedClaude: EngineModels = {
      ...claudeCatalog,
      source: "documented",
    };
    const erroredCodex: EngineModels = {
      ...codexCatalog,
      error: "offline",
      models: [],
    };
    useModelStore.setState({
      byEngine: { claude: documentedClaude, codex: erroredCodex },
      loading: { opencode: true },
      errors: {},
    });

    render(
      <CrewModelPicker
        provider="Claude SDK"
        model="default"
        providerOptions={["Claude SDK", "Codex", "OpenCode"]}
        liveModelsFor={() => undefined}
        ariaLabel="Fallback explanation model"
        onSelect={vi.fn()}
      />,
    );

    await user.click(screen.getByRole("button", { name: /^Fallback explanation model:/ }));
    const dialog = screen.getByRole("dialog", { name: "Fallback explanation model" });

    const claudeGroup = within(dialog).getByRole("group", { name: "Claude Code" });
    expect(within(claudeGroup).getByRole("option", { name: "Provider default" })).toBeInTheDocument();
    expect(within(claudeGroup).getByRole("note")).toHaveTextContent(/Live model list not reported/);

    const codexGroup = within(dialog).getByRole("group", { name: "Codex" });
    expect(within(codexGroup).getByRole("note")).toHaveTextContent(/Live model list unavailable/);

    const opencodeGroup = within(dialog).getByRole("group", { name: "OpenCode" });
    expect(within(opencodeGroup).getByRole("note")).toHaveTextContent(/Loading live models from OpenCode/);
  });

  it("softens fallback note copy when a custom non-default model is already selected", async () => {
    const user = userEvent.setup();
    useModelStore.setState({
      byEngine: {
        claude: { ...claudeCatalog, error: "offline", models: [] },
      },
      loading: {},
      errors: {},
    });

    render(
      <CrewModelPicker
        provider="Claude SDK"
        model="claude-opus-4-6"
        providerOptions={["Claude SDK"]}
        liveModelsFor={() => undefined}
        ariaLabel="Custom model fallback"
        onSelect={vi.fn()}
      />,
    );

    await user.click(screen.getByRole("button", { name: /^Custom model fallback:/ }));
    const dialog = screen.getByRole("dialog", { name: "Custom model fallback" });
    const claudeGroup = within(dialog).getByRole("group", { name: "Claude Code" });
    expect(within(claudeGroup).getByRole("note")).toHaveTextContent(
      /keeping your selected model or provider default/,
    );
  });

  it("supports Orbyn Harness models with per-profile logos and links to #/settings/harness when unconfigured", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    useModelStore.setState({
      byEngine: {
        "orbyn-harness": {
          favorites: [],
          engine: "orbyn-harness",
          source: "engine",
          fallback: false,
          error: null,
          checked_at: "2026-12-14T00:00:00Z",
          models: [
            { id: "anthropic:claude-sonnet-4-6", label: "Anthropic · claude-sonnet-4-6", description: "Anthropic", is_default: true, custom: false, options: [], supports_tools: true },
            { id: "deepseek:deepseek-reasoner", label: "DeepSeek · deepseek-reasoner", description: "DeepSeek", is_default: false, custom: false, options: [], supports_tools: false },
          ],
        },
      },
      loading: {},
      errors: {},
    });

    const { rerender } = render(
      <CrewModelPicker
        provider="Claude SDK"
        model="default"
        providerOptions={["Claude SDK", "Orbyn Harness"]}
        liveModelsFor={(p) => useModelStore.getState().byEngine[toWireProvider(p)]?.models}
        ariaLabel="Crew harness model"
        onSelect={onSelect}
      />,
    );

    await user.click(screen.getByRole("button", { name: /^Crew harness model:/ }));
    const dialog = screen.getByRole("dialog", { name: "Crew harness model" });
    const group = within(dialog).getByRole("group", { name: "Orbyn Harness" });
    const anthropicOpt = within(group).getByRole("option", { name: /claude-sonnet-4-6/i });
    expect(anthropicOpt.querySelector(".model-option-primary .model-option-name svg.provider-logo[data-provider='claude']")).not.toBeNull();
    expect(anthropicOpt.querySelector(".model-option-primary .model-option-name b")).toHaveTextContent("claude-sonnet-4-6");
    expect(anthropicOpt.querySelector(".model-option-primary .model-via-pill")).toBeNull();
    const anthropicPill = anthropicOpt.querySelector(".model-option-meta .model-via-pill");
    expect(anthropicPill).toHaveAttribute("title", "Anthropic");
    expect(anthropicPill?.querySelector("span")).toHaveTextContent("Anthropic");
    await user.click(anthropicOpt);
    expect(onSelect).toHaveBeenCalledWith("Orbyn Harness", "anthropic:claude-sonnet-4-6");

    useModelStore.setState({
      byEngine: {
        "orbyn-harness": { favorites: [], engine: "orbyn-harness", source: "none", fallback: false, error: null, checked_at: "2026-12-14T00:00:00Z", models: [] },
      },
      loading: {},
      errors: {},
    });
    rerender(
      <CrewModelPicker
        provider="Orbyn Harness"
        model="default"
        providerOptions={["Orbyn Harness"]}
        liveModelsFor={() => undefined}
        ariaLabel="Crew harness model"
        onSelect={onSelect}
      />,
    );
    await user.click(screen.getByRole("button", { name: /^Crew harness model:/ }));
    const emptyDialog = screen.getByRole("dialog", { name: "Crew harness model" });
    expect(within(emptyDialog).getByRole("link", { name: "Set up API key" })).toHaveAttribute("href", "#/settings/harness");

    // While loading or when live model fetch fails, never show Set up API key.
    act(() => {
      useModelStore.setState({ byEngine: {}, loading: { "orbyn-harness": true }, errors: {} });
    });
    expect(within(emptyDialog).queryByRole("link", { name: "Set up API key" })).toBeNull();

    act(() => {
      useModelStore.setState({
        byEngine: {
          "orbyn-harness": { favorites: [], engine: "orbyn-harness", source: "none", fallback: false, error: "500 backend error", checked_at: "2026-12-14T00:00:00Z", models: [] },
        },
        loading: {},
        errors: { "orbyn-harness": "500 backend error" },
      });
    });
    expect(within(emptyDialog).queryByRole("link", { name: "Set up API key" })).toBeNull();
  });

  it("normalizes and maps Orbyn Harness across crew codec and effort defaults", () => {
    expect(CREW_PROVIDERS).toContain("Orbyn Harness");
    expect(normalizeProviderName("orbyn-harness")).toBe("Orbyn Harness");
    expect(normalizeProviderName("Orbyn Harness")).toBe("Orbyn Harness");
    expect(toWireProvider("Orbyn Harness")).toBe("orbyn-harness");
    expect(toWireProvider("orbyn-harness")).toBe("orbyn-harness");
    expect(fromWireProvider("orbyn-harness")).toBe("Orbyn Harness");
    expect(effortOptionsForModel("Orbyn Harness").map((o) => o.value)).toEqual(["Default", "Low", "Medium", "High"]);
  });
});
