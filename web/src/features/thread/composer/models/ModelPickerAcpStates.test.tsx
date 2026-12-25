import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import type { ProviderEntry } from "../../../../generated/ProviderEntry";
import { useModelStore } from "../../../../product/state/modelStore";
import { installMockFetch, setViewportWidth } from "../../../../test-support";
import { setEngineHostApi } from "../../../enginehost";
import { ModelPickerTrigger } from "./ModelPicker";

const AT = "2026-11-22T10:00:00Z";
const engine = (id: string, name: string, patch: Partial<EngineStatus> = {}) =>
  ({ id, name, tier: "acp", installed: true, auth: "not_applicable", sign_in_command: null, capabilities: { managed: false }, ...patch }) as EngineStatus;
const claude = { id: "claude", name: "Claude Code", tier: "native", installed: true, auth: "logged_in", capabilities: { managed: true } } as EngineStatus;
const models = (id: string): EngineModels => ({ favorites: [], engine: id, source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [{ id: `${id}-m`, label: `${id} model`, description: null, is_default: true, custom: false, options: [] }], options: [], agents: [], output_styles: [] });
const entry = (id: string, name: string, labels: ProviderEntry["labels"]): ProviderEntry => ({ id, name, group: "more", labels, registered: true, openable: false });

const signedOut = (message: string, patch: Partial<EngineStatus> = {}) => ({ auth: "logged_out" as const, start_issue: { kind: "signed_out" as const, message, at: AT }, ...patch });
const failed = (message: string) => ({ start_issue: { kind: "failed" as const, message, at: AT } });

/** The service's provider list answers with these entries; every other request goes to the sample service. */
function serveProviders(providers: ProviderEntry[] | null) {
  const inner = globalThis.fetch;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) =>
    String(input).startsWith("/api/providers")
      ? providers ? new Response(JSON.stringify({ providers }), { status: 200 }) : new Response("{}", { status: 500 })
      : inner(input, init)));
}

async function open(list: EngineStatus[]) {
  for (const e of list) useModelStore.setState((state) => ({ byEngine: { ...state.byEngine, [e.id]: models(e.id) } }));
  const user = userEvent.setup();
  render(<ModelPickerTrigger engines={list} selected={{ engine: "claude", model: "claude-m" }} onPick={vi.fn()} />);
  await user.click(screen.getByRole("button", { name: "claude model" }));
  return within(await screen.findByRole("dialog", { name: "Choose a model" }));
}

beforeEach(() => {
  const mock = installMockFetch();
  mock.handle("PUT", "/api/preferences", { values: { custom_models: [] } });
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
});
afterEach(() => {
  vi.restoreAllMocks();
  setEngineHostApi(null);
  vi.unstubAllGlobals();
});

const ALL_VERIFIED_LABELS = (rows: [string, string, boolean][]) => rows.map(([id, name, unmanaged]) => entry(id, name, unmanaged ? ["unmanaged", "not_verified"] : ["not_verified"]));

