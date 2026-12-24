import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { installMockFetch } from "../../../../test-support";
import { ModelPickerTrigger } from "./ModelPicker";

const engines = [
  { id: "codex", name: "Codex", installed: true, capabilities: { managed: true } },
  { id: "orbyn-harness", name: "Orbyn Harness", installed: true, capabilities: { managed: true } },
] as EngineStatus[];

const codexCatalog: EngineModels = {
  favorites: [],
  engine: "codex",
  source: "engine",
  checked_at: "fixture",
  error: null,
  fallback: false,
  models: [{ id: "gpt-5.4", label: "GPT-5.4", description: null, is_default: true, custom: false, options: [] }],
  options: [],
  agents: [],
  output_styles: [],
};

const harnessCatalog: EngineModels = {
  favorites: [],
  engine: "orbyn-harness",
  source: "engine",
  checked_at: "fixture",
  error: null,
  fallback: false,
  models: [
    {
      id: "anthropic:claude-sonnet-4-6",
      label: "Anthropic · claude-sonnet-4-6",
      description: "Coding tools verified",
      is_default: true,
      custom: false,
      options: [],
    },
    {
      id: "deepseek:deepseek-reasoner",
      label: "DeepSeek · deepseek-reasoner",
      description: "Chat only",
      is_default: false,
      custom: false,
      options: [],
    },
  ],
  options: [],
  agents: [],
  output_styles: [],
};

let mock: ReturnType<typeof installMockFetch>;

const seedModels = (byEngine: Record<string, EngineModels>) => {
  for (const [id, models] of Object.entries(byEngine)) mock.setEngineModels(id, models);
  useModelStore.setState({ byEngine, loading: {}, errors: {} });
};

beforeEach(() => {
  mock = installMockFetch();
});

describe("ModelPicker Orbyn Harness grouping", () => {
  it("groups enabled harness models under Orbyn Harness with per-profile logos and clean badges", async () => {
    seedModels({ codex: codexCatalog, "orbyn-harness": harnessCatalog });
    const onPick = vi.fn();
    const user = userEvent.setup();

    render(
      <ModelPickerTrigger
        engines={engines}
        selected={{ engine: "orbyn-harness", model: "anthropic:claude-sonnet-4-6" }}
        onPick={onPick}
      />,
    );

    const trigger = screen.getByRole("button", { name: /claude-sonnet-4-6/i });
    expect(trigger.querySelector('svg.provider-logo[data-provider="claude"]')).not.toBeNull();

    await user.click(trigger);
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    expect(within(picker).getByRole("button", { name: "Orbyn Harness" })).toBeInTheDocument();
    const listbox = within(picker).getByRole("listbox", { name: "Models" });
    expect(within(listbox).getByText("Orbyn Harness")).toBeInTheDocument();
    expect(within(picker).queryByText("orbyn-harness")).not.toBeInTheDocument();

    const claudeOpt = within(picker).getByRole("option", { name: /claude-sonnet-4-6/i });
    const deepseekOpt = within(picker).getByRole("option", { name: /deepseek-reasoner/i });
    expect(claudeOpt.querySelector('svg.provider-logo[data-provider="claude"]')).not.toBeNull();
    expect(deepseekOpt.querySelector('svg.provider-logo[data-provider="deepseek"]')).not.toBeNull();
    expect(within(claudeOpt).getByText("Anthropic")).toBeInTheDocument();
    expect(within(deepseekOpt).getByText("DeepSeek")).toBeInTheDocument();

    await user.click(deepseekOpt);
    expect(onPick).toHaveBeenCalledWith({ engine: "orbyn-harness", model: "deepseek:deepseek-reasoner" });
  });

  it("shows a calm Set up API key link to #/settings/harness when no harness profiles are connected", async () => {
    seedModels({
      codex: codexCatalog,
      "orbyn-harness": { ...harnessCatalog, models: [] },
    });
    const user = userEvent.setup();

    render(
      <ModelPickerTrigger
        engines={engines}
        selected={{ engine: "codex", model: "gpt-5.4" }}
        onPick={() => undefined}
      />,
    );

    await user.click(screen.getByRole("button", { name: "GPT-5.4" }));
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    const link = within(picker).getByRole("link", { name: "Set up API key" });
    expect(link).toHaveAttribute("href", "#/settings/harness");
  });

  it("does not show Set up API key when harness model loading fails or is still loading", async () => {
    seedModels({
      codex: codexCatalog,
      "orbyn-harness": { ...harnessCatalog, models: [], error: "Harness backend unreachable" },
    });
    const user = userEvent.setup();

    render(
      <ModelPickerTrigger
        engines={engines}
        selected={{ engine: "codex", model: "gpt-5.4" }}
        onPick={() => undefined}
      />,
    );

    await user.click(screen.getByRole("button", { name: "GPT-5.4" }));
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    await user.click(within(picker).getByRole("button", { name: "Orbyn Harness" }));
    expect(within(picker).queryByRole("link", { name: "Set up API key" })).not.toBeInTheDocument();
    expect(within(picker).getByText("Harness backend unreachable")).toBeInTheDocument();

    act(() => {
      useModelStore.setState({
        byEngine: { codex: codexCatalog },
        loading: { "orbyn-harness": true },
        errors: {},
      });
    });
    expect(within(picker).queryByRole("link", { name: "Set up API key" })).not.toBeInTheDocument();
  });
});
