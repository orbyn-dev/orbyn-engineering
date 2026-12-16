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

    await waitFor(() => expect(within(row("Codex")).getByText("Ready · session unverified")).toBeVisible());
    expect(within(row("Codex")).getByText("0.14.2 · found")).toBeVisible();
    expect(within(row("Codex")).getByText("Signed in · w•••@example.com")).toBeVisible();
    expect(within(row("Codex")).getByText("gpt-6-astra")).toBeVisible();
    expect(within(row("Codex")).getByText("Effort Medium (advertised)")).toBeVisible();

    expect(within(row("Claude Code")).getByText("Ready · session unverified")).toBeVisible();
    expect(within(row("Claude Code")).getByText("Sonnet 4.6")).toBeVisible();
    expect(within(row("Claude Code")).getByText("Effort High")).toBeVisible();

    expect(within(row("Pi")).getByText("Ready")).toBeVisible();
    expect(within(row("Pi")).getByText("example/atlas-coder-2")).toBeVisible();
    expect(within(row("Pi")).getByText("Thinking Off")).toBeVisible();

    // DeepSeek is bundled: the ready runtime has no account evidence, so the row says sign-in is not required.
    expect(within(row("DeepSeek Harness")).getByText("Ready")).toBeVisible();
    expect(within(row("DeepSeek Harness")).getByText("0.3.0-rc.2 · bundled")).toBeVisible();
    expect(within(row("DeepSeek Harness")).getByText("Sign-in not required")).toBeVisible();
    expect(within(row("DeepSeek Harness")).getByText("deepseek-chat")).toBeVisible();

    // Antigravity is installed but unusable: the first failing step is named instead of a model.
    await waitFor(() => expect(within(row("Antigravity")).getByText("Installed · not usable")).toBeVisible());
    expect(within(row("Antigravity")).getByText("Sign in required")).toBeVisible();
    expect(within(row("Antigravity")).getByText("First failing step: Authenticated")).toBeVisible();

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

    expect(screen.getByText("Readiness is shared")).toBeVisible();
    expect(screen.getByRole("button", { name: "See the shared record" })).toBeVisible();
    expect(screen.getByText("Installed is not usable")).toBeVisible();
    const callout = screen.getByText("Installed is not usable").closest(".pw-callout") as HTMLElement;
    expect(within(callout).getByRole("button", { name: "Open Antigravity" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Recheck all" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Add custom adapter" })).toBeVisible();
    // The per-scope in-use switch is kept on each row, labelled by engine name.
    expect(screen.getByRole("switch", { name: "Use Codex" })).toBeVisible();
  });

  it("providers-index: Recheck all asks the shared ledger for a fresh probe of the listed engines", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    await waitFor(() => expect(screen.getByRole("switch", { name: "Use Codex" })).toBeEnabled());
    await user.click(screen.getByRole("button", { name: "Recheck all" }));
    await waitFor(() => expect(wire().some((call) => call.path === "/api/engines/deepseek/readiness?refresh=true")).toBe(true));
  });
});

