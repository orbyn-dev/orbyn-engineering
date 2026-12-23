import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { AcpRegistryEntry, EngineStatus, ProviderEntry, ProviderList } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { holdFetch, wireWrites } from "../../../wire.test-support";
import { AddProviderView } from "./AddEngineView";
import { ProvidersSection } from "./Providers";

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ offline: false, remote: false });
  window.location.hash = "";
});

afterEach(() => {
  vi.restoreAllMocks();
});

const makeEngine = (patch: Partial<EngineStatus>): EngineStatus =>
  ({
    id: "claude",
    name: "Claude Code",
    tier: "native",
    installed: true,
    path: "/opt/homebrew/bin/claude",
    version: "2.1.318",
    auth: "logged_in",
    latest: null,
    support: "tested",
    update_command: null,
    sign_in_command: null,
    updating: false,
    problem: null,
    capabilities: { managed: true, approvals: true },
    ...patch,
  }) as unknown as EngineStatus;

const makeEntry = (patch: Partial<ProviderEntry>): ProviderEntry => ({
  id: "claude",
  name: "Claude Code",
  group: "in_use",
  labels: [],
  registered: true,
  openable: true,
  ...patch,
});

function stubRegistry(entries: AcpRegistryEntry[], installFailure?: { id: string; message: string }) {
  const base = fetch;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.startsWith("/api/acp/registry?")) {
        return new Response(JSON.stringify(entries), { status: 200 });
      }
      if (installFailure && init?.method === "POST" && url === `/api/acp/registry/${installFailure.id}`) {
        return new Response(
          JSON.stringify({ code: "unsupported", message: installFailure.message }),
          { status: 422, headers: { "Content-Type": "application/json" } },
        );
      }
      return base(input, init);
    }),
  );
}

