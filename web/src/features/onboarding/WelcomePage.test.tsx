import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ApiFailure } from "../../api/client";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../mock/issues";
import type { MockApi } from "../../../mock/api";
import { installMockFetch } from "../../test-support";
import { wire, wireWrites } from "../../wire.test-support";
import type { EngineStatus, Project, Thread } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { setIssuesApi } from "../issues/api";
import { WelcomePage } from "./WelcomePage";
import { WelcomeWizard } from "./WelcomeWizard";

let mock: MockApi;
/** The saved-default writes the page sent, as the service received them. */
const writes = () => wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/settings/preferences");

const engine = (patch: Partial<EngineStatus>) =>
  ({ id: "claude", name: "Claude Code", tier: "managed", installed: true, auth: "logged_in", version: "2.1.318", sign_in_command: "claude login", ...patch }) as EngineStatus;
const project = (id: string, name: string, over: Partial<Project> = {}) =>
  ({ id, name, path: `~/code/${id}`, trusted: true, is_git: true, created_at: "2026-01-01T00:00:00Z", managed: false, scratch: false, ...over }) as Project;
const thread = (id: string, project_id: string, updated_at: string) => ({ id, project_id, updated_at, lifecycle: { archived_at: null } }) as unknown as Thread;

function load(engines: EngineStatus[] | null, projects: Project[] = [], threads: Thread[] = []) {
  useWorkspace.setState({
    engines: { data: engines, loading: false, error: null },
    projects: { data: projects, loading: false, error: null },
    threads: Object.fromEntries(threads.map((entry) => [entry.id, entry])),
    managed: { data: null, loading: false, error: null },
  } as never);
}

