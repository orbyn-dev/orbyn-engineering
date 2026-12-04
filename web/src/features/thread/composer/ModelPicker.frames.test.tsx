import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { EngineModels, EngineStatus } from "../../../api/types";
import { createEngineHostMock } from "../../../../mock/engineHost";
import { useModelStore } from "../../../product/state/modelStore";
import { installMockFetch } from "../../../test-support";
import { setEngineHostApi, type HostRow } from "../../enginehost";
import { CLAUDE_CLI_NOTE, CLAUDE_SDK_NOTE } from "../../settings/providers/ClaudePathRows";
import { ModelPickerTrigger } from "./ModelPicker";

const engine = (id: string, name: string, patch: Partial<EngineStatus> = {}) =>
  ({ id, name, installed: true, auth: "logged_in", capabilities: { managed: true }, ...patch }) as EngineStatus;
const list = (id: string, models: [string, string, string][]): EngineModels => ({
  engine: id, source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: models.map(([modelId, label, description], at) => ({ id: modelId, label, description, is_default: at === 0, custom: false, options: [] })),
  options: [], agents: [], output_styles: [],
});
const claudeModels = list("claude", [
  ["opus", "Opus 5.5", "Deepest reasoning. Slower and uses more of your limit."],
  ["sonnet", "Sonnet 5.5", "Balanced for everyday coding."],
  ["haiku", "Haiku 5.5", "Fastest, for small and clear tasks."],
]);
const codexModels = list("codex", [
  ["gpt-5.2-codex", "GPT-5.2 Codex", "Strong at long edits across many files."],
  ["gpt-5.2-codex-mini", "GPT-5.2 Codex Mini", "Quick answers and small fixes."],
]);
const host: HostRow = { id: "claude", name: "Claude Code", state: "running", can_retry: false };
const engines = [engine("claude", "Claude Code"), engine("codex", "Codex")];

beforeEach(() => {
  const mock = installMockFetch();
  mock.setEngineModels("claude", claudeModels);
  mock.setEngineModels("codex", codexModels);
  useModelStore.setState({ byEngine: { claude: claudeModels, codex: codexModels }, loading: {}, errors: {} });
  setEngineHostApi(createEngineHostMock({ hosts: [host] }));
});
afterEach(() => {
  setEngineHostApi(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function open() {
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={engines} selected={{ engine: "claude", model: "opus" }} onPick={vi.fn()} />);
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)); });
  await user.click(screen.getByRole("button", { name: "Opus 5.5" }));
  const picker = within(await screen.findByRole("dialog", { name: "Choose a model" }));
  // The service's own model list lands after the first draw; wait for it so no update is left over.
  await waitFor(() => expect(picker.getAllByRole("option").length).toBeGreaterThan(6));
  await act(async () => { await new Promise((resolve) => setTimeout(resolve, 50)); });
  return picker;
}

const css = () => readFileSync(join(process.cwd(), "src/styles/model-picker.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

it("model-picker: draws the search, one chip per provider, Claude as two paths with their notes, and each model with its line", async () => {
  const picker = await open();
  expect(picker.getByRole("combobox", { name: "Search models" })).toBeVisible();
  expect(picker.getAllByRole("button").filter((button) => button.hasAttribute("aria-pressed")).map((chip) => chip.textContent))
    .toEqual(["All", "Claude (SDK)", "Claude (CLI)", "Codex"]);
  const sdk = picker.getByRole("group", { name: "Claude (SDK)" });
  const cli = picker.getByRole("group", { name: "Claude (CLI)" });
  expect(within(sdk).getByText("Ready")).toBeVisible();
  expect(within(sdk).getByText(CLAUDE_SDK_NOTE)).toBeVisible();
  expect(within(cli).getByText("Ready")).toBeVisible();
  expect(within(cli).getByText(CLAUDE_CLI_NOTE)).toBeVisible();
  for (const group of [sdk, cli]) {
    expect(within(group).getAllByRole("option").slice(0, 3).map((row) => row.querySelector("small")?.textContent)).toEqual([
      "Deepest reasoning. Slower and uses more of your limit.",
      "Balanced for everyday coding.",
      "Fastest, for small and clear tasks.",
    ]);
  }
  expect(within(picker.getByRole("group", { name: "Codex" })).getAllByRole("option").map((row) => row.querySelector("small")?.textContent)).toEqual([
    "Strong at long edits across many files.",
    "Quick answers and small fixes.",
  ]);
  // The current model is checked on the chosen path only, and the picker has no star, Favorites chip or number hint.
  expect(within(sdk).getByRole("option", { name: /Opus 5.5/ })).toHaveAttribute("aria-selected", "true");
  expect(within(cli).getByRole("option", { name: /Opus 5.5/ })).toHaveAttribute("aria-selected", "false");
  expect(picker.queryByRole("button", { name: /Favorites/ })).toBeNull();
  expect(screen.getByRole("dialog", { name: "Choose a model" })).toHaveClass("has-claude-paths");
});

it("model-picker-scroll-end: the list shows its top fade and no bottom fade at the end, with 8 px under the last row", async () => {
  const picker = await open();
  const rows = picker.getByRole("listbox", { name: "Models" });
  const frame = rows.parentElement!;
  Object.defineProperty(rows, "clientHeight", { configurable: true, value: 300 });
  Object.defineProperty(rows, "scrollHeight", { configurable: true, value: 600 });
  Object.defineProperty(rows, "scrollTop", { configurable: true, writable: true, value: 0 });
  fireEvent.scroll(rows);
  expect(frame).not.toHaveAttribute("data-above");
  expect(frame).toHaveAttribute("data-below", "true");
  rows.scrollTop = 300;
  fireEvent.scroll(rows);
  expect(frame).toHaveAttribute("data-above", "true");
  expect(frame).not.toHaveAttribute("data-below");
  expect(/\.model-rows \{([^}]*)\}/.exec(css())![1]).toMatch(/padding:\s*0 5px 8px/);
});

it("model-picker-narrow: keeps its chips on one scrolling row and is 320 px wide from 640 px down while Claude is listed", async () => {
  const picker = await open();
  const row = picker.getByRole("toolbar", { name: "Provider" });
  expect(row.parentElement).toHaveClass("model-chips-row");
  expect(row.querySelectorAll("button[aria-pressed]")).toHaveLength(4);
  expect(css()).toMatch(/@media \(max-width: 640px\)[\s\S]*\.model-picker\.has-claude-paths \{[^}]*width: min\(320px, calc\(100vw - 12px\)\)/);
  expect(css()).toMatch(/@media \(max-width: 640px\)[\s\S]*\.model-picker \{[^}]*width: min\(300px, calc\(100vw - 12px\)\)/);
});