describe("selected harness", () => {
  it("provider-deepseek: bundled runtime, no Locate executable, five readiness steps, role capabilities and shared-record links", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    const heading = await openProvider(user, "DeepSeek Harness");
    expect(heading).toBeVisible();
    await waitFor(() => expect(screen.getAllByText("Ready").length).toBeGreaterThan(0));
    expect(await screen.findByText("Bundled runtime · Orbyn-owned ACP profile · Local service on this Mac")).toBeVisible();
    expect(screen.getByText((_, element) => element?.tagName === "P" && element.textContent === "First failing step: none. All five steps passed.")).toBeVisible();
    const caps = screen.getByRole("group", { name: "Role capabilities for DeepSeek Harness" });
    expect(within(caps).getAllByText("Supported").length).toBeGreaterThan(0);
    expect(within(caps).getByText("Unavailable")).toBeVisible();
    // DeepSeek's ACP runtime declares no mid-turn steer, so role fit is limited rather than all roles.
    expect(within(caps).getByText("Chat works · role limited")).toBeVisible();
    expect(screen.getByText("One capability at a time")).toBeVisible();
    // Bundled: no path picker anywhere; external dsh/PATH is never invoked.
    expect(screen.queryByRole("button", { name: "Locate executable" })).toBeNull();
    expect(screen.getByText("No Locate executable for DeepSeek Harness")).toBeVisible();
    expect(screen.getByText(/An external dsh on PATH, a saved path override or another app installation is ignored/)).toBeVisible();
    expect(screen.getByText("Execution host")).toBeVisible();
    expect(screen.getAllByText("Orbyn package (bundled)").length).toBeGreaterThan(0);

    // Recheck asks for a fresh probe; the record stays visible while it runs.
    await user.click(screen.getAllByRole("button", { name: "Recheck" })[0]!);
    await waitFor(() => expect(wire().some((call) => call.path === "/api/engines/deepseek/readiness?refresh=true")).toBe(true));
  });

  it("provider-deepseek-repair: missing bundled runtime fails at Installed and offers Repair Orbyn, never Locate executable", async () => {
    mock.reset("providers-repair");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    const heading = await openProvider(user, "DeepSeek Harness");
    expect(heading).toHaveTextContent("DeepSeek Harness · Repair");
    await waitFor(() => expect(screen.getAllByText("Not ready").length).toBeGreaterThan(0));
    expect(await screen.findByText(/Orbyn’s bundled DeepSeek runtime is missing\. Repair Orbyn to restore it\./)).toBeVisible();
    expect(screen.getAllByText("First failing step").length).toBeGreaterThan(0);
    expect(screen.getByText("What Repair Orbyn does")).toBeVisible();
    expect(screen.getByText(/Never runs an external installer, searches PATH, or falls back to a global DeepSeek CLI/)).toBeVisible();
    expect(screen.getByText("DeepSeek Harness can’t start a session")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Locate executable" })).toBeNull();
    expect(screen.getAllByRole("button", { name: "Copy diagnostics" }).length).toBeGreaterThan(0);

    await user.click(screen.getAllByRole("button", { name: "Repair Orbyn" })[0]!);
    const dialog = await screen.findByRole("dialog", { name: "Repair Orbyn" });
    expect(within(dialog).getByText(/Repairing Orbyn restores the signed Orbyn runtime/)).toBeVisible();
    expect(within(dialog).getByText(/No Orbyn update is ready to install on this computer yet/)).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Open app updates" })).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("provider-antigravity: installed-but-unusable names the chosen executable, first failing step, role capabilities and recovery", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Antigravity");
    await waitFor(() => expect(screen.getAllByText("Installed · not usable").length).toBeGreaterThan(0));
    expect(await screen.findByText(/External CLI · ~\/.local\/bin\/agy · v2\.4\.0/)).toBeVisible();
    expect(screen.getByText("Installed does not mean usable")).toBeVisible();
    expect(screen.getByText(/Session expired at 10:42\. Sign in again in your browser\./)).toBeVisible();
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
    const declared = screen.getByRole("group", { name: "Declared capabilities for Custom adapter" });
    expect(within(declared).getAllByText("Unconfirmed").length).toBeGreaterThan(0);
    expect(within(declared).getAllByText("Unknown").length).toBeGreaterThan(0);
    expect(within(declared).getAllByText("Unavailable").length).toBeGreaterThan(0);
    expect(screen.getByText("What Orbyn hides for this adapter")).toBeVisible();
    expect(screen.getByText(/No provider-native reasoning controls are declared/)).toBeVisible();
    expect(screen.getByText("No cost or usage claims")).toBeVisible();
    expect(screen.getByText(/Never runs an external installer|No paid traffic during discovery/)).toBeVisible();
    expect(screen.getAllByRole("button", { name: "Locate executable" }).length).toBeGreaterThan(0);
    expect(screen.queryByRole("button", { name: "Sign in" })).toBeNull();
    expect(screen.getByRole("button", { name: "Remove adapter" })).toBeVisible();
  });

  it("provider-config: ownership defaults to Orbyn-only and profile editing is truthfully unavailable", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "OpenCode");
    await openTab(user, "Config");
    expect(screen.getByText("Ownership is an explicit choice")).toBeVisible();
    const orbyn = screen.getByRole("radio", { name: /Orbyn-only defaults/ });
    const edit = screen.getByRole("radio", { name: /Edit supported profile/ });
    expect(orbyn).toBeChecked();
    expect(edit).not.toBeChecked();
    expect(screen.getByText("Editing a profile is not available from this service yet")).toBeVisible();
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Open profile file" })).toBeDisabled();
    expect(screen.getByText("If the file changes on disk")).toBeVisible();
    await user.click(edit);
    expect(screen.getByText(/This choice can’t be saved or previewed yet/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Preview changes" })).toBeDisabled();
    // No provider file is read or written by this screen.
    expect(wireWrites().filter((call) => call.path.includes("/config"))).toEqual([]);
  });

  it("provider-readiness-shared: one record page reads the same shared hook and names the surfaces that read it", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    await user.click(screen.getByRole("button", { name: "See the shared record" }));
    const heading = await screen.findByRole("heading", { name: "One readiness record" });
    await waitFor(() => expect(heading).toHaveFocus());
    await waitFor(() => expect(screen.getByText("Last probe")).toBeVisible());
    // The live record for the installed-but-unusable provider, shared with Settings.
    const card = screen.getByRole("region", { name: /Settings → Providers: Antigravity/ });
    expect(await within(card).findByText("Installed · not usable")).toBeVisible();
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
    await screen.findByRole("table", { name: "Providers" });
    await user.click(within(screen.getByRole("navigation", { name: "Providers" })).getByRole("button", { name: "Readiness states" }));
    const heading = await screen.findByRole("heading", { name: "Provider readiness states" });
    await waitFor(() => expect(heading).toHaveFocus());
    for (const title of ["Ready", "Stale or offline", "Expired session", "No models", "Incompatible executable", "Checking · one probe", "Chat works, role limited"]) {
      expect(screen.getAllByText(title).length).toBeGreaterThan(0);
    }
    expect(screen.getByText("Recovery actions are offered at the failing step")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "DeepSeek repair" }));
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
    expect(within(row("gpt-6-astra")).getByText("Effort Medium (advertised)")).toBeVisible();
    expect(within(row("gpt-6-mini")).getByText("Default: Low")).toBeVisible();
    expect(within(row("atlas-custom-1")).getByText("Custom ID")).toBeVisible();
    expect(within(row("atlas-custom-1")).getByText("Unverified")).toBeVisible();
    expect(within(row("atlas-custom-1")).getByText("Sent only after a successful request")).toBeVisible();
    expect(within(row("gpt-5-legacy")).getByText("Stale")).toBeVisible();
    expect(within(row("gpt-5-legacy")).getByText("Saved choice preserved")).toBeVisible();
    expect(within(row("gpt-5-legacy")).getByText("Ask for a replacement before sending")).toBeVisible();
    expect(screen.getByText("No silent Medium override")).toBeVisible();
    expect(screen.getByText("Stale and unavailable entries stay visible")).toBeVisible();
    expect(screen.getByText("Refresh does not spend tokens")).toBeVisible();
    expect(screen.getByText("Custom model IDs")).toBeVisible();
    expect(screen.queryByText("400,000")).toBeNull();
  });

  it("provider-claude: native effort readback, prompt modifiers kept separate and login/backend facts", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Claude Code");
    await openTab(user, "Behavior");
    const controls = await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    const effort = within(controls).getByText("Effort", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(effort).getByText("High")).toBeVisible();
    expect(within(effort).getByText("effort=high")).toBeVisible();
    // The capability matrix declares Claude's readback unconfirmed; the UI never presents it as confirmed.
    expect(within(effort).getByText("Unconfirmed")).toBeVisible();
    expect(screen.getByText("Unconfirmed is a visible state, not a failure")).toBeVisible();
    expect(screen.getByText("Effective source")).toBeVisible();
    expect(screen.getByText(/Claude Code’s own settings; precedence is not read by Orbyn/)).toBeVisible();
    const modifiers = screen.getByRole("table", { name: "Prompt modifiers" });
    const ultra = within(modifiers).getByText("ultracode", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(ultra).getByText("Prompt text")).toBeVisible();
    expect(within(ultra).getByText("Not reportable")).toBeVisible();
    expect(within(modifiers).getByText("ultrathink", { selector: "b" })).toBeVisible();
    expect(screen.getByText("Keep prompt modifiers separate from native settings")).toBeVisible();
  });

  it("provider-pi: provider and model pair, Off/Minimal preserved and an unavailable saved Max kept visible", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Pi");
    await openTab(user, "Behavior");
    expect(await screen.findByText("Saved choice Max isn’t offered for example/atlas-coder-2")).toBeVisible();
    expect(screen.getByText("Max (not offered)")).toBeVisible();
    expect(screen.getByText("Not sent — replacement requested")).toBeVisible();
    expect(screen.getByText("Provider and model are selected together; changing one re-reads the other.")).toBeVisible();
    expect(screen.getByText("Thinking for this model")).toBeVisible();
    const map = screen.getByRole("table", { name: "Thinking values per model" });
    expect(within(map).getByText(/Off · Minimal · Low · Medium · High/)).toBeVisible();
    expect(within(map).getAllByText(/Max excluded/).length).toBeGreaterThan(0);
    expect(screen.getByText("Default and Off are different")).toBeVisible();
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
    await waitFor(() => expect(screen.getByText("OPENAI_API_KEY is sent only to api.example.com. Changing the endpoint does not move the credential: Orbyn asks you to bind it explicitly before any request goes to the new address.")).toBeVisible());
    expect(screen.getByRole("heading", { name: "Work · compatible endpoint" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Personal · native login" })).toBeVisible();
    expect(screen.getByText("Orbyn secret store · OPENAI_API_KEY")).toBeVisible();
    expect(screen.getByText("https://api.example.com/v1")).toBeVisible();
    expect(screen.getByRole("heading", { name: "Add an account" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Native login" })).toBeVisible();
    expect(screen.getByRole("button", { name: "API key" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Compatible endpoint" })).toBeVisible();
    expect(screen.getByText("Not the same as the direct API")).toBeVisible();
    // Test connection is not available from this service yet and says so.
    expect(screen.getAllByRole("button", { name: "Test connection" })[0]).toBeDisabled();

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
    expect(wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/settings/preferences")).toEqual([]);

    // Bind explicitly: only then does the write move the endpoint.
    await user.click(screen.getByRole("button", { name: "Edit OpenCode · Work" }));
    const editor2 = await screen.findByRole("dialog", { name: "Edit OpenCode · Work" });
    const url2 = within(editor2).getByRole("textbox", { name: "Server URL" });
    await user.clear(url2);
    await user.type(url2, "https://gateway.example.com/v1");
    await user.click(within(editor2).getByRole("button", { name: "Save" }));
    const bind2 = await screen.findByRole("dialog", { name: "Send OPENAI_API_KEY to a new endpoint?" });
    await user.click(within(bind2).getByRole("button", { name: "Bind OPENAI_API_KEY to gateway.example.com" }));
    await waitFor(() => expect(instanceEntries().find((entry) => entry.id === "opencode_work")?.server_url).toBe("https://gateway.example.com/v1"));
    expect(wireWrites().some((call) => call.method === "PUT" && call.path === "/api/settings/preferences")).toBe(true);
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
    const controls = await screen.findByRole("table", { name: "Requested, sent and confirmed values" });
    const effort = within(controls).getByText("Thought level", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(effort).getByText("High")).toBeVisible();
    expect(within(effort).getByText("effort=high")).toBeVisible();
    expect(within(effort).getByText("Unconfirmed")).toBeVisible();
    expect(screen.getByText("A CLI command is not an ACP option")).toBeVisible();
    expect(screen.getByText(/ACP does not return the applied effort, so Orbyn shows Unconfirmed/)).toBeVisible();
    expect(screen.getByText("Effort is scoped to the current model")).toBeVisible();
    expect(screen.getByText("What this adapter does not declare")).toBeVisible();
  });
});
