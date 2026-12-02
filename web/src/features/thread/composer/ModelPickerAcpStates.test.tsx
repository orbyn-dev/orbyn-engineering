import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { EngineModels, EngineStatus } from "../../../api/types";
import type { ProviderEntry } from "../../../generated/ProviderEntry";
import { useModelStore } from "../../../product/state/modelStore";
import { installMockFetch, setViewportWidth } from "../../../test-support";
import { setEngineHostApi } from "../../enginehost";
import { ModelPickerTrigger } from "./ModelPicker";

const AT = "2026-11-22T10:00:00Z";
const engine = (id: string, name: string, patch: Partial<EngineStatus> = {}) =>
  ({ id, name, tier: "acp", installed: true, auth: "not_applicable", sign_in_command: null, capabilities: { managed: false }, ...patch }) as EngineStatus;
const claude = { id: "claude", name: "Claude Code", tier: "native", installed: true, auth: "logged_in", capabilities: { managed: true } } as EngineStatus;
const models = (id: string): EngineModels => ({ engine: id, source: "engine", checked_at: "fixture", error: null, fallback: false,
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
  expect(within(signed).getAllByText("Signed out")).toHaveLength(2);
  expect(within(signed).queryByRole("button")).toBeNull();
  expect(within(group("GLM")).getByText("GLM isn't signed in. Sign in with its own app, then try again.")).toBeVisible();

  for (const [name, sentence] of [
    ["Factory Droid", "Couldn't run Factory Droid. The agent did not open a session."],
    ["Oh My Pi", "Couldn't run Oh My Pi. The agent did not answer its handshake."],
    ["Kimi Code", "Couldn't run Kimi Code. The agent did not open a session."],
  ] as const) {
    const row = group(name);
    expect(within(row).getAllByText("Start failed")).toHaveLength(2);
    // The service has no start route, so the row names Settings > Providers and offers no button that would only reread the status.
    expect(within(row).getByText(`${sentence} Open Settings > Providers to start it.`)).toBeVisible();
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
  expect(within(group("Oh My Pi")).getAllByText("Signed out")).toHaveLength(2);
  expect(within(group("Oh My Pi")).getByText("Oh My Pi isn't signed in. Sign in with its own app, then try again.")).toBeVisible();
  expect(within(group("Mistral Vibe")).getAllByText("Start failed")).toHaveLength(2);
  expect(within(group("Mistral Vibe")).getByText("Couldn't run Mistral Vibe. The agent did not open a session. Open Settings > Providers to start it.")).toBeVisible();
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
