import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { ScopedPreferencesResult } from "../../../../generated/ScopedPreferencesResult";
import { useConnection } from "../../../../product/state/connection";
import { useModelStore } from "../../../../product/state/modelStore";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { wire, wireWrites } from "../../../../wire.test-support";
import { ProvidersSection } from "../Providers";
import { RuntimeArea } from "./providerRuntimeArea";
import type { ReadinessRecord } from "./providerWorkspaceData";
import type { EngineStatus } from "../../../../api/types";

/** Settings → Providers against the committed provider frames (providers-index, provider-*, provider-readiness-*). */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("providers");
  useConnection.setState({ offline: false });
  await useWorkspace.getState().refreshEngines();
});
afterEach(() => {
  useConnection.setState({ offline: false });
});

const openProvider = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  await screen.findByRole("table", { name: "Providers" });
  await user.click(await screen.findByRole("button", { name }));
  return screen.findByRole("heading", { name: new RegExp(`^${name}`) });
};

const openTab = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  await user.click(await screen.findByRole("tab", { name }));
  return screen.findByRole("tabpanel");
};

const instanceEntries = () => {
  const read = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["provider_instances"] }).body as ScopedPreferencesResult;
  return (read.rows[0]?.value ?? []) as { id: string; server_url?: string }[];
};

describe("providers index", () => {
  it("providers-index: lists the six priority harnesses and the limited adapter with runtime, readiness, account and default model", async () => {
    render(<ProvidersSection />);
    const table = await screen.findByRole("table", { name: "Providers" });
    const row = (name: string) => within(table).getByRole("button", { name: `Open ${name}` }).closest("tr") as HTMLElement;

    await waitFor(() => expect(within(row("Codex")).getByText("Ready")).toBeVisible());
    expect(within(row("Codex")).getByText("0.14.2")).toBeVisible();
    expect(within(row("Codex")).getByText("Signed in · w•••@example.com")).toBeVisible();
    expect(within(row("Codex")).getByText("gpt-6-astra")).toBeVisible();
    expect(within(row("Codex")).getByText("Effort Medium")).toBeVisible();
    expect(row("Codex").querySelector(".pw-mark svg.provider-logo")).not.toBeNull();

    expect(within(row("Claude Code")).getByText("Ready")).toBeVisible();
    expect(within(row("Claude Code")).getByText("Sonnet 4.6")).toBeVisible();
    expect(within(row("Claude Code")).getByText("Effort High")).toBeVisible();

    expect(within(row("Pi")).getByText("Ready")).toBeVisible();
    expect(within(row("Pi")).getByText("example/atlas-coder-2")).toBeVisible();
    expect(within(row("Pi")).getByText("Thinking Off")).toBeVisible();

    // DeepSeek is an external CLI: the ready provider reports its connected built-in API key.
    expect(within(row("DeepSeek Harness")).getByText("Ready")).toBeVisible();
    expect(within(row("DeepSeek Harness")).getByText("0.3.0-rc.4")).toBeVisible();
    expect(within(row("DeepSeek Harness")).getByText("Connected")).toBeVisible();
    expect(within(row("DeepSeek Harness")).getByText("deepseek-chat")).toBeVisible();

    // Antigravity is installed but signed out: readiness, account and default model stay plain without raw step prefixes.
    await waitFor(() => expect(within(row("Antigravity")).getAllByText("Sign in required").length).toBeGreaterThan(0));
    expect(within(row("Antigravity")).queryByText(/First failing step/)).toBeNull();

    // OpenCode lists its accounts and is keyed by account: Work endpoint, Personal native login.
    expect(within(row("OpenCode")).getByText("Ready")).toBeVisible();
    expect(within(row("OpenCode")).getByText("Work · compatible endpoint")).toBeVisible();
    expect(within(row("OpenCode")).getByText("Personal · native login")).toBeVisible();
    expect(within(row("OpenCode")).getByText("Variant balanced")).toBeVisible();

    // The custom adapter claims only declared support.
    expect(within(row("Custom adapter")).getByText("Limited")).toBeVisible();
    expect(within(row("Custom adapter")).getByText("Declared only")).toBeVisible();
    expect(within(row("Custom adapter")).getByText("acme-default")).toBeVisible();
    expect(within(row("Custom adapter")).getByText("Default only · unverified")).toBeVisible();

    expect(screen.queryByText("Readiness is shared")).toBeNull();
    expect(screen.queryByText("Installed is not usable")).toBeNull();
    const nav = screen.getByRole("navigation", { name: "Providers" });
    expect(within(nav).queryByRole("button", { name: "Readiness states" })).toBeNull();
    expect(within(nav).queryByRole("button", { name: "Shared readiness record" })).toBeNull();
    const actions = document.querySelector("[data-pw-index-actions]") as HTMLElement;
    expect(within(actions).getByRole("button", { name: "Recheck" })).toBeVisible();
    expect(within(actions).getByRole("button", { name: "Add provider" })).toBeVisible();
    // The per-scope in-use switch is kept on each row, labelled by engine name.
    expect(screen.getByRole("switch", { name: "Use Codex" })).toBeVisible();
  });

  it("providers-index: Recheck asks the shared ledger for a fresh probe of the listed engines", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Codex" })).toBeEnabled());
    const actions = document.querySelector("[data-pw-index-actions]") as HTMLElement;
    await user.click(within(actions).getByRole("button", { name: "Recheck" }));
    await waitFor(() => expect(wire().some((call) => call.path === "/api/engines/deepseek/readiness?refresh=true")).toBe(true));
  });
});