it("draws Signed out, Start failed and Not verified rows for ACP engines (frame acp-status-picker-states)", async () => {
  const kiro = engine("kiro", "Kiro", signedOut("Kiro isn't signed in. Run kiro-cli login, then try again.", { sign_in_command: "kiro-cli login" }));
  const droid = engine("droid", "Factory Droid", failed("Couldn't run Factory Droid. The agent did not open a session."));
  const omp = engine("omp", "Oh My Pi", failed("Couldn't run Oh My Pi. The agent did not answer its handshake."));
  const vibe = engine("mistral-vibe", "Mistral Vibe", { installed: false });
  const glm = engine("glm", "GLM", signedOut("GLM isn't signed in. Sign in with its own app, then try again."));
  const kimi = engine("kimi", "Kimi Code", { capabilities: { managed: true } as EngineStatus["capabilities"], ...failed("Couldn't run Kimi Code. The agent did not open a session.") });
  serveProviders(ALL_VERIFIED_LABELS([["kiro", "Kiro", true], ["droid", "Factory Droid", true], ["omp", "Oh My Pi", true], ["mistral-vibe", "Mistral Vibe", true], ["glm", "GLM", true], ["kimi", "Kimi Code", false]]));
  const picker = await open([claude, kiro, droid, omp, vibe, glm, kimi]);
  const group = (name: string) => picker.getByRole("group", { name });

  const signed = group("Kiro");
  expect(within(signed).getByText("Signed out", { selector: "b" })).toBeVisible();
  expect(within(signed).getByText("Kiro isn't signed in. Run kiro-cli login, then try again.")).toBeVisible();
  expect(within(signed).getAllByText("Signed out")).toHaveLength(1);
  expect(within(signed).queryByRole("button")).toBeNull();
  expect(within(group("GLM")).getByText("GLM isn't signed in. Sign in with its own app, then try again.")).toBeVisible();

  for (const [name, sentence] of [
    ["Factory Droid", "Couldn't run Factory Droid. The agent did not open a session."],
    ["Oh My Pi", "Couldn't run Oh My Pi. The agent did not answer its handshake."],
    ["Kimi Code", "Couldn't run Kimi Code. The agent did not open a session."],
  ] as const) {
    const row = group(name);
    expect(within(row).getAllByText("Start failed")).toHaveLength(1);
    expect(within(row).getByText(sentence)).toBeVisible();
    expect(within(row).queryByRole("button")).toBeNull();
  }

  // Not installed stays as built, beside the new rows.
  const missing = group("Mistral Vibe");
  expect(within(missing).getByText("mistral-vibe isn’t installed on this computer.")).toBeVisible();
  expect(within(missing).getByText("Not found")).toBeVisible();

  // Unmanaged then Not verified beside the name; Kimi Code asks, so it has Not verified alone. The label waits for the service's list.
  for (const name of ["Kiro", "Factory Droid", "Oh My Pi", "Mistral Vibe", "GLM"]) {
    expect(await within(group(name)).findByText("Not verified")).toBeVisible();
    expect(within(group(name)).getByText("Unmanaged")).toBeVisible();
  }
  expect(await within(group("Kimi Code")).findByText("Not verified")).toBeVisible();
  // The heading is hidden from a screen reader, so the group is described by the word.
  expect(group("Kiro")).toHaveAccessibleDescription("Not verified");
  expect(within(group("Kimi Code")).queryByText("Unmanaged")).toBeNull();

  // Nothing on a state row can be picked: no state engine lists a model.
  for (const id of ["kiro", "droid", "omp", "mistral-vibe", "glm", "kimi"]) expect(picker.queryByRole("option", { name: new RegExp(`${id} model`) })).toBeNull();
});

it("directs DeepSeek accounts to API keys and keeps external CLI sign-in commands", async () => {
  serveProviders([]);
  const picker = await open([
    claude,
    engine("deepseek", "DeepSeek Harness", { auth: "logged_out" }),
    engine("deepseek:work", "Work", signedOut("Sign in through its own CLI.", { sign_in_command: "dsh login" })),
    engine("kiro", "Kiro", { auth: "logged_out", sign_in_command: "kiro-cli login" }),
  ]);
  for (const name of ["DeepSeek Harness", "Work"]) {
    const row = within(picker.getByRole("group", { name }));
    expect(row.getByText("Signed out")).toBeVisible();
    expect(row.getByText("Check your API key in Settings → Providers → DeepSeek Harness → Connections.")).toBeVisible();
    expect(row.queryByText(/CLI|dsh login|own app/)).toBeNull();
  }
  expect(within(picker.getByRole("group", { name: "Kiro" })).getByText("Run kiro-cli login, then try again.")).toBeVisible();
});

