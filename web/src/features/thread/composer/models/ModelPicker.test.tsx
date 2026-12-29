import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import { setEngineHostApi } from "../../../enginehost";
import { ModelPickerTrigger } from "./ModelPicker";
import { useModelStore } from "../../../../product/state/modelStore";
import { installMockFetch, setViewportWidth } from "../../../../test-support";

const engines = [{ id: "codex", name: "Codex", installed: true, capabilities: { managed: true } }] as EngineStatus[];
const catalog: EngineModels = { favorites: [], engine: "codex", source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [{ id: "small", label: "Small model", description: null, is_default: true, custom: false, options: [] }],
  options: [], agents: [], output_styles: [] };
let mock: ReturnType<typeof installMockFetch>;
/** The model lists the service answers, and the ones the picker already holds, which are the same. */
const lists = (byEngine: Record<string, EngineModels>) => {
  for (const [id, models] of Object.entries(byEngine)) mock.setEngineModels(id, models);
  useModelStore.setState({ byEngine, loading: {}, errors: {} });
};
beforeEach(() => {
  mock = installMockFetch();
  lists({ codex: catalog });
});
afterEach(() => {
  setEngineHostApi(null);
  vi.unstubAllGlobals();
});

it("keeps the actual model picker inside its owning settings dialog and restores focus after choosing", async () => {
  const picked = vi.fn(); const user = userEvent.setup();
  render(<dialog open aria-label="Settings"><ModelPickerTrigger engines={engines}
    selected={{ engine: "codex", model: "small" }} onPick={picked} /></dialog>);
  const settings = screen.getByRole("dialog", { name: "Settings" });
  const trigger = within(settings).getByRole("button", { name: "Small model" });
  await user.click(trigger);
  const picker = await within(settings).findByRole("dialog", { name: "Choose a model" });
  expect(picker.parentElement).toBe(settings);
  await user.click(within(picker).getByRole("option", { name: /Small model/ }));
  expect(picked).toHaveBeenCalledWith({ engine: "codex", model: "small" });
  expect(screen.queryByRole("dialog", { name: "Choose a model" })).not.toBeInTheDocument();
  expect(trigger).toHaveFocus();
});