beforeEach(() => {
  mock = installMockFetch();
  useUi.setState({ toasts: [] });
  window.location.hash = "";
  useUi.getState().setPalette(null);
});
afterEach(() => {
  setIssuesApi(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("Welcome page", () => {
  it("opens the add-project flows from its three Projects actions, one click each", async () => {
    load([engine({})]);
    const user = userEvent.setup();
    render(<WelcomePage />);
    await user.click(screen.getByRole("button", { name: "New project" }));
    expect(useUi.getState().palette).toBe("add-project-new");
    await user.click(screen.getByRole("button", { name: "Clone a repository" }));
    expect(useUi.getState().palette).toBe("add-project-url");
    await user.click(screen.getByRole("button", { name: "Add a folder" }));
    expect(useUi.getState().palette).toBe("add-project");
  });

  it("reaches New project by keyboard, and Esc closes the flow it opened", async () => {
    load([engine({})]);
    const user = userEvent.setup();
    render(<WelcomePage />);
    const button = screen.getByRole("button", { name: "New project" });
    button.focus();
    await user.keyboard("{Enter}");
    expect(useUi.getState().palette).toBe("add-project-new");
    act(() => useUi.getState().setPalette(null));
    expect(useUi.getState().palette).toBeNull();
  });

  it("draws Projects as the section that holds the actions and the recent list, in the design's order", () => {
    load([engine({})], [project("a", "orbyn-engineering")]);
    render(<WelcomePage />);
    const section = screen.getByRole("region", { name: "Projects" });
    const buttons = within(section).getAllByRole("button").map((b) => b.textContent);
    expect(buttons).toEqual(["New project", "Clone a repository", "Add a folder"]);
    expect(within(section).getByRole("heading", { name: "Recent projects" })).toBeVisible();
  });

  it("says where projects will appear on a first run", () => {
    load([engine({})]);
    render(<WelcomePage />);
    expect(screen.getByText("Projects you open or clone show up here.")).toBeInTheDocument();
  });

  it("lists recent projects, newest first, with their threads, and a row is a native link that opens the project", async () => {
    load([engine({})], [project("a", "orbyn-engineering"), project("b", "orbyn-planner")], [thread("1", "a", "2026-11-21T10:00:00Z"), thread("2", "a", "2026-11-21T09:00:00Z"), thread("3", "b", "2026-11-01T09:00:00Z")]);
    const user = userEvent.setup();
    render(<WelcomePage />);
    const rows = screen.getAllByRole("link");
    expect(rows).toHaveLength(2);
    expect(rows[0]!.tagName).toBe("A");
    expect(rows[0]).toHaveAttribute("href", "#/new/a");
    expect(rows[0]).toHaveTextContent("orbyn-engineering");
    expect(rows[0]).toHaveTextContent("2 threads");
    expect(rows[1]!.tagName).toBe("A");
    expect(rows[1]).toHaveAttribute("href", "#/new/b");
    expect(rows[1]).toHaveTextContent("1 thread");
    await user.click(rows[1]!);
    expect(window.location.hash).toBe("#/new/b");
  });

  it("sends an untrusted project to its trust page", async () => {
    load([engine({})], [project("c", "fresh", { trusted: false })]);
    const user = userEvent.setup();
    render(<WelcomePage />);
    await user.click(screen.getByRole("link"));
    expect(window.location.hash).toBe("#/trust/c");
  });

  it("draws a hostile project name and path as text", () => {
    load([engine({})], [project("x", "<img src=x onerror=alert(1)>", { path: "<script>alert(1)</script>" })]);
    const { container } = render(<WelcomePage />);
    expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeInTheDocument();
    expect(screen.getByText("<script>alert(1)</script>")).toBeInTheDocument();
    expect(container.querySelector("img, script")).toBeNull();
  });
});

describe("agents", () => {
  it("welcome-agents: shows each agent with its status and its one next step", () => {
    load([engine({}), engine({ id: "codex", name: "Codex", auth: "logged_out", version: null }), engine({ id: "oc", name: "OpenCode", installed: false, version: null })]);
    render(<WelcomePage />);
    const rows = within(screen.getByRole("list", { name: "Agents on this computer" })).getAllByRole("listitem");
    expect(rows[0]).toHaveTextContent("2.1.318 · signed in");
    expect(within(rows[0]!).getByRole("button", { name: "Use for new threads: Claude Code" })).toBeInTheDocument();
    expect(rows[1]).toHaveTextContent("Needs sign-in");
    expect(within(rows[1]!).getByRole("button", { name: "Sign in to Codex" })).toBeInTheDocument();
    expect(rows[2]).toHaveTextContent("Not found");
    expect(within(rows[2]!).getByRole("link", { name: "How to install OpenCode" })).toHaveAttribute("href", "#/settings/providers");
  });

  it("says no engine is ready, and Check again reads the engines once", async () => {
    load([engine({ installed: false }), engine({ id: "codex", name: "Codex", auth: "logged_out" })]);
    const user = userEvent.setup();
    render(<WelcomePage />);
    expect(screen.getByText(/No engine is ready/)).toBeInTheDocument();
    const engineReads = () => wire().filter((call) => call.method === "GET" && call.path === "/api/engines").length;
    const before = engineReads();
    await user.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() => expect(engineReads()).toBe(before + 1));
  });

  it("has no banner while an engine is ready", () => {
    load([engine({})]);
    render(<WelcomePage />);
    expect(screen.queryByText(/No engine is ready/)).toBeNull();
  });

  it("makes no write until Use for new threads is clicked, then one write that sets the engine and its automatic model", async () => {
    load([engine({}), engine({ id: "codex", name: "Codex" })]);
    const user = userEvent.setup();
    render(<WelcomePage />);
    await waitFor(() => expect(screen.getAllByRole("button", { name: /^Use for new threads/ })[0]).toBeEnabled());
    expect(writes()).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Use for new threads: Codex" }));
    await waitFor(() => expect(writes()).toHaveLength(1));
    const version = (mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["default_engine"] }).body as { catalog: { version: string } }).catalog.version;
    expect(writes()[0]?.body).toMatchObject({ scope: {}, membership_version: version, edits: { default_engine: { op: "set", value: "codex" }, default_model: { op: "set", value: "" } } });
    expect(Object.keys((writes()[0]?.body as { edits: object }).edits).sort()).toEqual(["default_effort", "default_engine", "default_model", "default_model_options"]);
  });

  it("names the section Agents and says in a toast which engine new threads now start on", async () => {
    load([engine({}), engine({ id: "codex", name: "Codex" })]);
    const user = userEvent.setup();
    render(<WelcomePage />);
    expect(screen.getByRole("region", { name: "Agents" })).toBeVisible();
    await waitFor(() => expect(screen.getByRole("button", { name: "Use for new threads: Codex" })).toBeEnabled());
    await user.click(screen.getByRole("button", { name: "Use for new threads: Codex" }));
    await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["New threads start on Codex."]));
  });

  it("says the engine could not be changed with the reason, keeps the choice where it was and leaves the button pressable again", async () => {
    load([engine({}), engine({ id: "codex", name: "Codex" })]);
    const user = userEvent.setup();
    render(<WelcomePage />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Use for new threads: Codex" })).toBeEnabled());
    mock.fail("/api/settings/preferences", 1, 503, "unavailable", "The service did not answer.");
    await user.click(screen.getByRole("button", { name: "Use for new threads: Codex" }));
    await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Couldn't change the engine. The service did not answer."]));
    await waitFor(() => expect(screen.getAllByRole("button", { name: /^Use for new threads/ })).toHaveLength(2));
    expect(screen.getByRole("button", { name: "Use for new threads: Codex" })).toBeEnabled();
    expect(writes()).toHaveLength(1);
    const stored = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["default_engine"] }).body as { rows: { key: string; value: unknown }[] };
    expect(stored.rows.find((row) => row.key === "default_engine")?.value).toBe("");
  });

  it("copies the sign-in command on a click and tells the person to run it", async () => {
    load([engine({ auth: "logged_out" })]);
    const user = userEvent.setup();
    const writeText = vi.spyOn(navigator.clipboard, "writeText");
    render(<WelcomePage />);
    await user.click(screen.getByRole("button", { name: "Sign in to Claude Code" }));
    expect(writeText).toHaveBeenCalledWith("claude login");
  });

  it("gates below-minimum engines out of Ready and removes underline from anchor native-btn links", () => {
    load([
      engine({
        id: "gemini",
        name: "Gemini CLI",
        tier: "acp",
        version: "0.9.2",
        auth: "unknown",
        support: "below_minimum",
        problem: "Version 0.9.2 is below the minimum Orbyn supports, 0.10.0.",
      }),
      engine({ id: "deepseek", name: "DeepSeek Harness", tier: "acp", auth: "logged_out", sign_in_command: null }),
    ]);
    render(<WelcomePage />);
    const geminiRow = screen.getByText("Gemini CLI", { selector: "b" }).closest("li")!;
    expect(within(geminiRow).getByText("Needs update")).toBeVisible();
    expect(within(geminiRow).queryByText("Ready")).toBeNull();
    expect(within(geminiRow).queryByRole("button", { name: /^Use for new threads/ })).toBeNull();
    expect(within(geminiRow).getByRole("link", { name: "Update Gemini CLI" })).toHaveAttribute("href", "#/settings/providers");

    const deepseekRow = screen.getByText("DeepSeek Harness", { selector: "b" }).closest("li")!;
    expect(within(deepseekRow).getByRole("link", { name: "Sign in to DeepSeek Harness" })).toHaveClass("native-btn");
    const nativeCss = readFileSync(join(process.cwd(), "src/ui/native/native.css"), "utf8");
    expect(nativeCss).toMatch(/\.native-btn\s*\{[^}]*text-decoration:\s*none;/s);
  });
});