describe("engine-new-list: Settings › Providers › Add provider", () => {
  it("lists detected engines and all 12 supported families with Found, Needs sign-in, Start failed, Not found, Not installed, and Custom pills without Planned or modals", async () => {
    const engines = [
      makeEngine({ id: "opencode", name: "OpenCode", tier: "acp", version: "2.2.5", path: "/usr/local/bin/opencode" }),
      makeEngine({
        id: "kiro",
        name: "Kiro",
        tier: "acp",
        installed: true,
        auth: "logged_out",
        sign_in_command: "kiro-cli login",
        start_issue: { kind: "signed_out", message: "Kiro isn't signed in. Run kiro-cli login, then try again.", at: "2026-12-06T10:00:00Z" },
      }),
      makeEngine({
        id: "mistral-vibe",
        name: "Mistral Vibe",
        tier: "acp",
        installed: true,
        auth: "not_applicable",
        start_issue: { kind: "failed", message: "Couldn't run Mistral Vibe. The agent did not open a session.", at: "2026-12-06T10:00:00Z" },
      }),
      makeEngine({ id: "glm", name: "GLM", tier: "acp", installed: false, path: null, version: null }),
    ];
    useWorkspace.setState({ engines: { data: engines, error: null, loading: false } });
    stubRegistry([]);

    const catalog: ProviderList = {
      providers: [
        makeEntry({ id: "opencode", name: "OpenCode", group: "in_use", labels: [], openable: true }),
        makeEntry({ id: "kiro", name: "Kiro", group: "more", labels: ["signed_out", "unmanaged", "not_verified"], openable: false }),
        makeEntry({ id: "mistral-vibe", name: "Mistral Vibe", group: "more", labels: ["start_failed", "unmanaged", "not_verified"], openable: false }),
        makeEntry({ id: "glm", name: "GLM", group: "not_found", labels: ["not_found"], openable: false }),
        makeEntry({
          id: "pi",
          name: "Pi",
          group: "planned",
          labels: ["planned"],
          registered: false,
          openable: false,
          note: "Pi speaks its own protocol, not ACP. Orbyn has no driver for it yet.",
        }),
        makeEntry({
          id: "muse",
          name: "Muse Code",
          group: "planned",
          labels: ["planned"],
          registered: false,
          openable: false,
          note: "Muse Code speaks its own protocol, not ACP. Orbyn has no driver for it yet.",
        }),
      ],
    };

    const onAddInstance = vi.fn();
    const onAddLocalAcp = vi.fn();
    const user = userEvent.setup();
    render(
      <AddProviderView
        onBack={() => undefined}
        onOpen={() => undefined}
        onAddInstance={onAddInstance}
        onAddLocalAcp={onAddLocalAcp}
        catalogOverride={catalog}
      />,
    );

    expect(screen.getByRole("heading", { name: "Add provider" })).toBeVisible();
    const table = await screen.findByRole("table", { name: "Add provider" });
    const providersGroup = within(table).getByRole("rowgroup", { name: "Providers" });
    const rowOf = (name: string) => within(providersGroup).getByText(name, { selector: ".name" }).closest("[role=row]") as HTMLElement;

    expect(within(rowOf("OpenCode")).getByText("Found", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(within(rowOf("OpenCode")).getByRole("button", { name: "Open" })).toBeVisible();
    expect(within(rowOf("OpenCode")).getByRole("button", { name: "Add instance for OpenCode" })).toBeVisible();

    const kiroRow = rowOf("Kiro");
    expect(within(kiroRow).getByText("Needs sign-in", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(within(kiroRow).getByText("kiro-cli login")).toBeVisible();
    expect(within(kiroRow).getByText("Unmanaged")).toBeVisible();
    expect(within(kiroRow).getByText("Not verified")).toBeVisible();

    const vibeRow = rowOf("Mistral Vibe");
    expect(within(vibeRow).getByText("Start failed", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(within(vibeRow).getByRole("alert")).toHaveTextContent("Couldn't run Mistral Vibe. The agent did not open a session.");

    const glmRow = rowOf("GLM");
    expect(within(glmRow).getByText("Not found", { selector: ".native-status-pill-label" })).toBeVisible();

    for (const family of ["Claude", "Codex", "OpenCode", "Cursor", "Pi", "Kiro", "Muse", "FX", "Custom local ACP command", "Antigravity", "Grok", "Gemini", "DeepSeek"]) {
      expect(within(providersGroup).getByText(family, { selector: ".name" })).toBeVisible();
    }
    const geminiRow = rowOf("Gemini");
    expect(geminiRow.querySelector("svg.provider-logo")).toHaveAttribute("data-provider", "gemini");
    expect(within(geminiRow).getByText("brew install gemini-cli")).toBeVisible();
    expect(within(geminiRow).getByText(/Run gemini to sign in with Google; Orbyn never stores Google credentials\./)).toBeVisible();
    expect(within(rowOf("DeepSeek")).getByText("Preview", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(within(rowOf("Pi")).getByText("Not installed", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(within(rowOf("Pi")).queryByText(/brew install gemini-cli/)).toBeNull();
    expect(within(rowOf("Muse")).getByText("Not installed", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(within(rowOf("Custom local ACP command")).getByText("Custom", { selector: ".native-status-pill-label" })).toBeVisible();

    expect(within(table).queryByRole("rowgroup", { name: "Not built yet" })).toBeNull();
    expect(within(table).queryByText("Planned")).toBeNull();
    expect(within(table).queryByText("Not built yet")).toBeNull();

    await user.click(within(rowOf("OpenCode")).getByRole("button", { name: "Add instance for OpenCode" }));
    expect(onAddInstance).toHaveBeenCalledWith(engines[0]);
    await user.click(within(rowOf("Custom local ACP command")).getByRole("button", { name: "Add custom command" }));
    expect(onAddLocalAcp).toHaveBeenCalledTimes(1);

    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("renders registry install errors inline in the row without opening any modal", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ engines: { data: [makeEngine({})], error: null, loading: false } });
    const entries: AcpRegistryEntry[] = [
      { id: "kimi", name: "Kimi Code", version: "1.0.0", description: "Kimi CLI", installable: ["binary"], engine: null },
      { id: "vibe", name: "Mistral Vibe", version: "1.0.0", description: "Vibe CLI", installable: ["uvx"], engine: null },
      { id: "manual", name: "Custom Agent", version: "1.0.0", description: "Manual only", installable: [], engine: null },
    ];
    stubRegistry(entries, { id: "kimi", message: "That agent's archive does not match its digest, so it was not installed." });

    render(<AddProviderView onBack={() => undefined} onOpen={() => undefined} catalogOverride={{ providers: [] }} />);

    const table = await screen.findByRole("table", { name: "Add provider" });
    const registryGroup = await within(table).findByRole("rowgroup", { name: "ACP registry" });
    const kimiRow = within(registryGroup).getByText("Kimi Code", { selector: ".name" }).closest("[role=row]") as HTMLElement;
    expect(within(kimiRow).getByText("Not found", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(within(kimiRow).getByText("Binary", { selector: ".native-status-pill-label" })).toBeVisible();

    const manualRow = within(registryGroup).getByText("Custom Agent", { selector: ".name" }).closest("[role=row]") as HTMLElement;
    expect(within(manualRow).getByText("Not available", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(within(manualRow).queryByRole("button")).toBeNull();

    await user.click(within(kimiRow).getByRole("button", { name: "Install Kimi Code" }));

    expect(await within(kimiRow).findByRole("alert")).toHaveTextContent(
      "That agent's archive does not match its digest, so it was not installed.",
    );
    expect(within(kimiRow).getByText("Error", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("opens Add provider from ProvidersSection and returns cleanly with BackBar", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ engines: { data: [makeEngine({})], error: null, loading: false } });
    mock.setEngines([makeEngine({})]);

    render(<ProvidersSection />);

    await user.click(await screen.findByRole("button", { name: "Add provider" }));
    expect(await screen.findByRole("heading", { name: "Add provider" })).toBeVisible();
    const providersGroup = await screen.findByRole("rowgroup", { name: "Providers" });
    expect(providersGroup).toBeVisible();
    expect(await screen.findByRole("rowgroup", { name: "ACP registry" })).toBeVisible();
    expect(within(providersGroup).getByText("Pi", { selector: ".name" })).toBeVisible();
    expect(screen.queryByRole("rowgroup", { name: "Not built yet" })).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
    expect(screen.queryByText("Not built yet")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Providers" }));
    expect(await screen.findByRole("table", { name: "Providers" })).toBeVisible();
  });

  it("installs a registry engine inline and filters rows via search", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ engines: { data: [makeEngine({})], error: null, loading: false } });

    render(<AddProviderView onBack={() => undefined} onOpen={() => undefined} catalogOverride={{ providers: [] }} />);

    const table = await screen.findByRole("table", { name: "Add provider" });
    await user.click(within(table).getByRole("button", { name: "Install Kimi Code" }));
    await waitFor(() =>
      expect(wireWrites()).toContainEqual({
        method: "POST",
        path: "/api/acp/registry/kimi",
        body: { distribution: "binary" },
      }),
    );

    const search = screen.getByRole("textbox", { name: "Search providers" });
    await user.type(search, "zzz-no-match");
    expect(await screen.findByText("No provider matches “zzz-no-match”")).toBeVisible();
  });

  it("omits unregistered planned entries even when they carry a planned label outside group planned", async () => {
    useWorkspace.setState({ engines: { data: [makeEngine({})], error: null, loading: false } });
    stubRegistry([]);
    const catalog: ProviderList = {
      providers: [
        makeEntry({
          id: "future-engine",
          name: "Future Engine",
          group: "more",
          labels: ["planned"],
          registered: false,
          openable: false,
          note: "Not built yet.",
        }),
      ],
    };

    render(<AddProviderView onBack={() => undefined} onOpen={() => undefined} catalogOverride={catalog} />);
    const table = await screen.findByRole("table", { name: "Add provider" });
    expect(within(table).queryByText("Future Engine", { selector: ".name" })).toBeNull();
    expect(within(table).queryByRole("rowgroup", { name: "Not built yet" })).toBeNull();
    expect(within(table).queryByText("Planned")).toBeNull();
  });

  it("installs missing providers with install_command inline, shows progress and errors, and hides Install without install_command", async () => {
    const user = userEvent.setup();
    const claude = makeEngine({ id: "claude", name: "Claude Code" });
    mock.setEngines([claude]);
    useWorkspace.setState({ engines: { data: [claude], error: null, loading: false } });
    stubRegistry([]);

    const agyCmd = "curl -fsSL https://antigravity.google/cli/install.sh | bash";
    const opencodeCmd = "curl -fsSL https://opencode.ai/install | bash";
    const catalog: ProviderList = {
      providers: [
        makeEntry({ id: "claude", name: "Claude Code", group: "in_use", labels: [], openable: true }),
        makeEntry({
          id: "antigravity",
          name: "Antigravity",
          group: "not_found",
          labels: ["not_found"],
          registered: false,
          openable: false,
          install_command: agyCmd,
        }),
        makeEntry({
          id: "opencode",
          name: "OpenCode",
          group: "not_found",
          labels: ["not_found"],
          registered: false,
          openable: false,
          install_command: opencodeCmd,
        }),
        makeEntry({
          id: "muse",
          name: "Muse",
          group: "not_found",
          labels: ["not_found"],
          registered: false,
          openable: false,
        }),
        makeEntry({
          id: "grok",
          name: "Grok",
          group: "not_found",
          labels: ["not_found"],
          registered: false,
          openable: false,
        }),
      ],
    };

    const held = holdFetch("POST", "/api/engines/antigravity/install", { times: 1 });
    render(<AddProviderView onBack={() => undefined} onOpen={() => undefined} catalogOverride={catalog} />);

    const table = await screen.findByRole("table", { name: "Add provider" });
    const providersGroup = within(table).getByRole("rowgroup", { name: "Providers" });
    const rowOf = (name: string) => within(providersGroup).getByText(name, { selector: ".name" }).closest("[role=row]") as HTMLElement;

    const agyRow = rowOf("Antigravity");
    const agyInstall = within(agyRow).getByRole("button", { name: "Install Antigravity" });
    expect(agyInstall).toBeEnabled();
    expect(agyInstall).toHaveAttribute("title", agyCmd);

    const opencodeRow = rowOf("OpenCode");
    const opencodeInstall = within(opencodeRow).getByRole("button", { name: "Install OpenCode" });
    expect(opencodeInstall).toBeEnabled();
    expect(opencodeInstall).toHaveAttribute("title", opencodeCmd);

    expect(within(rowOf("Muse")).queryByRole("button", { name: /^Install/ })).toBeNull();
    expect(within(rowOf("Grok")).queryByRole("button", { name: /^Install/ })).toBeNull();

    await user.click(agyInstall);

    await waitFor(() => expect(within(agyRow).getByRole("button", { name: "Install Antigravity" })).toBeDisabled());
    expect(within(agyRow).getByRole("button", { name: "Install Antigravity" })).toHaveTextContent("Installing…");
    expect(within(opencodeRow).getByRole("button", { name: "Install OpenCode" })).toBeDisabled();

    held.release();

    await waitFor(() => expect(within(rowOf("Antigravity")).getByText("Found", { selector: ".native-status-pill-label" })).toBeVisible());
    expect(wireWrites()).toContainEqual({ method: "POST", path: "/api/engines/antigravity/install" });
    expect(within(rowOf("OpenCode")).getByRole("button", { name: "Install OpenCode" })).toBeEnabled();

    mock.fail("/api/engines/opencode/install", 1, 500, "install_failed", "Installer exited with status 1.", "POST");
    await user.click(within(rowOf("OpenCode")).getByRole("button", { name: "Install OpenCode" }));

    expect(await within(rowOf("OpenCode")).findByRole("alert")).toHaveTextContent("Installer exited with status 1.");
    expect(within(rowOf("OpenCode")).getByText("Error", { selector: ".native-status-pill-label" })).toBeVisible();
    expect(within(rowOf("OpenCode")).getByRole("button", { name: "Install OpenCode" })).toBeEnabled();
  });

  it("renders enabled Install buttons from catalog.install_commands when uninstalled engines are absent from catalog.providers", async () => {
    const claude = makeEngine({ id: "claude", name: "Claude Code" });
    useWorkspace.setState({ engines: { data: [claude], error: null, loading: false } });
    stubRegistry([]);

    const catalog: ProviderList = {
      providers: [],
      install_commands: {
        antigravity: "curl -fsSL https://antigravity.google/cli/install.sh | bash",
        kiro: "curl -fsSL https://cli.kiro.dev/install | bash",
        pi: "npm install -g --ignore-scripts @earendil-works/pi-coding-agent",
        fx: "curl -fsSL https://fx.sh/setup.sh | bash",
        opencode: "curl -fsSL https://opencode.ai/install | bash",
        gemini: "npm install -g --ignore-scripts @google/gemini-cli",
      },
    };

    render(<AddProviderView onBack={() => undefined} onOpen={() => undefined} catalogOverride={catalog} />);

    const table = await screen.findByRole("table", { name: "Add provider" });
    const providersGroup = within(table).getByRole("rowgroup", { name: "Providers" });
    for (const label of [
      "Install Antigravity",
      "Install Kiro",
      "Install Pi",
      "Install FX",
      "Install OpenCode",
      "Install Gemini",
    ]) {
      expect(within(providersGroup).getByRole("button", { name: label })).toBeEnabled();
    }
  });

  it("unifies Direct harness connections and ACP registry management inside Add provider, preserves search state, and pops focus stack cleanly", async () => {
    const user = userEvent.setup();
    const claude = makeEngine({ id: "claude", name: "Claude Code" });
    mock.setEngines([claude]);
    useWorkspace.setState({ engines: { data: [claude], error: null, loading: false } });

    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    expect(screen.queryByText("Direct harness connections")).toBeNull();
    expect(screen.queryByText(/Custom endpoints/)).toBeNull();

    const addTrigger = screen.getByRole("button", { name: "Add provider" });
    addTrigger.focus();
    await user.click(addTrigger);
    expect(await screen.findByRole("heading", { name: "Direct harness connections" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Add connection" })).toBeVisible();

    const search = screen.getByRole("textbox", { name: "Search providers" });
    await user.type(search, "gemini");
    const manageBtn = await screen.findByRole("button", { name: "Manage registry…" });
    expect(manageBtn.closest("[role=cell]")).not.toBeNull();
    manageBtn.focus();
    await user.click(manageBtn);

    expect(await screen.findByRole("heading", { name: "ACP registry" })).toBeVisible();
    const backToAdd = screen.getByRole("button", { name: "Add provider" });
    await user.click(backToAdd);

    expect(await screen.findByRole("heading", { name: "Add provider" })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Search providers" })).toHaveValue("gemini");
    expect(screen.getByRole("button", { name: "Manage registry…" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Providers" }));
    await screen.findByRole("table", { name: "Providers" });
    expect(screen.getByRole("button", { name: "Add provider" })).toHaveFocus();
  });

  it("shows Custom endpoints disclosure, surfaces load errors with Retry, restores focus on last delete, and filters actual profiles in Add provider search", async () => {
    const user = userEvent.setup();
    const claude = makeEngine({ id: "claude", name: "Claude Code" });
    mock.setEngines([claude]);
    useWorkspace.setState({ engines: { data: [claude], error: null, loading: false } });
    const baseProfile = {
      protocol: "open_ai_chat_completions", url_mode: "base_url", is_local_loopback: true, explicit_local_trust: true,
      auth_mode: "none_local_trusted", credential_ref: null, credential_revoked: false, extra_headers: {},
      verification: "text_verified", tools_permitted: false, revision: 1,
      capabilities: { declared_tools: true, observed_tools: null, declared_streaming: true, observed_streaming: true, max_context_tokens: null, version: 1 },
      endpoint_capabilities: { streaming: "verified", tools: "unverified", model_listing: "unsupported" },
    };
    let profiles = [
      { ...baseProfile, profile_id: "local-ollama", name: "Local Ollama", endpoint_url: "http://127.0.0.1:11434/v1", normalized_route: "http://127.0.0.1:11434/v1/chat/completions", model_id: "qwen2.5-coder:7b", allowed_models: ["qwen2.5-coder:7b"] },
      { ...baseProfile, profile_id: "work-gateway", name: "Work Gateway", endpoint_url: "https://gw.example.com/v1", normalized_route: "https://gw.example.com/v1/chat/completions", model_id: "gpt-4.1", allowed_models: ["gpt-4.1"] },
    ];
    let failFirstLoad = true;
    const base = fetch;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        if (url.endsWith("/api/harness/profiles")) {
          if (failFirstLoad) {
            failFirstLoad = false;
            return new Response(JSON.stringify({ code: "unavailable", message: "Harness store offline" }), { status: 500, headers: { "Content-Type": "application/json" } });
          }
          return new Response(JSON.stringify({ profiles }), { status: 200, headers: { "Content-Type": "application/json" } });
        }
        if (init?.method === "DELETE" && url.includes("/api/harness/profiles/")) {
          profiles = profiles.filter((p) => !url.endsWith(`/${p.profile_id}`));
          return new Response(null, { status: 204 });
        }
        return base(input, init);
      }),
    );

    render(<ProvidersSection />);
    expect(await screen.findByText(/Couldn’t load custom endpoints\./)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));

    const summary = await screen.findByText("Custom endpoints (2)");
    expect(summary).toBeVisible();

    // Open Add provider and verify actual profile search filters by model/port ("qwen" / "11434").
    await user.click(screen.getByRole("button", { name: "Add provider" }));
    expect(await screen.findByRole("listitem", { name: "Harness profile Local Ollama" })).toBeVisible();
    const search = screen.getByRole("textbox", { name: "Search providers" });
    await user.type(search, "qwen");
    expect(screen.getByRole("listitem", { name: "Harness profile Local Ollama" })).toBeVisible();
    expect(screen.queryByRole("listitem", { name: "Harness profile Work Gateway" })).toBeNull();
    await user.clear(search);
    await user.type(search, "11434");
    expect(screen.getByRole("listitem", { name: "Harness profile Local Ollama" })).toBeVisible();
    expect(screen.queryByRole("listitem", { name: "Harness profile Work Gateway" })).toBeNull();

    // Return to Providers, delete both profiles inside the disclosure, and verify focus returns to Add provider.
    await user.click(screen.getByRole("button", { name: "Providers" }));
    await user.click(await screen.findByText("Custom endpoints (2)"));
    const firstCard = await screen.findByRole("listitem", { name: "Harness profile Local Ollama" });
    await user.click(within(firstCard).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.getByText("Custom endpoints (1)")).toBeVisible());
    const lastCard = screen.getByRole("listitem", { name: "Harness profile Work Gateway" });
    await user.click(within(lastCard).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByText(/Custom endpoints/)).toBeNull());
    expect(screen.getByRole("button", { name: "Add provider" })).toHaveFocus();
  });
});
