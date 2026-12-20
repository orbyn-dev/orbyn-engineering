import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { createEngineHostMock } from "../../../../mock/engineHost";
import type { EngineStatus } from "../../../api/types";
import { setEngineHostApi } from "../../enginehost";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { AcpRegistryView } from "./AcpRegistry";
import { ProviderDetail } from "./ProviderDetail";
import { ProviderTable } from "./ProviderTable";
import { HistoryImportView } from "./ProviderViews";

let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  // The registry says Installed with the version the engine list reports.
  await useWorkspace.getState().refreshEngines();
});

it("s-x-acp-states: filters the registry as you type and says when nothing matches", async () => {
  const user = userEvent.setup();
  render(<AcpRegistryView onBack={() => undefined} />);
  expect(await screen.findByText("Installed · 0.9.2")).toBeVisible();
  await user.type(screen.getByRole("textbox", { name: "Search the registry" }), "goos");
  expect(screen.getByRole("button", { name: "Install Goose" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Install OpenCode" })).toBeNull();
  await user.type(screen.getByRole("textbox", { name: "Search the registry" }), "x");
  expect(screen.getByText("No agent matches “goosx”")).toBeVisible();
});

it("s-x-acp-registry, s-x-acp-states: says in each row what it installs with and what that downloads", async () => {
  render(<AcpRegistryView onBack={() => undefined} />);
  expect((await screen.findAllByText("Checksummed binary")).length).toBe(2);
  expect(screen.getByText("Runs with uvx · downloads when you start it")).toBeVisible();
  expect(screen.getAllByText("Runs with npx · downloads when you start it").length).toBeGreaterThan(0);
  for (const pill of ["Binary", "uvx", "Installed"]) expect(screen.getAllByText(pill, { selector: ".native-status-pill-label" }).length).toBeGreaterThan(0);
  expect(screen.getByRole("button", { name: "Install Kimi Code" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove Gemini CLI" })).toBeVisible();
  expect(screen.getByText("Can't be installed here")).toBeVisible();
});

it("installs only the way the row says", async () => {
  const user = userEvent.setup();
  // The service refuses an archive whose digest does not match the registry's.
  render(<AcpRegistryView onBack={() => undefined} />);
  const install = await screen.findByRole("button", { name: "Install Kimi Code" });
  mock.fail("/api/acp/registry/kimi", 1, 422, "unsupported", "That agent's archive does not match its digest, so it was not installed.");
  await user.click(install);
  await waitFor(() => expect(wireWrites()).toEqual([{ method: "POST", path: "/api/acp/registry/kimi", body: { distribution: "binary" } }]));
  await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual([
    "Couldn't install Kimi Code. That agent's archive does not match its digest, so it was not installed."]));
});

it("asks before removing, and says why a removal is refused while a thread runs", async () => {
  const user = userEvent.setup();
  render(<AcpRegistryView onBack={() => undefined} />);
  await user.click(await screen.findByRole("button", { name: "Remove Gemini CLI" }));
  const dialog = await screen.findByRole("dialog", { name: "Remove Gemini CLI?" });
  expect(within(dialog).getByText("It leaves Orbyn’s list. Its sign-in and sessions stay with the engine.")).toBeVisible();
  expect(wireWrites()).toEqual([]);
  mock.fail("/api/acp/registry/gemini", 1, 409, "engine_busy", "acp-gemini has an active run or update");
  await user.click(within(dialog).getByRole("button", { name: "Remove" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("A thread is running on Gemini CLI. Stop it, then remove it.");
  expect(wireWrites()).toEqual([{ method: "DELETE", path: "/api/acp/registry/gemini" }]);
});

it("install-registry: lists binary, npx, and uvx registry agents, installs only the row's method, and refuses removal while a thread runs", async () => {
  const user = userEvent.setup();
  useUi.setState({ toasts: [] });
  render(<AcpRegistryView onBack={() => undefined} />);
  expect(screen.getByRole("button", { name: "Providers" })).toBeVisible();
  expect(screen.getByRole("heading", { name: "ACP registry" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Refresh" })).toBeVisible();
  expect(screen.getByRole("textbox", { name: "Search the registry" })).toHaveAttribute("placeholder", "Search the registry");

  const table = await screen.findByRole("table", { name: "ACP registry" });
  const rowOf = (name: string) => within(table).getByText(name, { selector: ".name" }).closest("[role=row]") as HTMLElement;

  const kimi = rowOf("Kimi Code");
  const kimiMark = kimi.querySelector<HTMLElement>(".set-mark")!;
  expect(kimiMark).toHaveAttribute("title", "Kimi Code");
  const kimiLogo = kimiMark.querySelector<SVGElement>("svg.provider-logo")!;
  expect(kimiLogo).toHaveAttribute("data-provider", "kimi");
  expect(kimiLogo).toHaveAttribute("aria-hidden", "true");
  expect(kimiLogo).toHaveAttribute("width", "16");
  expect(within(kimi).getByText("Checksummed binary")).toBeVisible();
  expect(within(kimi).getByText("Binary", { selector: ".native-status-pill-label" })).toBeVisible();
  expect(within(kimi).getByRole("button", { name: "Install Kimi Code" })).toBeVisible();

  const vibe = rowOf("Mistral Vibe");
  const vibeMark = vibe.querySelector<HTMLElement>(".set-mark")!;
  expect(vibeMark).toHaveAttribute("title", "Mistral Vibe");
  const vibeLogo = vibeMark.querySelector<SVGElement>("svg.provider-logo")!;
  expect(vibeLogo).toHaveAttribute("data-provider", "custom");
  expect(vibeLogo).toHaveAttribute("aria-hidden", "true");
  expect(vibeLogo).toHaveAttribute("width", "16");
  expect(within(vibe).getByText("Runs with uvx · downloads when you start it")).toBeVisible();
  expect(within(vibe).getByText("uvx", { selector: ".native-status-pill-label" })).toBeVisible();

  const opencode = rowOf("OpenCode");
  expect(within(opencode).getByText("Runs with npx · downloads when you start it")).toBeVisible();
  expect(within(opencode).getByText("npx", { selector: ".native-status-pill-label" })).toBeVisible();
  expect(within(opencode).getByRole("button", { name: "Install OpenCode" })).toBeVisible();

  const gemini = rowOf("Gemini CLI");
  expect(within(gemini).getByText("Installed · 0.9.2")).toBeVisible();
  expect(within(gemini).getByText("Installed", { selector: ".native-status-pill-label" })).toBeVisible();
  expect(within(gemini).getByRole("button", { name: "Remove Gemini CLI" })).toBeVisible();

  await user.click(within(vibe).getByRole("button", { name: "Install Mistral Vibe" }));
  await waitFor(() => expect(wireWrites()).toEqual([{ method: "POST", path: "/api/acp/registry/vibe", body: { distribution: "uvx" } }]));
  await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Mistral Vibe installed"));

  await user.click(await screen.findByRole("button", { name: "Remove Gemini CLI" }));
  const dialog = await screen.findByRole("dialog", { name: "Remove Gemini CLI?" });
  expect(within(dialog).getByText("It leaves Orbyn’s list. Its sign-in and sessions stay with the engine.")).toBeVisible();
  mock.fail("/api/acp/registry/gemini", 1, 409, "engine_busy", "acp-gemini has an active run or update");
  await user.click(within(dialog).getByRole("button", { name: "Remove" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("A thread is running on Gemini CLI. Stop it, then remove it.");
});

it("s-x-history-import: imports exactly the sessions that are ticked", async () => {
  const user = userEvent.setup();
  // The mock service finds two importable sessions in one project and one in a folder Orbyn does not track.
  render(<HistoryImportView onBack={() => undefined} />);
  expect(await screen.findByText("Found 3 sessions in 2 projects")).toBeVisible();
  await user.click(screen.getByRole("checkbox", { name: "Import Sync conflict on rename" }));
  await user.click(screen.getByRole("button", { name: "Import 1 session" }));
  await waitFor(() => expect(wireWrites()).toContainEqual({ method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h1" } }));
  expect(wireWrites()).not.toContainEqual(expect.objectContaining({ body: { engine: "claude", session_id: "h2" } }));
  expect(wireWrites()).not.toContainEqual(expect.objectContaining({ body: { engine: "claude", session_id: "h3" } }));
});

it("s-x-history-import-none: an empty scan says no coding agent kept sessions, names no engine, and offers Scan again", async () => {
  const service = fetch;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) =>
    String(url) === "/api/history/sessions" ? new Response(JSON.stringify({ truncated: false, sessions: [] }), { status: 200 }) : service(url, init)));
  try {
    render(<HistoryImportView onBack={() => undefined} />);
    expect(await screen.findByText("Orbyn didn’t find past sessions from your coding agents on this computer.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Scan again" })).toBeVisible();
    expect(screen.queryByText(/Claude|Codex/)).toBeNull();
  } finally { vi.unstubAllGlobals(); }
});

const stubEngine = (id: string, name: string): EngineStatus => ({
  id,
  name,
  tier: "native",
  capabilities: {
    streaming: true,
    approvals: true,
    resume: true,
    mcp: true,
    sandbox: true,
    managed: true,
    skill_delivery: [],
    goal_control: true,
    decline_feedback: true,
    permission_modes: [],
    background_tasks: false,
    stop_task: false,
    steer: false,
    fork: false,
    revert: false,
  },
  installed: true,
  path: `/usr/local/bin/${id}`,
  version: "1.0.0",
  auth: "logged_in",
  installer: "unknown",
  latest: null,
  support: "tested",
  update_command: null,
  manual_hint: null,
  sign_in_command: null,
  updating: false,
  problem: null,
});

it("renders canonical 16px ProviderLogo marks in the Providers table for every brand and Custom fallback", async () => {
  const cases: Array<[string, string, string]> = [
    ["claude", "Claude", "claude"],
    ["codex", "Codex", "codex"],
    ["gemini", "Gemini", "gemini"],
    ["cursor", "Cursor", "cursor"],
    ["opencode", "OpenCode", "opencode"],
    ["ollama", "Ollama", "ollama"],
    ["aider", "Aider", "aider"],
    ["kimi", "Kimi", "kimi"],
    ["deepseek", "DeepSeek Harness", "deepseek"],
    ["mystery-acp", "Mystery ACP", "custom"],
  ];
  render(
    <ProviderTable
      engines={cases.map(([id, name]) => stubEngine(id, name))}
      store={{ raw: [], instances: [], disabled: false, error: null, conflict: false, reload: () => undefined, save: async () => null }}
      onOpen={() => undefined}
      onEdit={() => undefined}
    />,
  );
  const table = await screen.findByRole("table", { name: "Providers" });
  for (const [, name, expectedBrand] of cases) {
    const mark = table.querySelector<HTMLElement>(`.set-mark[title="${name}"]`);
    expect(mark).toHaveClass("set-mark-logo");
    const logo = mark?.querySelector<SVGElement>("svg.provider-logo");
    expect(logo).toHaveAttribute("data-provider", expectedBrand);
    expect(logo).toHaveAttribute("aria-hidden", "true");
    expect(logo).toHaveAttribute("width", "16");
    expect(logo).toHaveAttribute("height", "16");
  }
  const deepseekRow = within(table).getByText("DeepSeek Harness", { selector: ".name" }).closest("[role=row]") as HTMLElement;
  expect(within(deepseekRow).getByText("Preview", { selector: ".native-status-pill-label" })).toBeVisible();
});

afterEach(() => { setEngineHostApi(null); });

it("shows DeepSeek Harness Preview pill, install hint when uninstalled, and KeyStorageRow for DEEPSEEK_API_KEY", async () => {
  setEngineHostApi(createEngineHostMock({
    storage: [{ engine_id: "deepseek", name: "DeepSeek Harness", choice: "not_asked" }],
  }));
  const uninstalledDeepSeek: EngineStatus = {
    ...stubEngine("deepseek", "DeepSeek Harness"),
    tier: "acp",
    installed: false,
    path: null,
    version: null,
    auth: "logged_out",
    install_command: "npm install -g --ignore-scripts @deepseek-ai/dsh",
  };
  const emptyStore = { raw: [], instances: [], disabled: false, error: null, conflict: false, reload: () => undefined, save: async () => null };
  const { unmount } = render(
    <ProviderTable
      engines={[uninstalledDeepSeek]}
      store={emptyStore}
      onOpen={() => undefined}
      onEdit={() => undefined}
    />,
  );
  const table = await screen.findByRole("table", { name: "Providers" });
  const row = within(table).getByText("DeepSeek Harness", { selector: ".name" }).closest("[role=row]") as HTMLElement;
  expect(within(row).getByText("Preview", { selector: ".native-status-pill-label" })).toBeVisible();
  expect(within(row).getByText("npm install -g --ignore-scripts @deepseek-ai/dsh")).toBeVisible();
  unmount();

  const detail = render(
    <ProviderDetail
      engine={uninstalledDeepSeek}
      store={emptyStore}
      onBack={() => undefined}
      onEdit={() => undefined}
    />,
  );
  expect(screen.getByRole("heading", { name: "DeepSeek Harness" })).toBeVisible();
  expect(screen.getByText("Preview", { selector: ".native-status-pill-label" })).toBeVisible();
  expect(screen.queryByText(/zero keys stored in Orbyn/i)).toBeNull();
  expect(screen.getByText("Not connected · API key required")).toBeVisible();
  expect(screen.getByText("npm install -g --ignore-scripts @deepseek-ai/dsh")).toBeVisible();
  expect(screen.getByRole("button", { name: "Copy install command" })).toBeVisible();
  expect(await screen.findByText("API key", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("DEEPSEEK_API_KEY")).toBeVisible();
  expect(screen.getByRole("button", { name: "Choose…" })).toBeVisible();
  detail.rerender(<ProviderDetail
    engine={{ ...uninstalledDeepSeek, installed: true, sign_in_command: "dsh login" }}
    store={emptyStore} onBack={() => undefined} onEdit={() => undefined}
  />);
  expect(screen.getByText("Connect DeepSeek to see available models.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Copy sign-in command" })).toBeNull();
});

it("does not show @deepseek-ai/dsh install hint or zero-key DSH_PERMISSION_MODE on a custom non-deepseek engine named DeepSeek via Ollama", async () => {
  const customEngine: EngineStatus = {
    ...stubEngine("deepseek-ollama", "DeepSeek via Ollama"),
    tier: "acp",
    installed: false,
    path: null,
    version: null,
    auth: "not_applicable",
    install_command: null,
  };
  const emptyStore = { raw: [], instances: [], disabled: false, error: null, conflict: false, reload: () => undefined, save: async () => null };
  const { unmount } = render(
    <ProviderTable
      engines={[customEngine]}
      store={emptyStore}
      onOpen={() => undefined}
      onEdit={() => undefined}
    />,
  );
  const table = await screen.findByRole("table", { name: "Providers" });
  const row = within(table).getByText("DeepSeek via Ollama", { selector: ".name" }).closest("[role=row]") as HTMLElement;
  expect(within(row).queryByText("npm install -g --ignore-scripts @deepseek-ai/dsh")).toBeNull();
  unmount();

  render(
    <ProviderDetail
      engine={customEngine}
      store={emptyStore}
      onBack={() => undefined}
      onEdit={() => undefined}
    />,
  );
  expect(screen.queryByText("DSH_PERMISSION_MODE")).toBeNull();
  expect(screen.queryByText("npm install -g --ignore-scripts @deepseek-ai/dsh")).toBeNull();
});