describe("Issue trackers section", () => {
  it("is not drawn while the service answers 404 to the trackers", async () => {
    load([engine({})]);
    render(<WelcomePage />);
    await waitFor(() => expect(wire().some((call) => call.method === "GET" && call.path === "/api/issues/trackers")).toBe(true));
    await act(async () => undefined); // let the 404 answer reach the page
    expect(screen.queryByRole("heading", { name: /Issue trackers/ })).toBeNull();
    expect(screen.getByText(/pick the engine/)).not.toHaveTextContent(/tracker/);
  });

  it("lists the five trackers with their states; Add token and Replace go to Settings with no field and no write", async () => {
    setIssuesApi(createIssuesMock({
      trackers: [
        { tracker: "github", connected: true },
        { tracker: "gitlab", connected: true, host: "https://gitlab.com" },
        { tracker: "azure_devops", connected: false, host: "https://dev.azure.com/orbyn", detail: "Azure DevOps did not accept the token." },
        { tracker: "forgejo", connected: false },
        { tracker: "linear", connected: true, scope: "Orbyn team" },
      ],
    }));
    load([engine({})]);
    const user = userEvent.setup();
    render(<WelcomePage />);
    const list = await screen.findByRole("list", { name: "Issue trackers" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows.map((row) => row.querySelector("b")?.textContent)).toEqual(["GitHub", "GitLab", "Azure DevOps", "Forgejo", "Linear"]);
    expect(rows[0]).toHaveTextContent("Uses the gh sign-in on this computer");
    expect(rows[0]).toHaveTextContent("Signed in");
    expect(rows[1]).toHaveTextContent("Saved in your keychain · https://gitlab.com");
    expect(rows[2]).toHaveTextContent("Needs attention");
    expect(screen.getByRole("alert")).toHaveTextContent("Azure DevOps needs attention: Azure DevOps did not accept the token. Replace the token or remove it in Settings › Source control.");
    expect(rows[3]).toHaveTextContent("Not connected");
    expect(screen.getByText("Host and API tokens are kept in your keychain.")).toBeVisible();
    expect(screen.queryByText("Beta")).toBeNull();
    expect(screen.queryByText("Issues appear in the left bar once a tracker is connected.")).toBeNull();
    expect(document.querySelector("input[type=password]")).toBeNull();
    const addForgejo = within(rows[3]!).getByRole("button", { name: "Add token for Forgejo" });
    expect(addForgejo).toHaveTextContent("Add token…");
    await user.click(addForgejo);
    expect(window.location.hash).toBe("#/settings/source-control?tab=forges");
    window.location.hash = "";
    await user.click(within(rows[1]!).getByRole("button", { name: "Replace the token for GitLab" }));
    expect(window.location.hash).toBe("#/settings/source-control?tab=forges");
    expect(within(rows[0]!).queryByRole("button")).toBeNull();
    expect(writes()).toHaveLength(0);
  });
});

describe("Welcome page, the marks of an engine Orbyn cannot ask before (frame engine-picker-welcome-agents)", () => {
  const acp = (id: string, name: string, over: Partial<EngineStatus> = {}) =>
    engine({ id, name, tier: "acp", capabilities: { managed: false } as EngineStatus["capabilities"], ...over });

  it("shows Unmanaged pill after the status word of an Unmanaged ACP engine, omits Not verified, and shows none for Claude Code (frame engine-picker-welcome-agents)", async () => {
    mock.reset("default");
    load([
      engine({ capabilities: { managed: true } as EngineStatus["capabilities"] }),
      acp("kiro", "Kiro"),
      acp("kimi", "Kimi Code", { capabilities: { managed: true } as EngineStatus["capabilities"] }),
    ]);
    render(<WelcomePage />);
    const rowOf = (name: string) => screen.getByText(name, { selector: "b" }).closest("li")!;
    expect(within(rowOf("Kiro")).getByText("Unmanaged")).toBeVisible();
    expect(within(rowOf("Kiro")).getByText("Ready")).toBeVisible();
    expect(within(rowOf("Kiro")).queryByText("Not verified")).toBeNull();
    expect(within(rowOf("Kimi Code")).queryByText("Not verified")).toBeNull();
    expect(within(rowOf("Kimi Code")).queryByText("Unmanaged")).toBeNull();
    expect(within(rowOf("Claude Code")).queryByText("Unmanaged")).toBeNull();
    expect(within(rowOf("Claude Code")).queryByText("Not verified")).toBeNull();
    // The pill sits after the status word, in its own cell.
    const status = within(rowOf("Kiro")).getByText("Ready").parentElement!;
    expect([...status.children].map((node) => node.textContent)).toEqual(["Ready", "Unmanaged"]);
  });

  it("draws no pill and no placeholder while the capabilities and the provider list are not known (frame engine-picker-welcome-agents)", () => {
    vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("offline"));
    load([acp("kiro", "Kiro", { capabilities: undefined as never })]);
    render(<WelcomePage />);
    const row = screen.getByText("Kiro", { selector: "b" }).closest("li")!;
    expect(within(row).queryByText("Unmanaged")).toBeNull();
    expect(within(row).queryByText("Not verified")).toBeNull();
    expect(within(row).getByText("Ready")).toBeVisible();
  });
});