describe("selected harness", () => {
  it("provider-host-os: names the host computer in the provider header copy", async () => {
    mock.patchInfo({ platform: "windows" });
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "DeepSeek Harness");
    expect(await screen.findByText("External CLI · 0.3.0-rc.4 · Local service on this Windows PC")).toBeVisible();
    expect(screen.queryByText(/Local service on this Mac/)).toBeNull();
  });

  it("provider-deepseek: external CLI runtime, five readiness steps, role capabilities and shared-record links", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    const heading = await openProvider(user, "DeepSeek Harness");
    expect(heading).toBeVisible();
    await waitFor(() => expect(screen.getAllByText("Ready").length).toBeGreaterThan(0));
    expect(await screen.findByText("External CLI · 0.3.0-rc.4 · Local service on this Mac")).toBeVisible();
    // Healthy Ready providers keep the 5-step Readiness checklist and probe strip inside the collapsed Runtime diagnostics disclosure.
    expect(screen.getByText((_, element) => element?.tagName === "P" && element.textContent === "First failing step: none. All five steps passed.")).not.toBeVisible();
    // A healthy external CLI shows Locate executable only when a step fails.
    expect(screen.queryByRole("button", { name: "Locate executable" })).toBeNull();
    // Readiness steps and role capabilities live inside the collapsed Runtime diagnostics disclosure.
    await user.click(screen.getByText("Runtime diagnostics", { selector: "summary" }));
    expect(screen.getByText((_, element) => element?.tagName === "P" && element.textContent === "First failing step: none. All five steps passed.")).toBeVisible();
    expect(screen.getByText(/Passed · Connected\./)).toBeVisible();
    const caps = screen.getByRole("group", { name: "Role capabilities for DeepSeek Harness" });
    expect(within(caps).getAllByText("Supported").length).toBeGreaterThan(0);
    expect(within(caps).getByText("Unavailable")).toBeVisible();
    // Backend truth: DeepSeek's ACP runtime declares no mid-turn steer, so role fit is limited.
    expect(within(caps).getByText("Chat works · role limited")).toBeVisible();
    expect(screen.getAllByText("Connected").length).toBeGreaterThan(0);
    expect(screen.getByText("Last good probe")).toBeVisible();
    expect(screen.getByText("Execution host")).toBeVisible();
    expect(screen.getAllByText("External executable").length).toBeGreaterThan(0);
    expect(screen.getAllByText("/opt/homebrew/bin/dsh").length).toBeGreaterThan(0);

    // Recheck asks for a fresh probe; the record stays visible while it runs.
    await user.click(screen.getAllByRole("button", { name: "Recheck" })[0]!);
    await waitFor(() => expect(wire().some((call) => call.path === "/api/engines/deepseek/readiness?refresh=true")).toBe(true));
  });

  it("provider-deepseek-missing: missing external dsh fails at Installed and offers Locate executable, not Repair Orbyn", async () => {
    mock.reset("providers-deepseek-missing");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    const heading = await openProvider(user, "DeepSeek Harness");
    expect(heading).toHaveTextContent("DeepSeek Harness");
    expect(heading).not.toHaveTextContent("Repair");
    await waitFor(() => expect(screen.getAllByText("Not ready").length).toBeGreaterThan(0));
    expect(await screen.findByText(/DeepSeek was not found\./)).toBeVisible();
    expect(screen.getAllByText("First failing step").length).toBeGreaterThan(0);
    expect(screen.queryByText("What Repair Orbyn does")).toBeNull();
    expect(screen.queryByRole("button", { name: "Repair Orbyn" })).toBeNull();
    expect(screen.queryByText("DeepSeek Harness can’t start a session")).toBeNull();
    // Core sets last_good_at only for a live probe with no failed stage; a failing provider records none.
    expect(screen.getAllByRole("button", { name: "Locate executable" }).length).toBeGreaterThan(0);
    await user.click(screen.getByText("Runtime diagnostics", { selector: "summary" }));
    expect(screen.getByText("Last good probe")).toBeVisible();
    expect(screen.getByText(/None recorded/)).toBeVisible();
    await user.click(screen.getAllByRole("button", { name: "Locate executable" })[0]!);
    const dialog = await screen.findByRole("dialog", { name: "Locate executable" });
    expect(within(dialog).getByText(/External executable/)).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("provider-antigravity: installed-but-unusable names the chosen executable, first failing step, role capabilities and recovery", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Antigravity");
    await waitFor(() => expect(screen.getAllByText("Sign in required").length).toBeGreaterThan(0));
    expect(await screen.findByText(/External CLI · ~\/.local\/bin\/agy · v2\.4\.0/)).toBeVisible();
    expect(screen.queryByText("Installed does not mean usable")).toBeNull();
    expect(screen.getByText(/Session expired at 10:42\. Sign in again in your browser\./)).toBeVisible();
    await user.click(screen.getByText("Runtime diagnostics", { selector: "summary" }));
    const caps = screen.getByRole("group", { name: "Role capabilities for Antigravity" });
    expect(within(caps).getAllByText("Declared · not verified").length).toBeGreaterThan(0);
    expect(within(caps).getByText("Crew unavailable until sign-in")).toBeVisible();
    expect(within(caps).getAllByText("Unavailable").length).toBeGreaterThan(0);
    expect(screen.getAllByRole("button", { name: "Locate executable" }).length).toBeGreaterThan(0);
    expect(screen.getAllByRole("button", { name: "Sign in" }).length).toBeGreaterThan(0);

    // Sign in lands on the Connections tab, where the provider's own sign-in panel lives.
    await user.click(screen.getAllByRole("button", { name: "Sign in" })[0]!);
    expect(await screen.findByRole("tab", { name: "Connections" })).toHaveAttribute("aria-selected", "true");
    expect(await screen.findByText("Sign in and connection")).toBeVisible();
    // Tabs use arrow keys and keep focus on the selected tab.
    const runtime = screen.getByRole("tab", { name: "Runtime" });
    runtime.focus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Connections" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Connections" })).toHaveFocus();

    // Escape returns to the index and restores focus to the provider navigation trigger.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.getByRole("button", { name: "Antigravity" })).toHaveFocus());
  });

  it("provider-unknown: the limited adapter shows declared capabilities only and hides undeclared controls", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Custom adapter");
    await waitFor(() => expect(screen.getAllByText("Limited").length).toBeGreaterThan(0));
    expect(screen.queryByRole("tab", { name: "Models" })).toBeNull();
    expect(screen.queryByRole("tab", { name: "Behavior" })).toBeNull();
    expect(screen.queryByRole("tab", { name: "Config" })).toBeNull();
    expect(screen.getByRole("tab", { name: "Runtime" })).toBeVisible();
    expect(screen.getByRole("tab", { name: "Connections" })).toBeVisible();
    expect(screen.getByRole("tab", { name: "Usage" })).toBeVisible();
    // Core's unknown() limited row (capabilities.rs) claims nothing: readback None, billing Unknown, usage Unavailable.
    const declared = screen.getByRole("group", { name: "Declared capabilities for Custom adapter" });
    expect(within(declared).getAllByText("None").length).toBeGreaterThan(0);
    expect(within(declared).getAllByText("Unknown").length).toBeGreaterThan(0);
    expect(within(declared).getAllByText("Unavailable").length).toBeGreaterThan(0);
    expect(screen.getByText(/Orbyn hasn’t verified the capabilities this adapter reports/)).toBeVisible();
    expect(screen.getByText("Usage and cost unavailable")).toBeVisible();
    expect(screen.getByText(/Your provider may still charge for requests/)).toBeVisible();
    expect(screen.getByText("Executable", { selector: "small" }).parentElement).toHaveTextContent("Executable~/bin/acme-agent");
    expect(screen.queryByText(/chosen by you/)).toBeNull();
    expect(screen.getByRole("button", { name: "Locate executable" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Recheck" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Sign in" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Refresh models" })).toBeNull();
    await user.click(screen.getByRole("button", { name: /^Remove (Custom adapter|adapter)$/ }));
    const dialog = await screen.findByRole("dialog", { name: "Remove Custom adapter?" });
    expect(dialog).toHaveTextContent("External installations and user data stay untouched.");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(dialog).not.toBeInTheDocument());
    expect(wireWrites().some((call) => call.method === "DELETE")).toBe(false);
  });

  it("provider-readiness-shared: one record page reads the same shared hook and names the surfaces that read it", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Antigravity");
    await openTab(user, "Config");
    await user.click((await screen.findAllByRole("button", { name: "Shared readiness record" }))[0]!);
    const heading = await screen.findByRole("heading", { name: "One readiness record" });
    await waitFor(() => expect(heading).toHaveFocus());
    await waitFor(() => expect(screen.getByText("Last probe")).toBeVisible());
    // The live record for the installed-but-unusable provider, shared with Settings.
    const card = screen.getByRole("region", { name: /Settings → Providers: Antigravity/ });
    expect(await within(card).findByText("Sign in required")).toBeVisible();
    expect(within(card).getByText(/First failing step/)).toBeVisible();
    expect(within(card).getByText("Authenticated")).toBeVisible();
    expect(within(card).getByRole("button", { name: "Sign in" })).toBeVisible();
    // Crew setup and the chat picker are wired to this same record (W2); the cards name them.
    expect(screen.getByRole("region", { name: "Crew setup readiness" })).toBeVisible();
    expect(screen.getByRole("region", { name: "Chat model picker readiness" })).toBeVisible();
    expect(screen.getByText("The record")).toBeVisible();
    expect(screen.getByText("One record, one probe")).toBeVisible();
  });

  it("provider-readiness-states: lists the reference readiness states and links to real provider pages", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "DeepSeek Harness");
    await openTab(user, "Config");
    await user.click((await screen.findAllByRole("button", { name: "Readiness states" }))[0]!);
    const heading = await screen.findByRole("heading", { name: "Provider readiness states" });
    await waitFor(() => expect(heading).toHaveFocus());
    for (const title of ["Ready", "Stale or offline", "Expired session", "No models", "Incompatible executable", "Checking · one probe", "Chat works, role limited"]) {
      expect(screen.getAllByText(title).length).toBeGreaterThan(0);
    }
    expect(screen.getByText("Recovery actions are offered at the failing step")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "DeepSeek failure" }));
    expect(await screen.findByRole("heading", { name: /^DeepSeek Harness/ })).toBeVisible();
    // Escape returns to the index, then focus lands on the provider navigation trigger.
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.getByRole("button", { name: "DeepSeek Harness" })).toHaveFocus());
  });
});

