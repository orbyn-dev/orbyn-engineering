import { render, screen, waitFor, within } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import type { ScopedPreferencesResult } from "../../../../generated/ScopedPreferencesResult";
import type { HostRow } from "../../../enginehost";
import { setEngineHostApi } from "../../../enginehost";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { createEngineHostMock } from "../../../../../mock/engineHost";
import { installMockFetch } from "../../../../test-support";
import { wire } from "../../../../wire.test-support";
import { CLAUDE_CLI_NOTE, CLAUDE_SDK_NOTE } from "../../../settings/providers/ClaudePathRows";
import { ModelPickerTrigger } from "../models/ModelPicker";

const engine = (id: string, name: string, patch: Partial<EngineStatus> = {}) =>
  ({ id, name, installed: true, auth: "logged_in", capabilities: { managed: true }, ...patch }) as EngineStatus;
const catalog = (engineId: string): EngineModels => ({
  favorites: [],
  engine: engineId, source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [{ id: engineId === "claude" ? "opus" : "small", label: engineId === "claude" ? "Opus 5.5" : "Small model",
    description: null, is_default: true, custom: false, options: [] }],
  options: [], agents: [], output_styles: [],
});
const claudeCatalog: EngineModels = {
  ...catalog("claude"),
  models: [
    { id: "opus", label: "Opus 5.5", description: "Deepest reasoning.", is_default: true, custom: false, options: [] },
    { id: "sonnet", label: "Sonnet 5.5", description: null, is_default: false, custom: false, options: [] },
  ],
};
const codexCatalog = catalog("codex");
const engines = () => [engine("claude", "Claude Code"), engine("codex", "Codex")];
const host = (patch: Partial<HostRow>): HostRow => ({ id: "claude", name: "Claude Code", state: "running", can_retry: false, ...patch });

let mock: ReturnType<typeof installMockFetch>;
const putBodies = () => wire().filter((call) => call.method === "PUT" && call.path === "/api/settings/preferences").map((call) => call.body);

function seedClaudePath(value: "sdk" | "cli") {
  const before = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["claude_engine_path"] }).body as ScopedPreferencesResult;
  const saved = mock.handle("PUT", "/api/settings/preferences", {
    scope: {},
    membership_version: before.catalog.version,
    if_match: { claude_engine_path: before.rows[0]?.revision ?? "" },
    edits: { claude_engine_path: { op: "set", value } },
  });
  if (saved.status !== 200) throw new Error(`Failed to seed claude_engine_path=${value}`);
}