it("draws the same rows at 640 px, with a mix of states (frame acp-status-picker-states-narrow)", async () => {
  setViewportWidth(640);
  const kiro = engine("kiro", "Kiro", { installed: false });
  const droid = engine("droid", "Factory Droid");
  const omp = engine("omp", "Oh My Pi", signedOut("Oh My Pi isn't signed in. Sign in with its own app, then try again."));
  const vibe = engine("mistral-vibe", "Mistral Vibe", failed("Couldn't run Mistral Vibe. The agent did not open a session."));
  const glm = engine("glm", "GLM");
  const kimi = engine("kimi", "Kimi Code", { capabilities: { managed: true } as EngineStatus["capabilities"] });
  serveProviders(ALL_VERIFIED_LABELS([["kiro", "Kiro", true], ["droid", "Factory Droid", true], ["omp", "Oh My Pi", true], ["mistral-vibe", "Mistral Vibe", true], ["glm", "GLM", true], ["kimi", "Kimi Code", false]]));
  const picker = await open([claude, kiro, droid, omp, vibe, glm, kimi]);
  const group = (name: string) => picker.getByRole("group", { name });

  expect(within(group("Kiro")).getByText("kiro isn’t installed on this computer.")).toBeVisible();
  expect(within(group("Oh My Pi")).getAllByText("Signed out")).toHaveLength(1);
  expect(within(group("Oh My Pi")).getByText("Oh My Pi isn't signed in. Sign in with its own app, then try again.")).toBeVisible();
  expect(within(group("Mistral Vibe")).getAllByText("Start failed")).toHaveLength(1);
  expect(within(group("Mistral Vibe")).getByText("Couldn't run Mistral Vibe. The agent did not open a session.")).toBeVisible();
  // The three ready engines list their model; the three states list none.
  for (const id of ["droid", "glm", "kimi"]) expect(picker.getByRole("option", { name: new RegExp(`${id} model`) })).toBeVisible();
  for (const id of ["kiro", "omp", "mistral-vibe"]) expect(picker.queryByRole("option", { name: new RegExp(`${id} model`) })).toBeNull();
  expect(await within(group("Factory Droid")).findByText("Not verified")).toBeVisible();
  expect(within(group("Factory Droid")).queryByText("Start failed")).toBeNull();
});

it("never draws Not verified when the service's provider list cannot be read", async () => {
  serveProviders(null);
  const picker = await open([claude, engine("kiro", "Kiro", failed("Couldn't run Kiro. The agent did not open a session."))]);
  expect(within(picker.getByRole("group", { name: "Kiro" })).getByText("Unmanaged")).toBeVisible();
  expect(picker.queryByText("Not verified")).toBeNull();
});

it("leaves a signed-out or failed engine that is not ACP alone, and an installed ACP engine that started cleanly keeps its models", async () => {
  serveProviders([]);
  const picker = await open([claude, engine("kimi", "Kimi Code", { capabilities: { managed: true } as EngineStatus["capabilities"] }), engine("codex", "Codex", { tier: "native", capabilities: { managed: true } as EngineStatus["capabilities"], ...failed("Couldn't run Codex.") })]);
  expect(picker.queryByText("Start failed")).toBeNull();
  // The clean ACP engine keeps its model; the failed native engine gets no ACP "Start failed" row from this change.
  expect(picker.getByRole("option", { name: /kimi model/ })).toBeVisible();
});

/** The engine picker of the engine frames: Claude as one group, then Codex, OpenCode, a signed-out Grok, Cursor and fx. */
async function drawEnginePicker() {
  // The picker loads each engine's models when it opens; answer with the fixture so a late load cannot replace the labels.
  vi.spyOn(api, "models").mockImplementation(async (id: string) => models(id));
  const managed = { managed: true } as EngineStatus["capabilities"];
  const codex = engine("codex", "Codex", { tier: "native", capabilities: managed });
  const opencode = engine("opencode", "OpenCode", { capabilities: managed });
  const grok = engine("grok", "Grok", signedOut("Grok isn't signed in. Sign in with its own app, then try again.", { capabilities: managed }));
  const cursor = engine("cursor", "Cursor", { capabilities: managed });
  const fx = engine("fx", "fx");
  serveProviders([entry("cursor", "Cursor", ["not_verified"]), entry("fx", "fx", ["unmanaged", "not_verified"]), entry("grok", "Grok", ["not_verified"])]);
  const picker = await open([claude, codex, opencode, grok, cursor, fx]);
  const group = (name: string) => picker.getByRole("group", { name });

  // One chip per engine, and the picker stays at its standard width even when Claude is listed.
  for (const name of ["All", "Claude", "Codex", "OpenCode", "Grok", "Cursor", "fx (Unmanaged)"]) {
    expect(picker.getByRole("button", { name })).toBeVisible();
  }
  // Claude lists its models cleanly under one heading with no Ready chip or helper note.
  const claudeGroup = group("Claude");
  expect(within(claudeGroup).queryByText("Ready")).toBeNull();
  expect(within(claudeGroup).getByRole("option", { name: /claude model/ })).toBeVisible();
  // The other engines list their models; a signed-out engine shows one state row in place of its models.
  expect(within(group("Codex")).getByRole("option", { name: /codex model/ })).toBeVisible();
  expect(await within(group("OpenCode")).findByRole("option", { name: /opencode model/ })).toBeVisible();
  expect(within(group("Grok")).getAllByText("Signed out").length).toBeGreaterThan(0);
  expect(within(group("Grok")).getByText("Grok isn't signed in. Sign in with its own app, then try again.")).toBeVisible();
  expect(within(group("Grok")).queryByRole("option")).toBeNull();
  // Cursor asks, so it carries Not verified alone; fx cannot ask, so it says Unmanaged first and Not verified second.
  expect(await within(group("Cursor")).findByText("Not verified")).toBeVisible();
  expect(within(group("Cursor")).queryByText("Unmanaged")).toBeNull();
  expect(await within(group("fx")).findByText("Not verified")).toBeVisible();
  expect(within(group("fx")).getByText("Unmanaged")).toBeVisible();
}