describe("models, behavior and connections", () => {
  it("provider-codex: live models per account, advertised defaults, custom ID unverified and stale choice preserved", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await openTab(user, "Models");
    const table = await screen.findByRole("table", { name: "Models for Codex" });
    const row = (name: string) => within(table).getByText(name, { selector: "b" }).closest("tr") as HTMLElement;
    await waitFor(() => expect(within(row("gpt-6-astra")).getByText("Default, Low, Medium, High, Max")).toBeVisible());
    expect(within(row("gpt-6-astra")).getByText("Default: Medium")).toBeVisible();
    expect(within(row("gpt-6-astra")).getByText("Codex · Default model")).toBeVisible();
    expect(within(row("gpt-6-astra")).getByText("Effort Medium")).toBeVisible();
    expect(within(row("gpt-6-mini")).getByText("Default: Low")).toBeVisible();
    expect(within(row("atlas-custom-1")).getByText("Custom ID")).toBeVisible();
    expect(within(row("atlas-custom-1")).getByText("Unverified")).toBeVisible();
    expect(within(row("atlas-custom-1")).getByText("Sent only after a successful request")).toBeVisible();
    expect(within(row("gpt-5-legacy")).getByText("Stale")).toBeVisible();
    expect(within(row("gpt-5-legacy")).getByText("Saved choice preserved")).toBeVisible();
    expect(within(row("gpt-5-legacy")).getByText("Ask for a replacement before sending")).toBeVisible();
    expect(screen.queryByText("Refresh does not spend tokens")).toBeNull();
    expect(screen.getByText("Custom model IDs")).toBeVisible();
    // ModelInfo carries only id/label/description/default/custom/options/input modalities/upgrade: no context limit
    // and no tool list. Context reads Unknown and Tools "not reported" rather than inventing 400,000 or Tools yes.
    expect(screen.queryByText("400,000")).toBeNull();
  });

  it("provider-claude: native effort readback, prompt modifiers kept separate and login/backend facts", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Claude Code");
    await openTab(user, "Behavior");
    await user.click(await screen.findByText("Resolution details", { selector: "summary" }));
    const controls = await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    const effort = within(controls).getByText("Effort", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(effort).getByText("High")).toBeVisible();
    expect(within(effort).getByText("effort=high")).toBeVisible();
    // The capability matrix declares Claude's readback unconfirmed; the UI never presents it as confirmed.
    expect(within(effort).getByText("Unconfirmed")).toBeVisible();
    expect(screen.getByText("Effective source")).toBeVisible();
    expect(screen.getByText(/Claude Code’s own settings; precedence is not read by Orbyn/)).toBeVisible();
    const modifiers = screen.getByRole("table", { name: "Prompt modifiers" });
    const ultra = within(modifiers).getByText("ultracode", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(ultra).getByText("Prompt text")).toBeVisible();
    expect(within(ultra).getByText("Not reportable")).toBeVisible();
    expect(within(modifiers).getByText("ultrathink", { selector: "b" })).toBeVisible();
    expect(screen.getByText("Keep prompt modifiers separate from native settings")).toBeVisible();

    // Config tab uses a clean "Config" heading rather than "Config ownership".
    await openTab(user, "Config");
    expect(await screen.findByRole("heading", { name: "Claude Code · Config" })).toBeVisible();

    // Connections tab keeps the base account card compact without the 6-field grid or defensive sign-in sentence.
    await openTab(user, "Connections");
    expect(screen.queryByText("Masked alias")).toBeNull();
    expect(screen.queryByText("Organization / project")).toBeNull();
    expect(screen.queryByText(/Orbyn shows the provider’s own sign-in command and never runs it/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Copy sign-in command" })).toBeNull();

    // Runtime tab on a signed-in healthy Ready provider hides Copy sign-in command and never flags an unknown session_startable step as failing.
    await openTab(user, "Runtime");
    expect(screen.queryByRole("button", { name: "Copy sign-in command" })).toBeNull();
    expect(screen.queryByText(/Failing at/)).toBeNull();
    await user.click(screen.getByText("Runtime diagnostics", { selector: "summary" }));
    expect(screen.queryByText("First failing step")).toBeNull();
    expect(screen.queryByText(/First failing step: Able to start a session/)).toBeNull();
  });

  it("provider-pi: provider and model pair, Off/Minimal preserved and an unavailable saved Max kept visible", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Pi");
    await openTab(user, "Behavior");
    expect(await screen.findByText("Saved choice Max isn’t offered for example/atlas-coder-2")).toBeVisible();
    await user.click(screen.getByText("Resolution details", { selector: "summary" }));
    expect(screen.getByText("Max (not offered)")).toBeVisible();
    expect(screen.getByText("Not sent — replacement requested")).toBeVisible();
    expect(screen.getByText("Provider and model are selected together; changing one re-reads the other.")).toBeVisible();
    expect(screen.getByText("Thinking for this model")).toBeVisible();
    const map = screen.getByRole("table", { name: "Thinking values per model" });
    expect(within(map).getByText(/Off · Minimal · Low · Medium · High/)).toBeVisible();
    expect(within(map).getAllByText(/Max excluded/).length).toBeGreaterThan(0);
    expect(screen.getByText("A pair change re-reads the map")).toBeVisible();
    // Off/Minimal are offered as their own values, never merged into Low.
    expect(screen.getByText(/Offered: Default, Off, Minimal, Low, Medium, High/)).toBeVisible();
  });

  it("provider-opencode: accounts are separate choices with endpoints and credential binding; changing an endpoint asks for explicit binding", async () => {
    mock.reset("providers-binding");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "OpenCode");
    await openTab(user, "Connections");
    // The binding comes from GET .../binding: saved alias, host and bound state, never a value.
    await waitFor(() => expect(screen.getByText("Bound to api.example.com · OPENAI_API_KEY")).toBeVisible());
    expect(screen.getByRole("heading", { name: "Work · compatible endpoint" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Personal · native login" })).toBeVisible();
    expect(screen.getByText("Orbyn secret store · OPENAI_API_KEY")).toBeVisible();
    expect(screen.getAllByText("https://api.example.com/v1").length).toBeGreaterThan(0);
    expect(screen.getByRole("heading", { name: "Add an account" })).toBeVisible();
    // OpenCode is already signed in and has no in-app sign-in card, so the empty Sign in section and dead Native login button are omitted.
    expect(screen.queryByRole("heading", { name: "Sign in and connection" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Native login" })).toBeNull();
    expect(screen.getByRole("button", { name: "API key" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Compatible endpoint" })).toBeVisible();

    // Test connection calls POST .../test: one empty GET plus the shared readiness probe, no prompt.
    const test = screen.getAllByRole("button", { name: "Test connection" })[0]!;
    expect(test).toBeEnabled();
    await user.click(test);
    expect(await screen.findByText(/Passed · models · .*Signed in and models are listed/)).toBeVisible();
    expect(screen.getByText(/No prompt or paid model traffic was sent/)).toBeVisible();
    const testCall = wireWrites().find((call) => call.method === "POST" && call.path === "/api/settings/provider-instances/opencode_work/test");
    expect(testCall).toBeDefined();

    // Change the endpoint: nothing is written until the credential is explicitly bound or the change is cancelled.
    await user.click(screen.getByRole("button", { name: "Edit OpenCode · Work" }));
    const editor = await screen.findByRole("dialog", { name: "Edit OpenCode · Work" });
    const url = within(editor).getByRole("textbox", { name: "Server URL" });
    await user.clear(url);
    await user.type(url, "https://gateway.example.com/v1");
    await user.click(within(editor).getByRole("button", { name: "Save" }));
    const bind = await screen.findByRole("dialog", { name: "Send OPENAI_API_KEY to a new endpoint?" });
    expect(within(bind).getByText(/is bound to api\.example\.com\. The new endpoint is gateway\.example\.com/)).toBeVisible();
    expect(within(bind).getByText("https://api.example.com/v1 · api.example.com")).toBeVisible();
    expect(within(bind).getByText("https://gateway.example.com/v1 · gateway.example.com")).toBeVisible();
    expect(within(bind).getByText("This account only; other accounts keep their bindings")).toBeVisible();
    expect(within(bind).getByText("None: binding sends no paid model traffic")).toBeVisible();
    expect(wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/settings/preferences")).toEqual([]);

    // Cancel keeps the saved endpoint and leaves the credential untouched.
    await user.click(within(bind).getByRole("button", { name: /Cancel · keep api\.example\.com/ }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(instanceEntries().find((entry) => entry.id === "opencode_work")?.server_url).toBe("https://api.example.com/v1");
    expect(wireWrites().some((call) => call.path.endsWith("/endpoint"))).toBe(false);

    // Bind explicitly: the endpoint moves through the service route with every saved alias and the list revision.
    await user.click(screen.getByRole("button", { name: "Edit OpenCode · Work" }));
    const editor2 = await screen.findByRole("dialog", { name: "Edit OpenCode · Work" });
    const url2 = within(editor2).getByRole("textbox", { name: "Server URL" });
    await user.clear(url2);
    await user.type(url2, "https://gateway.example.com/v1");
    await user.click(within(editor2).getByRole("button", { name: "Save" }));
    const bind2 = await screen.findByRole("dialog", { name: "Send OPENAI_API_KEY to a new endpoint?" });
    await user.click(within(bind2).getByRole("button", { name: "Bind OPENAI_API_KEY to gateway.example.com" }));
    await waitFor(() => expect(instanceEntries().find((entry) => entry.id === "opencode_work")?.server_url).toBe("https://gateway.example.com/v1"));
    const endpointWrite = wireWrites().find((call) => call.method === "PUT" && call.path === "/api/settings/provider-instances/opencode_work/endpoint");
    expect(endpointWrite?.body).toMatchObject({ endpoint: "https://gateway.example.com/v1", credential_aliases: ["OPENAI_API_KEY"] });
    expect(typeof (endpointWrite?.body as { expected_revision?: string }).expected_revision).toBe("string");
    expect(wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/settings/preferences")).toEqual([]);
    // The binding read after the move names the new host; the old binding is not silently replaced in the view.
    await waitFor(() => expect(screen.getByText("Bound to gateway.example.com · OPENAI_API_KEY")).toBeVisible());
  });

  it("provider-connection-binding: an unbound saved credential is withheld and can be rebound explicitly", async () => {
    mock.reset("providers-binding");
    const read = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["provider_instances"] }).body as ScopedPreferencesResult;
    const list = (read.rows[0]?.value ?? []) as { id: string; server_url?: string }[];
    // A direct preference write moved the endpoint without rebinding: the old binding stays at api.example.com.
    mock.handle("PUT", "/api/preferences", { values: { provider_instances: list.map((entry) => (entry.id === "opencode_work" ? { ...entry, server_url: "https://elsewhere.example.com/v1" } : entry)) } });
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "OpenCode");
    await openTab(user, "Connections");
    expect(await screen.findByText("Credential is not bound to this endpoint")).toBeVisible();
    expect(screen.getByText(/Needs rebind · saved OPENAI_API_KEY/)).toBeVisible();
    expect(screen.getByText(/stored for this account but is not bound to elsewhere\.example\.com/)).toBeVisible();

    // Test refuses with the service's binding error; nothing is sent to the endpoint.
    await user.click(screen.getAllByRole("button", { name: "Test connection" })[0]!);
    expect(await screen.findByText(/Rebind every saved credential before Orbyn uses it/)).toBeVisible();
    expect(wireWrites().some((call) => call.path.endsWith("/test"))).toBe(true);

    // Explicit rebind binds every saved alias to the current endpoint; the test then runs.
    await user.click(screen.getAllByRole("button", { name: "Rebind saved credentials" })[0]!);
    await waitFor(() => expect(screen.getByText("Bound to elsewhere.example.com · OPENAI_API_KEY")).toBeVisible());
    const rebind = wireWrites().find((call) => call.method === "POST" && call.path === "/api/settings/provider-instances/opencode_work/rebind");
    expect(rebind?.body).toMatchObject({ credential_aliases: ["OPENAI_API_KEY"] });
    await user.click(screen.getAllByRole("button", { name: "Test connection" })[0]!);
    expect(await screen.findByText(/Passed · models/)).toBeVisible();
  });

  it("provider-behavior-variant: a custom variant is sent as entered and reads Unconfirmed; variant is not effort", async () => {
    mock.reset("providers-variant");
    await useWorkspace.getState().refreshEngines();
    // Start from the variant scenario's model lists, not a list cached by an earlier test's account.
    await useModelStore.getState().reload("opencode_work");
    await useModelStore.getState().reload("opencode_personal");
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "OpenCode");
    await openTab(user, "Behavior");
    await user.click(await screen.findByText("Resolution details", { selector: "summary" }));
    const controls = await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    const variant = within(controls).getByText("Variant", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(variant).getByText("team-review (not offered)")).toBeVisible();
    expect(within(variant).getByText("effort=team-review")).toBeVisible();
    expect(within(variant).getByText("Unconfirmed")).toBeVisible();
    expect(screen.getByText("Custom variant ID")).toBeVisible();
    expect(screen.getByRole("button", { name: "Save variant" })).toBeDisabled();
    expect(screen.getByText("Controls and prices belong to the account")).toBeVisible();
    expect(screen.getByText("Variant is not effort")).toBeVisible();
    // The Work account and Personal account stay separate choices.
    expect(screen.getByRole("button", { name: "Work" })).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: "Personal" }));
    expect(screen.getByRole("button", { name: "Personal" })).toHaveAttribute("aria-pressed", "true");
  });

  it("provider-antigravity-behavior: effort is unconfirmed because ACP does not report it; a CLI command is not proof", async () => {
    mock.reset("providers-antigravity-behavior");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Antigravity");
    await openTab(user, "Behavior");
    await user.click(await screen.findByText("Resolution details", { selector: "summary" }));
    const controls = await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    // Core's matrix declares Antigravity readback Confirmed but option_id None. With no stable option id the applied
    // value cannot be read back, so the UI keeps Unconfirmed (lead decision; the design frame matches).
    const effort = within(controls).getByText("Thought level", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(effort).getByText("High")).toBeVisible();
    expect(within(effort).getByText("effort=high")).toBeVisible();
    expect(within(effort).getByText("Unconfirmed")).toBeVisible();
    expect(screen.getByText("A CLI command is not an ACP option")).toBeVisible();
    expect(screen.getByText(/ACP returns no stable option id, so Orbyn shows Unconfirmed even after a turn/)).toBeVisible();
    expect(screen.getByText("Effort is scoped to the current model")).toBeVisible();
    expect(screen.getByText("What this adapter does not declare")).toBeVisible();
  });

  it("ready runtime with unknown session_startable hides probe wall in diagnostics, omits failing-step flags and hides sign-in command when signed in", async () => {
    const user = userEvent.setup();
    const baseEngine = {
      id: "claude", name: "Claude Code", tier: "native", support: "supported", installed: true,
      auth: "logged_in", account: "sam@example.com", sign_in_command: "claude auth login",
      version: "2.1.0", path: "/usr/local/bin/claude",
    } as unknown as EngineStatus;
    const record: ReadinessRecord = {
      key: "claude:local", engine: "claude", host: "local", account: "sam@example.com",
      evidence: "live", probed_at: "2026-04-01T12:00:00Z", last_good_at: "2026-04-01T12:00:00Z", generation: 1n,
      runtime: { source: "external", version: "2.1.0", path: "/usr/local/bin/claude" },
      first_failing_step: "session_startable",
      actions: ["recheck"],
      stages: [
        { step: "runtime_installed", status: "ready" },
        { step: "runtime_reachable", status: "ready" },
        { step: "authenticated", status: "ready" },
        { step: "model_available", status: "ready" },
        { step: "session_startable", status: "unknown", detail: "No session has started yet." },
      ],
      role_capabilities: { follow_up: true, steer: true, stop: true, resume: true, skills: true },
    };
    const noop = () => {};
    const callbacks = {
      onRecheck: noop, onRefreshModels: noop, onSignIn: noop, onLocate: noop,
      onAddProvider: noop, onOpenStates: noop, onOpenShared: noop,
    };

    const { rerender } = render(
      <RuntimeArea
        engine={baseEngine}
        record={record}
        models={null}
        matrix={null}
        checking={false}
        error={null}
        offline={false}
        limited={false}
        status={{ label: "Ready", tone: "good", failing: "Able to start a session" }}
        {...callbacks}
      />,
    );

    expect(screen.queryByRole("button", { name: "Copy sign-in command" })).toBeNull();
    expect(screen.queryByText(/Failing at/)).toBeNull();
    expect(screen.getByRole("list", { name: "Readiness steps" })).not.toBeVisible();

    await user.click(screen.getByText("Runtime diagnostics", { selector: "summary" }));
    expect(screen.getByRole("list", { name: "Readiness steps" })).toBeVisible();
    expect(screen.queryByText("First failing step")).toBeNull();
    expect(screen.queryByText(/First failing step: Able to start a session/)).toBeNull();

    // When actually signed out, Copy sign-in command appears.
    rerender(
      <RuntimeArea
        engine={{ ...baseEngine, auth: "logged_out" }}
        record={{ ...record, first_failing_step: "authenticated" }}
        models={null}
        matrix={null}
        checking={false}
        error={null}
        offline={false}
        limited={false}
        status={{ label: "Sign in required", tone: "wait", failing: "Authenticated" }}
        {...callbacks}
      />,
    );
    expect(screen.getByRole("button", { name: "Copy sign-in command" })).toBeVisible();
  });
});