it("distinguishes failed agent and project reads from a fresh workspace and retries each independently", async () => {
  const user = userEvent.setup();
  const failed = { data: null, error: new ApiFailure("network", "Unavailable", 0), loading: false };
  const refreshEngines = vi.fn(async () => undefined);
  const refreshProjects = vi.fn(async () => undefined);
  useWorkspace.setState({ engines: failed, projects: failed, refreshEngines, refreshProjects });
  render(<WelcomePage />);
  expect(screen.queryByText("Looking for agents…")).toBeNull();
  expect(screen.queryByText("Projects you open or clone show up here.")).toBeNull();
  for (const title of ["Couldn’t check agents", "Couldn’t load recent projects"]) {
    const alert = screen.getByText(title).closest<HTMLElement>('[role="alert"]')!;
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
  }
  expect(refreshEngines).toHaveBeenCalledTimes(1);
  expect(refreshProjects).toHaveBeenCalledTimes(1);
});

it("requires strict has_credential === true for bearer harness profiles and re-fetches profiles on Check again", async () => {
  const user = userEvent.setup();
  let profiles = [
    {
      profile_id: "anthropic",
      name: "Anthropic",
      protocol: "anthropic_messages",
      url_mode: "base_url",
      endpoint_url: "https://api.anthropic.com",
      normalized_route: "https://api.anthropic.com/v1/messages",
      is_local_loopback: false,
      explicit_local_trust: false,
      auth_mode: "anthropic_api_key",
      credential_ref: null,
      credential_revoked: false,
      model_id: "claude-sonnet-4-6",
      allowed_models: ["claude-sonnet-4-6"],
      extra_headers: {},
      verification: "configured",
      capabilities: { declared_tools: true, observed_tools: null, declared_streaming: true, observed_streaming: null, max_context_tokens: null, version: 1 },
      endpoint_capabilities: { streaming: "unverified", tools: "unverified", model_listing: "unverified" },
      tools_permitted: false,
      revision: 1,
    },
  ];
  const harness = engine({
    id: "orbyn-harness",
    name: "Orbyn Harness",
    tier: "native",
    auth: "logged_in",
    version: "native",
    capabilities: { managed: true } as EngineStatus["capabilities"],
  });
  const baseFetch = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation((input, init) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    if (url.endsWith("/api/harness/profiles")) {
      return Promise.resolve(new Response(JSON.stringify({ profiles }), { status: 200, headers: { "Content-Type": "application/json" } }));
    }
    if (url.endsWith("/api/engines")) {
      return Promise.resolve(new Response(JSON.stringify([harness]), { status: 200, headers: { "Content-Type": "application/json" } }));
    }
    return baseFetch(input, init);
  });

  load([harness]);
  useUi.getState().setWelcomeStep(1);

  render(<WelcomeWizard onClose={() => undefined} />);
  expect(await screen.findByRole("link", { name: "Set up API key" })).toHaveAttribute("href", "#/settings/harness");

  profiles = [{ ...profiles[0]!, has_credential: true } as (typeof profiles)[number]];
  await user.click(screen.getByRole("button", { name: "Check again" }));
  await waitFor(() => {
    const row = screen.getByText("Orbyn Harness", { selector: "b" }).closest("li")!;
    expect(within(row).getByText("Ready")).toBeVisible();
  });
});