async function open(selected = { engine: "claude", model: "opus" }, onPick = vi.fn()) {
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={engines()} selected={selected} onPick={onPick} />);
  await user.click(screen.getByRole("button", { name: selected.model === "opus" ? "Opus 5.5" : "Small model" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  return { user, picker, onPick };
}

const group = (picker: HTMLElement, name: string) => within(picker).getByRole("group", { name });

beforeEach(() => {
  useUi.setState({ preferencesRevision: 0 });
  mock = installMockFetch();
  mock.setEngineModels("claude", claudeCatalog);
  mock.setEngineModels("codex", codexCatalog);
  useModelStore.setState({ byEngine: { claude: claudeCatalog, codex: codexCatalog }, loading: {}, errors: {} });
});
afterEach(() => {
  setEngineHostApi(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("draws a single Claude group without Ready/Running/Not started header chips or SDK/CLI helper notes", async () => {
  setEngineHostApi(createEngineHostMock({ hosts: [host({})] }));
  const { picker } = await open();
  expect(within(picker).getAllByRole("button").filter((button) => button.hasAttribute("aria-pressed")).map((tab) => tab.textContent))
    .toEqual(["All", "Claude", "Codex"]);
  expect(within(picker).getAllByRole("group").map((item) => item.getAttribute("aria-label"))).toEqual(["Claude", "Codex"]);
  const claudeGroup = group(picker, "Claude");
  expect(within(claudeGroup).getByRole("option", { name: /Opus 5.5/ })).toHaveAttribute("aria-selected", "true");
  expect(within(claudeGroup).queryByText(CLAUDE_SDK_NOTE)).toBeNull();
  expect(within(claudeGroup).queryByText(CLAUDE_CLI_NOTE)).toBeNull();
  expect(within(claudeGroup).queryByText("Ready")).toBeNull();
  expect(within(claudeGroup).queryByText("Running")).toBeNull();
  expect(within(claudeGroup).queryByText("Not started")).toBeNull();
});

it("uses the standard 380 px / 300 px picker width without has-claude-paths", async () => {
  setEngineHostApi(createEngineHostMock({ hosts: [host({})] }));
  const { picker } = await open();
  expect(picker).not.toHaveClass("has-claude-paths");
  const css = readFileSync(join(process.cwd(), "src/styles/model-picker.css"), "utf8");
  expect(css).not.toContain("has-claude-paths");
  expect(css).toMatch(/\.model-picker \{[^}]*width: min\(380px, calc\(100vw - 12px\)\)/);
  expect(css).toMatch(/@media \(max-width: 640px\)[\s\S]*\.model-picker \{[^}]*width: min\(300px, calc\(100vw - 12px\)\)/);
});

it("keeps Claude models pickable under cli even while the SDK host is down", async () => {
  seedClaudePath("cli");
  setEngineHostApi(createEngineHostMock({ hosts: [host({ state: "cant_start", can_retry: true, detail: "The engine host is unavailable." })] }));
  const pick = vi.fn();
  const { user, picker } = await open(undefined, pick);
  const claudeGroup = await waitFor(() => {
    const g = group(picker, "Claude");
    expect(within(g).getAllByRole("option")).toHaveLength(2);
    return g;
  });
  await user.click(within(claudeGroup).getByRole("option", { name: /Sonnet 5.5/ }));
  expect(pick).toHaveBeenCalledWith({ engine: "claude", model: "sonnet" });
  expect(putBodies()).toHaveLength(0);
});

it("shows Not found with Check again when Claude is not installed", async () => {
  setEngineHostApi(createEngineHostMock({ hosts: [host({})] }));
  const user = userEvent.setup();
  const list = [engine("claude", "Claude Code", { installed: false }), engine("codex", "Codex")];
  render(<ModelPickerTrigger engines={list} selected={{ engine: "claude", model: "opus" }} onPick={vi.fn()} />);
  await user.click(screen.getByRole("button", { name: "Opus 5.5" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  const row = group(picker, "Claude");
  expect(within(row).getByText("Not found")).toBeVisible();
  expect(within(row).getByText("Not installed")).toBeVisible();
  expect(within(row).getByText("claude isn’t installed on this computer.")).toBeVisible();
  expect(within(row).getByRole("button", { name: "Check again" })).toBeVisible();
  expect(within(row).queryAllByRole("option")).toHaveLength(0);
  await user.click(within(row).getByRole("button", { name: "Check again" }));
  await waitFor(() => expect(wire().filter((call) => call.method === "POST" && call.path === "/api/engines/refresh")).toHaveLength(1));
});

it("shows Signed out in the Claude group with no action", async () => {
  setEngineHostApi(createEngineHostMock({ hosts: [host({})] }));
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={[engine("claude", "Claude Code", { auth: "logged_out" })]} selected={{ engine: "claude", model: "opus" }} onPick={vi.fn()} />);
  await user.click(screen.getByRole("button", { name: "Opus 5.5" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  const row = group(picker, "Claude");
  expect(within(row).getAllByText("Signed out").length).toBeGreaterThan(0);
  expect(within(row).getByText("Sign in to Claude Code in a terminal, then try again.")).toBeVisible();
  expect(within(row).queryByRole("button", { name: "Check again" })).toBeNull();
});

it("shows Use Claude (CLI) and Try again when the SDK host can't start, and Use Claude (CLI) switches to cli and immediately reveals Claude models", async () => {
  const reason = "The engine host is unavailable after repeated failures: the engine host closed its output";
  const hostMock = createEngineHostMock({
    delayMs: 10,
    hosts: [host({ state: "cant_start", can_retry: true, detail: reason,
      last_error: { message: "The engine host closed its output", causes: [] } })],
  });
  setEngineHostApi(hostMock);
  const { user, picker } = await open();
  const claudeGroup = group(picker, "Claude");
  expect(within(claudeGroup).getByText(reason)).toBeVisible();
  expect(within(claudeGroup).getByText("Can’t start")).toBeVisible();
  expect(within(claudeGroup).getByRole("button", { name: "Use Claude (CLI)" })).toBeVisible();
  expect(within(claudeGroup).getByRole("button", { name: "Try again" })).toBeVisible();
  expect(within(claudeGroup).queryAllByRole("option")).toHaveLength(0);

  await user.dblClick(within(claudeGroup).getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(hostMock.writes).toEqual(["retry:claude"]));
  await waitFor(() => expect(within(claudeGroup).getByRole("button", { name: "Use Claude (CLI)" })).toBeEnabled());

  await user.click(within(claudeGroup).getByRole("button", { name: "Use Claude (CLI)" }));
  await waitFor(() => expect(putBodies()).toEqual([expect.objectContaining({ edits: { claude_engine_path: { op: "set", value: "cli" } } })]));
  await waitFor(() => expect(within(group(picker, "Claude")).getAllByRole("option")).toHaveLength(2));
  expect(within(group(picker, "Claude")).queryByRole("button", { name: "Use Claude (CLI)" })).toBeNull();
});

it("shows Use Claude (CLI) only while the host is restarting", async () => {
  setEngineHostApi(createEngineHostMock({ hosts: [host({ state: "restarting", detail: "The engine host stopped and is restarting." })] }));
  const { picker } = await open();
  expect(within(picker).getByText("The engine host stopped and is restarting.")).toBeVisible();
  expect(within(picker).getByRole("button", { name: "Use Claude (CLI)" })).toBeVisible();
  expect(within(picker).queryByRole("button", { name: "Try again" })).toBeNull();
});

it("shows the mismatch sentence with Update Orbyn when an update is ready and Use Claude (CLI)", async () => {
  useWorkspace.setState({ updates: { data: { app: { phase: "ready", can_apply: true, release_id: "release-1", operation: 3 } } as never, error: null, loading: false } });
  setEngineHostApi(createEngineHostMock({ hosts: [host({ state: "version_mismatch", protocol: 2, app_protocol: 1,
    detail: "The engine host does not match this app version (app protocol 1, host protocol 2). Update Orbyn." })] }));
  const { user, picker } = await open();
  expect(within(picker).getByText("The engine host does not match this app version (app protocol 1, host protocol 2). Update Orbyn.")).toBeVisible();
  expect(within(picker).getByRole("button", { name: "Use Claude (CLI)" })).toBeVisible();
  await user.click(within(picker).getByRole("button", { name: "Update Orbyn" }));
  await waitFor(() => expect(wire().filter((call) => call.method === "POST" && call.path.startsWith("/api/updates"))).toEqual([expect.objectContaining({ body: { release_id: "release-1", operation: 3 } })]));
});