it("retains the body portal for an ordinary composer picker", async () => {
  render(<ModelPickerTrigger engines={engines} selected={{ engine: "codex", model: "small" }} onPick={() => undefined} />);
  await userEvent.setup().click(screen.getByRole("button", { name: "Small model" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  expect(picker.parentElement).toBe(document.body);
});

it("draws the designs' down chevron on the model chip, so the chip says it opens a picker", () => {
  // The designs draw the model `.pick` with `#i-down`; the chevron is aria-hidden and stays out of the accessible name.
  render(<ModelPickerTrigger engines={engines} selected={{ engine: "codex", model: "small" }} onPick={() => undefined} />);
  const trigger = screen.getByRole("button", { name: "Small model" });
  expect(trigger.querySelector("svg.lucide-chevron-down")).not.toBeNull();
});

it("keeps an unlisted saved model visible without checking the default", async () => {
  const user = userEvent.setup();
  const onPick = vi.fn();
  render(<ModelPickerTrigger engines={engines} selected={{ engine: "codex", model: "saved-model" }} onPick={onPick} />);
  await user.click(screen.getByRole("button", { name: "saved-model" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  expect(within(picker).getByRole("option", { name: /Small model/ })).toHaveAttribute("aria-selected", "false");
  expect(within(picker).queryByRole("option", { selected: true })).toBeNull();
  expect(onPick).not.toHaveBeenCalled();
});

it("shows the supplied Mixed or Automatic label without changing the underlying selection", async () => {
  const props = { engines, selected: { engine: "codex", model: "small" }, onPick: vi.fn() };
  const { rerender } = render(<ModelPickerTrigger {...props} triggerLabel="Mixed" />);
  await waitFor(() => expect(screen.getByRole("button", { name: "Mixed" })).toBeVisible());
  rerender(<ModelPickerTrigger {...props} triggerLabel="Automatic" />);
  expect(screen.getByRole("button", { name: "Automatic" })).toBeVisible();
  expect(props.onPick).not.toHaveBeenCalled();
});

async function openWithNeighbours() {
  const user = userEvent.setup();
  render(<><button>Before</button><ModelPickerTrigger engines={engines} selected={{ engine: "codex", model: "small" }} onPick={() => undefined} /><button>After</button></>);
  const trigger = screen.getByRole("button", { name: "Small model" });
  await user.click(trigger);
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  return { user, trigger, picker, search: within(picker).getByRole("combobox", { name: "Search models" }), chip: within(picker).getByRole("button", { name: "All" }) };
}

it("Shift+Tab from the chips goes to the search field, and from the search field closes before the trigger", async () => {
  const { user, picker, search, chip } = await openWithNeighbours();
  chip.focus();
  await user.keyboard("{Shift>}{Tab}{/Shift}");
  expect(search).toHaveFocus();
  expect(picker).not.toHaveAttribute("inert");
  await user.keyboard("{Shift>}{Tab}{/Shift}");
  expect(screen.getByRole("button", { name: "Before" })).toHaveFocus();
});

it("Tab reaches the chips, collapsed readiness toggle, and expanded Recheck actions before closing past the trigger", async () => {
  const { user, chip, search } = await openWithNeighbours();
  expect(search).toHaveFocus();
  await user.keyboard("{Tab}");
  expect(chip).toHaveFocus();
  const review = await screen.findByRole("button", { name: /1 provider issue/i });
  expect(review).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("button", { name: "Recheck Codex" })).toBeNull();
  await user.keyboard("{Tab}");
  expect(review).toHaveFocus();
  await user.keyboard("{Enter}");
  const recheck = await screen.findByRole("button", { name: "Recheck Codex" });
  await user.keyboard("{Tab}");
  expect(recheck).toHaveFocus();
  await user.keyboard("{Tab}");
  expect(screen.getByRole("button", { name: "After" })).toHaveFocus();
});

it.each(["success", "failure"])("keeps keyboard focus in the picker during Recheck and after %s", async (outcome) => {
  const { user, chip, search } = await openWithNeighbours();
  const review = await screen.findByRole("button", { name: /1 provider issue/i });
  await user.click(review);
  const recheck = await screen.findByRole("button", { name: "Recheck Codex" });
  const record = await api.readiness("codex");
  let finish!: () => void;
  const pending = new Promise<void>((resolve) => { finish = resolve; });
  const probe = vi.spyOn(api, "readiness").mockImplementationOnce(async () => {
    await pending;
    if (outcome === "failure") throw new Error("Offline");
    return { ...record, first_failing_step: undefined, actions: [], stages: record.stages.map(({ step }) => ({ step, status: "ready" })) };
  });
  try {
    search.focus();
    await user.keyboard("{Tab}{Tab}{Tab}");
    expect(recheck).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(recheck).toBeDisabled();
    expect(search).toHaveFocus();
    await user.tab();
    expect(chip).toHaveFocus();
    finish();
    if (outcome === "success") await waitFor(() => expect(recheck).not.toBeInTheDocument());
    else await waitFor(() => expect(recheck).toBeEnabled());
    expect(chip).toHaveFocus();
  } finally {
    finish();
    probe.mockRestore();
  }
});

it("Escape closes from the chips and returns focus to the trigger", async () => {
  const { user, trigger, chip } = await openWithNeighbours();
  chip.focus();
  await user.keyboard("{Escape}");
  expect(trigger).toHaveFocus();
});

// Several providers, with notes only where the engine reported one.
const claude: EngineModels = { ...catalog, engine: "claude",
  models: [
    { id: "opus", label: "Opus 5.5", description: "Deepest reasoning.", is_default: true, custom: false, options: [] },
    { id: "sonnet", label: "Sonnet 5.5", description: null, is_default: false, custom: false, options: [] },
  ] };
const codex: EngineModels = { ...catalog, models: [
  { id: "small", label: "Small model", description: "Quick answers.", is_default: true, custom: false, options: [] },
  { id: "big", label: "Big model", description: null, is_default: false, custom: false, options: [] },
] };
const two = [
  { id: "claude", name: "Claude Code", installed: true, capabilities: { managed: true } },
  { id: "codex", name: "Codex", installed: true, capabilities: { managed: true } },
] as EngineStatus[];
async function openTwo() {
  lists({ claude, codex });
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={two} selected={{ engine: "codex", model: "small" }} onPick={vi.fn()} />);
  await user.click(screen.getByRole("button", { name: "Small model" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  return { user, picker, search: within(picker).getByRole("combobox", { name: "Search models" }) };
}

it("builds its chips from the engines it is given: All, then each by its full name", async () => {
  const { picker } = await openTwo();
  expect(within(picker).getAllByRole("button").filter((button) => button.hasAttribute("aria-pressed")).map((tab) => tab.textContent)).toEqual(["All", "Claude", "Codex"]);
  expect(within(picker).getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
});

it("lists every provider under its full name, with the note only where the engine reported one", async () => {
  const { picker } = await openTwo();
  const groups = within(picker).getAllByRole("group");
  expect(groups.map((group) => group.getAttribute("aria-label"))).toEqual(["Claude", "Codex"]);
  const claudeGroup = within(picker).getByRole("group", { name: "Claude" });
  expect(within(claudeGroup).getByRole("option", { name: /Opus 5.5/ })).toHaveTextContent("Deepest reasoning.");
  const bare = within(claudeGroup).getByRole("option", { name: /Sonnet 5.5/ });
  expect(bare.querySelector("small")).toBeNull();
  expect(within(picker).getByRole("option", { name: /Small model/ })).toHaveAttribute("aria-selected", "true");
});

it("a chip shows only that provider's models, and the arrow keys move between chips", async () => {
  const { user, picker } = await openTwo();
  await user.click(within(picker).getByRole("button", { name: "Codex" }));
  expect(within(picker).getAllByRole("option").map((option) => option.querySelector("b")?.textContent)).toEqual(["Small model", "Big model"]);
  within(picker).getByRole("button", { name: "Codex" }).focus();
  await user.keyboard("{ArrowLeft}");
  expect(within(picker).getByRole("button", { name: "Claude" })).toHaveFocus();
  expect(within(picker).getByRole("button", { name: "Claude" })).toHaveAttribute("aria-pressed", "true");
  await user.keyboard("{Home}");
  expect(within(picker).getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
  expect(within(picker).getAllByRole("option")).toHaveLength(4);
});

it("typing filters across all providers and drops a heading that has no match", async () => {
  const { user, picker, search } = await openTwo();
  await user.click(within(picker).getByRole("button", { name: "Claude" }));
  await user.type(search, "big");
  expect(within(picker).getAllByRole("option").map((option) => option.querySelector("b")?.textContent)).toEqual(["Big model"]);
  expect(within(picker).getAllByRole("group")).toHaveLength(1);
  expect(within(picker).getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
  await user.clear(search);
  await user.type(search, "zzz");
  expect(within(picker).getByRole("status")).toHaveTextContent("No models found");
});

it("moves through the rows with the arrow keys, announces the active one, and picks it with Enter", async () => {
  const pick = vi.fn();
  lists({ claude, codex });
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={two} selected={{ engine: "codex", model: "small" }} onPick={pick} />);
  await user.click(screen.getByRole("button", { name: "Small model" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  const search = within(picker).getByRole("combobox", { name: "Search models" });
  await user.keyboard("{ArrowDown}{ArrowDown}");
  const rows = within(picker).getAllByRole("option");
  expect(search).toHaveAttribute("aria-activedescendant", rows[1]!.id);
  await user.keyboard("{ArrowUp}{ArrowUp}");
  expect(search).toHaveAttribute("aria-activedescendant", rows[3]!.id);
  await user.keyboard("{Enter}");
  expect(pick).toHaveBeenCalledWith({ engine: "codex", model: "big" });
});

it("ArrowLeft in an empty search field moves to the chosen chip", async () => {
  const { user, picker } = await openTwo();
  await user.keyboard("{ArrowLeft}");
  expect(within(picker).getByRole("button", { name: "All" })).toHaveFocus();
});

it("keeps its list scrollable to the end: the rows scroll, with room under the last one", () => {
  const css = readFileSync(join(process.cwd(), "src/styles/model-picker.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const rows = /\.model-rows \{([^}]*)\}/.exec(css)![1]!;
  expect(rows).toMatch(/overflow-y:\s*auto/);
  expect(rows).toMatch(/padding:\s*0 5px 8px/);
});

it("takes every colour from the theme tokens, so Light, Dark and Dim all follow", () => {
  const css = readFileSync(join(process.cwd(), "src/styles/model-picker.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const start = css.indexOf(".model-picker {");
  const block = css.slice(start, css.indexOf(".traits-menu {", start));
  expect(block.match(/#[0-9a-fA-F]{3,8}\b|rgba?\(/g) ?? []).toEqual([]);
});

it("has no hidden shortcuts: a modifier and a number does not pick, and Shift-click picks like a click", async () => {
  const pick = vi.fn();
  lists({ claude, codex });
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={two} selected={{ engine: "codex", model: "small" }} onPick={pick} />);
  await user.click(screen.getByRole("button", { name: "Small model" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  await user.keyboard("{Control>}1{/Control}");
  expect(pick).not.toHaveBeenCalled();
  // On the chips and by physical key too (AZERTY types "&" on the digit row), the page behind gets no jump.
  const chip = within(picker).getByRole("button", { name: "Codex" });
  for (const init of [{ key: "1", code: "Digit1" }, { key: "&", code: "Digit1" }]) {
    for (const target of [chip, within(picker).getByRole("combobox", { name: "Search models" })]) {
      const event = new KeyboardEvent("keydown", { ...init, ctrlKey: true, bubbles: true, cancelable: true });
      target.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(true);
    }
  }
  expect(pick).not.toHaveBeenCalled();
  await user.keyboard("{Escape}");
  await user.click(screen.getByRole("button", { name: "Small model" }));
  await user.keyboard("{Shift>}");
  await user.click(within(await screen.findByRole("dialog", { name: "Choose a model" })).getAllByRole("option", { name: /Opus 5.5/ })[0]!);
  await user.keyboard("{/Shift}");
  expect(pick).toHaveBeenCalledTimes(1);
  expect(pick).toHaveBeenCalledWith({ engine: "claude", model: "opus" });
});

it("keeps a row highlighted when the search clears, so Enter picks what is shown as active", async () => {
  const pick = vi.fn();
  lists({ claude, codex });
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={two} selected={{ engine: "codex", model: "small" }} onPick={pick} />);
  await user.click(screen.getByRole("button", { name: "Small model" }));
  const search = await screen.findByRole("combobox", { name: "Search models" });
  expect(search).toHaveAttribute("aria-autocomplete", "list");
  await user.type(search, "big");
  await user.clear(search);
  const rows = screen.getAllByRole("option");
  expect(search).toHaveAttribute("aria-activedescendant", rows[0]!.id);
  await user.keyboard("{Enter}");
  expect(pick).toHaveBeenCalledWith({ engine: "claude", model: "opus" });
});

it("a chip click clears the search and lists that provider's models", async () => {
  const { user, picker, search } = await openTwo();
  await user.type(search, "big");
  expect(within(picker).getAllByRole("option")).toHaveLength(1);
  await user.click(within(picker).getByRole("button", { name: "Claude" }));
  expect(search).toHaveValue("");
  expect(within(picker).getAllByRole("option").map((option) => option.querySelector("b")?.textContent)).toEqual(["Opus 5.5", "Sonnet 5.5"]);
});

it("keeps one clean Claude group and preserves Ollama models under Codex", async () => {
  const codexWithOllama: EngineModels = {
    ...codex,
    models: [
      ...codex.models,
      { id: "qwen3:0.6b", label: "qwen3:0.6b", description: "Ollama model", is_default: false, custom: false, options: [] },
    ],
  };
  const pick = vi.fn();
  lists({ claude, codex: codexWithOllama });
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={two} selected={{ engine: "codex", model: "small" }} onPick={pick} />);
  await user.click(screen.getByRole("button", { name: "Small model" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });

  expect(within(picker).getAllByRole("group").map((group) => group.getAttribute("aria-label"))).toEqual(["Claude", "Codex"]);
  expect(within(picker).queryByRole("group", { name: "Claude (SDK)" })).toBeNull();
  expect(within(picker).queryByRole("group", { name: "Claude (CLI)" })).toBeNull();
  expect(within(picker).queryByText("Ready")).toBeNull();
  expect(within(picker).queryByText("Not started")).toBeNull();
  expect(within(picker).queryByText(/Claude \(SDK\)|Claude \(CLI\)/)).toBeNull();

  const codexGroup = within(picker).getByRole("group", { name: "Codex" });
  const ollamaOption = within(codexGroup).getByRole("option", { name: /qwen3:0\.6b/ });
  expect(ollamaOption).toHaveTextContent("Ollama model");
  await user.click(ollamaOption);
  expect(pick).toHaveBeenCalledWith({ engine: "codex", model: "qwen3:0.6b" });
});

const kiro: EngineStatus = {
  id: "kiro",
  name: "Kiro",
  installed: true,
  capabilities: { managed: false },
} as EngineStatus;
const guarded: EngineStatus = {
  id: "codex",
  name: "Codex",
  installed: true,
  capabilities: { managed: true },
} as EngineStatus;
const unknown: EngineStatus = {
  id: "mystery",
  name: "Mystery",
  installed: true,
  capabilities: {},
} as EngineStatus;
const kiroCatalog: EngineModels = { ...catalog, engine: "kiro", models: [
  { id: "default", label: "Kiro Default", description: null, is_default: true, custom: false, options: [] },
] };
const mysteryCatalog: EngineModels = { ...catalog, engine: "mystery" };

async function openWith(engines: EngineStatus[], selected: { engine: string; model: string | null }) {
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={engines} selected={selected} onPick={vi.fn()} />);
  const trigger = screen.getByRole("button", { name: selected.model === "default" ? "Kiro Default Unmanaged" : "Small model" });
  await user.click(trigger);
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  return { picker, trigger };
}

it("shows the visible Unmanaged word on the trigger, the engine's chip and its list heading, and keeps the chip's accessible name", async () => {
  lists({ kiro: kiroCatalog, codex: catalog });
  const { picker, trigger } = await openWith([guarded, kiro], { engine: "kiro", model: "default" });
  expect(within(trigger).getByText("Unmanaged")).toBeVisible();
  const chip = within(picker).getByRole("button", { name: "Kiro (Unmanaged)" });
  expect(chip).toHaveTextContent("Unmanaged");
  expect(within(picker).getByRole("group", { name: "Kiro" })).toHaveTextContent("Unmanaged");
  expect(within(picker).getByRole("button", { name: "Codex" })).not.toHaveTextContent("Unmanaged");
});

it("draws no visible Unmanaged word for a managed engine or one whose service omits the flag", async () => {
  lists({ codex: catalog, mystery: mysteryCatalog });
  const { picker, trigger } = await openWith([guarded, unknown], { engine: "codex", model: "small" });
  expect(within(trigger).queryByText("Unmanaged")).toBeNull();
  expect(within(picker).queryByText("Unmanaged")).toBeNull();
  expect(within(picker).getByRole("button", { name: "Codex" })).toBeInTheDocument();
  expect(within(picker).getByRole("button", { name: "Mystery" })).toBeInTheDocument();
});

it("keeps the visible Unmanaged word at phone width, where the trigger ellipsis gives way to it", async () => {
  setViewportWidth(320);
  lists({ kiro: kiroCatalog, codex: catalog });
  const { picker, trigger } = await openWith([guarded, kiro], { engine: "kiro", model: "default" });
  expect(within(trigger).getByText("Unmanaged")).toBeVisible();
  expect(within(picker).getByRole("button", { name: "Kiro (Unmanaged)" })).toHaveTextContent("Unmanaged");
  const pickerCss = readFileSync(join(process.cwd(), "src/styles/model-picker.css"), "utf8");
  const baseCss = readFileSync(join(process.cwd(), "src/styles/base.css"), "utf8");
  expect(`${pickerCss}\n${baseCss}`).toMatch(/\.unmanaged-label\s*\{[^}]*flex:\s*none/);
  expect(pickerCss).toMatch(/\.unmanaged-label-chip\s*\{[^}]*white-space:\s*nowrap/);
});

it("renders ProviderLogo on trigger (14px), provider chips (14px), group headers (16px), and via Ollama pill (12px) only on proxied Ollama models", async () => {
  const codexWithOllama: EngineModels = {
    ...codex,
    models: [
      ...codex.models,
      { id: "ollama/qwen3:0.6b", label: "qwen3:0.6b", description: "Ollama model", is_default: false, custom: false, options: [] },
    ],
  };
  lists({ claude, codex: codexWithOllama });
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={two} selected={{ engine: "codex", model: "small" }} onPick={vi.fn()} />);

  const trigger = screen.getByRole("button", { name: "Small model" });
  const triggerLogo = trigger.querySelector("svg.provider-logo");
  expect(triggerLogo).toHaveAttribute("data-provider", "codex");
  expect(triggerLogo).toHaveAttribute("width", "14");
  expect(triggerLogo).toHaveAttribute("height", "14");

  await user.click(trigger);
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });

  // All chip stays text-only; provider chips render 14px logos.
  expect(within(picker).getByRole("button", { name: "All" }).querySelector("svg.provider-logo")).toBeNull();
  const claudeChipLogo = within(picker).getByRole("button", { name: "Claude" }).querySelector("svg.provider-logo");
  expect(claudeChipLogo).toHaveAttribute("data-provider", "claude");
  expect(claudeChipLogo).toHaveAttribute("width", "14");
  const codexChipLogo = within(picker).getByRole("button", { name: "Codex" }).querySelector("svg.provider-logo");
  expect(codexChipLogo).toHaveAttribute("data-provider", "codex");
  expect(codexChipLogo).toHaveAttribute("width", "14");

  // Group headers render 16px logos.
  const claudeGroup = within(picker).getByRole("group", { name: "Claude" });
  const claudeHeadLogo = claudeGroup.querySelector(".model-group-title svg.provider-logo");
  expect(claudeHeadLogo).toHaveAttribute("data-provider", "claude");
  expect(claudeHeadLogo).toHaveAttribute("width", "16");
  const codexGroup = within(picker).getByRole("group", { name: "Codex" });
  const codexHeadLogo = codexGroup.querySelector(".model-group-title svg.provider-logo");
  expect(codexHeadLogo).toHaveAttribute("data-provider", "codex");
  expect(codexHeadLogo).toHaveAttribute("width", "16");

  // Proxied Ollama model under Codex shows 12px Ollama via pill; standard Codex models do not.
  const ollamaOption = within(codexGroup).getByRole("option", { name: /qwen3:0\.6b/ });
  const viaPill = ollamaOption.querySelector(".model-via-pill");
  expect(viaPill).not.toBeNull();
  expect(viaPill).toHaveTextContent("via Ollama");
  const viaLogo = viaPill?.querySelector("svg.provider-logo");
  expect(viaLogo).toHaveAttribute("data-provider", "ollama");
  expect(viaLogo).toHaveAttribute("width", "12");

  const standardOption = within(codexGroup).getByRole("option", { name: /Small model/ });
  expect(standardOption.querySelector(".model-via-pill")).toBeNull();
});

it("renders DeepSeek Preview pill, deepseek ProviderLogo, and reasoning_effort tag for models exposing config:reasoning_effort", async () => {
  const deepseekEngine = {
    id: "deepseek",
    name: "DeepSeek",
    tier: "acp",
    installed: true,
    capabilities: { managed: true },
  } as EngineStatus;
  const deepseekModels: EngineModels = {
    ...catalog,
    engine: "deepseek",
    models: [
      {
        id: "deepseek-reasoner",
        label: "DeepSeek Reasoner",
        description: "Multi-step reasoning configured via dsh ACP options.",
        is_default: true,
        custom: false,
        options: [
          {
            id: "config:reasoning_effort",
            label: "Reasoning effort",
            values: [
              { id: "low", label: "Low", default: false },
              { id: "high", label: "High", default: true },
            ],
          },
        ],
      },
      {
        id: "deepseek-plain",
        label: "DeepSeek Plain",
        description: null,
        is_default: false,
        custom: false,
        options: [],
      },
    ],
  };
  lists({ codex, deepseek: deepseekModels });
  const user = userEvent.setup();
  render(
    <ModelPickerTrigger
      engines={[engines[0]!, deepseekEngine]}
      selected={{ engine: "deepseek", model: "deepseek-reasoner" }}
      onPick={vi.fn()}
    />,
  );

  const trigger = screen.getByRole("button", { name: "DeepSeek Reasoner" });
  expect(trigger.querySelector("svg.provider-logo")).toHaveAttribute("data-provider", "deepseek");

  await user.click(trigger);
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });

  const deepseekGroup = within(picker).getByRole("group", { name: "DeepSeek" });
  const groupLogo = deepseekGroup.querySelector(".model-group-title svg.provider-logo");
  expect(groupLogo).toHaveAttribute("data-provider", "deepseek");
  expect(deepseekGroup.querySelector(".model-preview-pill")).toHaveTextContent("Preview");

  const reasonerOption = within(deepseekGroup).getByRole("option", { name: /DeepSeek Reasoner/ });
  expect(reasonerOption.querySelector(".model-option-tag")).toHaveTextContent("Reasoning effort");
  expect(reasonerOption.textContent).not.toContain("reasoning_effort");

  const plainOption = within(deepseekGroup).getByRole("option", { name: /DeepSeek Plain/ });
  expect(plainOption.querySelector(".model-option-tag")).toBeNull();
});

it("renders reasoning_effort tag when config:reasoning_effort is exposed at the catalog level", async () => {
  const deepseekEngine = {
    id: "deepseek",
    name: "DeepSeek",
    tier: "acp",
    installed: true,
    capabilities: { managed: true },
  } as EngineStatus;
  const catalogLevelModels: EngineModels = {
    ...catalog,
    engine: "deepseek",
    models: [
      {
        id: "deepseek-chat",
        label: "DeepSeek Chat",
        description: null,
        is_default: true,
        custom: false,
        options: [],
      },
    ],
    options: [
      {
        id: "config:reasoning_effort",
        label: "reasoning_effort",
        values: [
          { id: "low", label: "Low", default: false },
          { id: "high", label: "High", default: true },
        ],
      },
    ],
  };
  lists({ codex, deepseek: catalogLevelModels });
  const user = userEvent.setup();
  render(
    <ModelPickerTrigger
      engines={[engines[0]!, deepseekEngine]}
      selected={{ engine: "deepseek", model: "deepseek-chat" }}
      onPick={vi.fn()}
    />,
  );

  await user.click(screen.getByRole("button", { name: "DeepSeek Chat" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  const deepseekGroup = within(picker).getByRole("group", { name: "DeepSeek" });
  const chatOption = within(deepseekGroup).getByRole("option", { name: /DeepSeek Chat/ });
  expect(chatOption.querySelector(".model-option-tag")).toHaveTextContent("Reasoning effort");
  expect(chatOption.textContent).not.toContain("reasoning_effort");
});

it("takes hidden models and order from the service catalog rather than browser-local preferences", async () => {
  const served: EngineModels = {
    ...catalog,
    models: [
      { id: "middle", label: "Middle model", description: null, is_default: false, custom: false, options: [] },
      { id: "small", label: "Small model", description: null, is_default: true, custom: false, options: [] },
      { id: "big", label: "Big model", description: null, is_default: false, custom: false, options: [] },
    ],
  };
  mock.setEngineModels("codex", served);
  mock.handle("PUT", "/api/preferences", { values: { hidden_models: ["codex:big"], model_order: ["codex:small"] } });
  await useModelStore.getState().reload("codex");
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={engines} selected={{ engine: "codex", model: "small" }} onPick={vi.fn()} />);
  await user.click(screen.getByRole("button", { name: "Small model" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  expect(within(picker).getAllByRole("option").map((option) => option.querySelector("b")?.textContent)).toEqual(["Small model", "Middle model"]);
  expect(within(picker).queryByRole("option", { name: /Big model/ })).toBeNull();
});

it("puts the model first on a narrow toolbar without changing its provider-qualified identifier", () => {
  const id = "opencode/deepseek-v4";
  lists({ codex: { ...catalog, models: [{ ...catalog.models[0]!, id, label: id }] } });
  render(<ModelPickerTrigger engines={engines} selected={{ engine: "codex", model: id }} onPick={vi.fn()} />);
  expect(screen.getByRole("button", { name: "deepseek-v4 · opencode" })).toHaveTextContent("deepseek-v4 · opencode");
});