it("provider-picker: lists every engine with its state, Claude as one group, a signed-out engine as one state row", async () => {
  await drawEnginePicker();
});

it("provider-picker-narrow: keeps the same engines, states and notes in a 640 px window", async () => {
  setViewportWidth(640);
  await drawEnginePicker();
});

it("renders Gemini cleanly when installed and shows its not-installed gap row when missing", async () => {
  vi.spyOn(api, "models").mockImplementation(async (id: string) => models(id));
  const managed = { managed: true } as EngineStatus["capabilities"];
  serveProviders([entry("gemini", "Gemini", [])]);
  const installedPicker = await open([claude, engine("gemini", "Gemini", { capabilities: managed })]);
  const installedChip = installedPicker.getByRole("button", { name: "Gemini" });
  expect(installedChip).toBeVisible();
  expect(installedChip.querySelector("svg.provider-logo")).toHaveAttribute("data-provider", "gemini");
  const installedGroup = installedPicker.getByRole("group", { name: "Gemini" });
  expect(within(installedGroup).getByRole("option", { name: /gemini model/ })).toBeVisible();

  cleanup();
  const missingPicker = await open([claude, engine("gemini", "Gemini", { installed: false, capabilities: managed })]);
  const missingGroup = missingPicker.getByRole("group", { name: "Gemini" });
  expect(within(missingGroup).getByText("gemini isn’t installed on this computer.")).toBeVisible();
  expect(within(missingGroup).getByText("Not found")).toBeVisible();
  expect(within(missingGroup).queryByRole("option")).toBeNull();
});

it("collapses engine readiness rows outside the model listbox until reviewed (picker-readiness frames)", async () => {
  const view = await open([claude]);
  const listbox = view.getByRole("listbox", { name: "Models" });
  const review = await view.findByRole("button", { name: /1 provider issue/i });
  expect(review).toHaveAttribute("aria-expanded", "false");
  expect(view.queryByRole("status", { name: "Claude" })).toBeNull();
  const user = userEvent.setup();
  await user.tab();
  const all = view.getByRole("button", { name: "All" });
  expect(all).toHaveFocus();
  await user.tab();
  expect(review).toHaveFocus();
  await user.keyboard("{Enter}");
  const row = await view.findByRole("status", { name: "Claude" });
  expect(row).toHaveTextContent("Session start unverified");
  const recheck = within(row).getByRole("button", { name: "Recheck Claude" });
  expect(recheck).toBeEnabled();
  await user.tab();
  expect(recheck).toHaveFocus();
  await user.tab({ shift: true });
  expect(review).toHaveFocus();
  await user.tab({ shift: true });
  expect(all).toHaveFocus();
  expect(listbox.contains(row)).toBe(false);
  expect(row.closest(".model-readiness-list")).not.toBeNull();
});
