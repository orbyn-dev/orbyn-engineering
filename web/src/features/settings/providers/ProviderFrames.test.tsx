import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { EngineStatus } from "../../../api/types";
import type { ProviderEntry } from "../../../generated/ProviderEntry";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { seedPreference } from "../rows/seedPreference.test-support";
import { AddProviderView } from "./AddEngineView";
import { ProviderDetail } from "./ProviderDetail";
import { ProviderTable } from "./ProviderTable";
import { ProvidersSection } from "./Providers";

/** Settings > Providers as the Engineer designs draw it (frames s-providers, s-x-provider-detail, s-x-provider-detail-update, s-x-provider-states, s-x-provider-add, acp-label, acp-detail). */
let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});
afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ offline: false });
});

const engine = (patch: Partial<EngineStatus>): EngineStatus => ({
  id: "claude", name: "Claude Code", tier: "native", installed: true, path: "/opt/homebrew/bin/claude", version: "2.1.318", auth: "logged_in",
  latest: null, support: "tested", update_command: null, sign_in_command: null, updating: false, problem: null, capabilities: {}, ...patch,
} as unknown as EngineStatus);
const entry = (patch: Partial<ProviderEntry>): ProviderEntry => ({ id: "claude", name: "Claude Code", group: "in_use", labels: [], registered: true, openable: true, ...patch });
const detailStore = { instances: [], raw: [], disabled: false, save: async () => null } as never;

it("s-providers: lists each provider with its version and status, an Edit on instances, and the Add provider, Check again, history import and ACP registry rows", async () => {
  seedPreference(mock, "disabled_engines", []);
  const personal = engine({ id: "personal", name: "Claude Code · Personal", instance_of: "claude", account: "sam@example.com" });
  const codex = engine({ id: "codex", name: "Codex", version: "0.166.0" });
  const goose = engine({ id: "goose", name: "Goose", tier: "acp", version: "1.4.0", auth: "logged_out", path: "/opt/homebrew/bin/goose" });
  const store = { raw: [], instances: [{ id: "personal", driver: "claude", enabled: true }], disabled: false, error: null, conflict: false, save: vi.fn(), reload: vi.fn() };
  render(<ProviderTable store={store} onOpen={() => undefined} onEdit={() => undefined} engines={[personal, codex, goose]} catalog={{ providers: [
    entry({ id: "personal", name: "Claude Code · Personal" }), entry({ id: "codex", name: "Codex" }), entry({ id: "goose", name: "Goose", labels: ["signed_out"] }),
  ] }} />);
  const table = await screen.findByRole("table", { name: "Providers" });
  for (const name of ["Provider", "Version", "Status", "In use"]) expect(within(table).getByRole("columnheader", { name: new RegExp(`^${name}`) })).toBeVisible();
  const rowOf = (name: string) => within(table).getByText(name, { selector: ".name" }).closest("[role=row]") as HTMLElement;
  const claude = rowOf("Claude Code");
  expect(within(claude).getByText("Personal · sam@example.com")).toBeVisible();
  expect(within(claude).getByText("2.1.318")).toBeVisible();
  expect(within(claude).getByText("Ready")).toBeVisible();
  expect(within(claude).getByRole("button", { name: "Edit Claude Code · Personal" })).toBeVisible();
  expect(within(rowOf("Codex")).getByText("0.166.0")).toBeVisible();
  expect(within(rowOf("Codex")).queryByRole("button", { name: /^Edit/ })).toBeNull();
  const goose_ = rowOf("Goose");
  expect(within(goose_).getByText("via ACP")).toBeVisible();
  expect(within(goose_).getByText("1.4.0")).toBeVisible();
  expect(within(goose_).getByText("Signed out")).toBeVisible();
});

it("s-providers: the page has Add provider, Recheck, Agent history import, and the ACP registry row", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({}), engine({ id: "codex", name: "Codex", version: "0.166.0" })], error: null, loading: false } });
  render(<ProvidersSection />);
  expect(await screen.findByRole("button", { name: "Add provider" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Add engine" })).toBeNull();
  const actions = document.querySelector("[data-pw-index-actions]") as HTMLElement;
  expect(within(actions).getByRole("button", { name: "Recheck" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: /^Advanced/ }));
  expect(screen.getByText("Agent history import")).toBeVisible();
  expect(screen.getByText("Import past local agent sessions without changing original files.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Import…" })).toBeVisible();
  expect(screen.getByText("ACP registry")).toBeVisible();
  expect(screen.getByText("Install extra agents that support the Agent Client Protocol.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Browse" })).toBeVisible();
});

it("s-x-provider-detail: one provider's page shows Version, Login with the account, Location and its models, custom ones with Remove", async () => {
  const read = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["custom_models"] }).body as { catalog: { version: string }; rows: { revision: string }[] };
  mock.handle("PUT", "/api/settings/preferences", { scope: {}, membership_version: read.catalog.version, if_match: { custom_models: read.rows[0]?.revision },
    edits: { custom_models: { op: "set", value: [{ engine: "claude", id: "sonnet-5-5-1m", label: "sonnet-5-5-1m" }, { engine: "claude", id: "haiku-5-5-fast", label: "haiku-5-5-fast" }] } } });
  render(<ProviderDetail engine={engine({ account: "sam@example.com" })} store={detailStore} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getByRole("heading", { name: "Claude Code" })).toBeVisible();
  expect(screen.getByText("Version")).toBeVisible();
  expect(screen.getByText("2.1.318")).toBeVisible();
  expect(screen.getByRole("button", { name: "Check for update" })).toBeVisible();
  expect(screen.getByText("Login")).toBeVisible();
  expect(screen.getByText("Signed in as sam@example.com")).toBeVisible();
  expect(screen.getByText("Location")).toBeVisible();
  const locationPath = screen.getByText("/opt/homebrew/bin/claude");
  expect(locationPath).toBeVisible();
  expect(locationPath).toHaveAttribute("title", "/opt/homebrew/bin/claude");
  expect(screen.getByText("Models", { selector: "p" })).toBeVisible();
  await screen.findByRole("switch", { name: "Show sonnet-5-5-1m" });
  expect(screen.getAllByText("Custom")).toHaveLength(2);
  expect(screen.getByRole("button", { name: "Remove sonnet-5-5-1m" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove haiku-5-5-fast" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Add custom model" })).toBeVisible();
  // The design also draws a Sign out button next to the account; the app has none.
});

it("s-x-provider-detail-update: an ACP agent with a newer version and no sign-in says so, offers the update and the sign-in command, and a Remove", async () => {
  const goose = engine({ id: "goose", name: "Goose", tier: "acp", version: "1.4.0", latest: "1.5.0", update_command: "brew upgrade goose", auth: "logged_out",
    sign_in_command: "goose configure", path: "/opt/homebrew/bin/goose" });
  render(<ProviderDetail engine={goose} store={detailStore} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getByRole("heading", { name: "Goose" })).toBeVisible();
  expect(screen.getByText("1.4.0 · 1.5.0 is available")).toBeVisible();
  expect(screen.getByRole("button", { name: "Update to 1.5.0" })).toBeVisible();
  expect(screen.getByText("Not signed in")).toBeVisible();
  expect(screen.getByText("goose configure")).toBeVisible();
  expect(screen.getByRole("button", { name: "Check again" })).toBeVisible();
  expect(screen.getByText("/opt/homebrew/bin/goose")).toBeVisible();
  expect(screen.getByText("Models", { selector: "p" })).toBeVisible();
  expect(screen.getByText("Sign in to see the models this account can use.")).toBeVisible();
  expect(screen.getByText("Removes this engine from Orbyn. Its sign-in and sessions stay with the engine.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove Goose" })).toHaveTextContent("Remove…");
});

it("s-x-provider-states: while the engines are read the list says it is loading", () => {
  useWorkspace.setState({ engines: { data: null, error: null, loading: true } as never });
  render(<ProvidersSection />);
  expect(screen.getByRole("status")).toHaveTextContent("Loading providers");
});

it("s-x-provider-states: with no engines the list says No providers yet and offers Add provider and the ACP registry", async () => {
  useWorkspace.setState({ engines: { data: [], error: null, loading: false } });
  render(<ProvidersSection />);
  expect(await screen.findByRole("heading", { name: "No providers yet" })).toBeVisible();
  expect(screen.getByText("Add an agent installation to start threads.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Add provider" })).toBeVisible();
  expect(screen.getByRole("button", { name: "ACP registry" })).toBeVisible();
});

it("s-x-provider-states: offline, the list says the versions are from the last check and offers Check again, and keeps its rows", async () => {
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  useConnection.setState({ offline: true });
  render(<ProvidersSection />);
  expect(await screen.findByText(/^You’re offline\. Versions and sign-ins are from the last check( at \d{2}:\d{2})?\.$/)).toBeVisible();
  // Check again in the offline banner and Recheck in the index header.
  expect(screen.getByRole("button", { name: "Check again" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Recheck" })).toBeVisible();
  // The one Claude engine has one row with its runtime and version.
  expect(screen.getAllByText(/2\.1\.318/)).toHaveLength(1);
});

it("s-x-provider-add: the unified Add provider view lists detected engines, all 12 families without Planned, custom command, and ACP registry", async () => {
  const onOpen = vi.fn();
  const onAddInstance = vi.fn();
  const onAddLocalAcp = vi.fn();
  const user = userEvent.setup();
  const claude = engine({});
  const codex = engine({ id: "codex", name: "Codex", version: "0.166.0", path: "/opt/homebrew/bin/codex" });
  useWorkspace.setState({ engines: { data: [claude, codex], error: null, loading: false } });

  render(
    <AddProviderView
      onBack={() => undefined}
      onOpen={onOpen}
      onAddInstance={onAddInstance}
      onAddLocalAcp={onAddLocalAcp}
      catalogOverride={{ providers: [] }}
    />,
  );

  expect(screen.getByRole("heading", { name: "Add provider" })).toBeVisible();
  const table = await screen.findByRole("table", { name: "Add provider" });
  const providersGroup = within(table).getByRole("rowgroup", { name: "Providers" });
  const registryGroup = await within(table).findByRole("rowgroup", { name: "ACP registry" });

  expect(within(providersGroup).getByText("Claude Code", { selector: ".name" })).toBeVisible();
  expect(within(providersGroup).getByText("/opt/homebrew/bin/claude · 2.1.318")).toBeVisible();
  expect(within(providersGroup).getByText("Codex", { selector: ".name" })).toBeVisible();
  expect(within(providersGroup).getByText("/opt/homebrew/bin/codex · 0.166.0")).toBeVisible();

  for (const name of ["Claude Code", "Codex", "OpenCode", "Cursor", "Pi", "Kiro", "Muse", "FX", "Custom local ACP command", "Antigravity", "Grok", "Gemini"]) {
    expect(within(providersGroup).getByText(name, { selector: ".name" })).toBeVisible();
  }
  expect(within(table).queryByText("Planned")).toBeNull();
  expect(within(table).queryByText("Not built yet")).toBeNull();

  await user.click(within(providersGroup).getByRole("button", { name: "Add instance for Claude Code" }));
  expect(onAddInstance).toHaveBeenCalledWith(claude);
  await user.click(within(providersGroup).getByRole("button", { name: "Add custom command" }));
  expect(onAddLocalAcp).toHaveBeenCalledTimes(1);

  expect(within(registryGroup).getByRole("button", { name: "Install Goose" })).toBeVisible();
});

it("acp-label: an ACP registry agent row in Settings › Providers shows its name, version and Ready with no ACP protocol label or row", async () => {
  seedPreference(mock, "disabled_engines", []);
  const goose = engine({ id: "goose", name: "Goose", tier: "acp", version: "1.4.0", auth: "not_applicable", path: "/opt/homebrew/bin/goose" });
  const store = { raw: [], instances: [], disabled: false, error: null, conflict: false, save: vi.fn(), reload: vi.fn() };
  render(<ProviderTable store={store} onOpen={() => undefined} onEdit={() => undefined} engines={[goose]} catalog={{ providers: [
    entry({ id: "goose", name: "Goose" }),
  ] }} />);
  const table = await screen.findByRole("table", { name: "Providers" });
  const row = within(table).getByText("Goose", { selector: ".name" }).closest("[role=row]") as HTMLElement;
  const mark = row.querySelector<HTMLElement>(".set-mark");
  expect(mark).toHaveAttribute("title", "Goose");
  const logo = mark?.querySelector<SVGElement>("svg.provider-logo");
  expect(logo).toHaveAttribute("data-provider", "custom");
  expect(logo).toHaveAttribute("aria-hidden", "true");
  expect(within(row).getByText("Goose")).toBeVisible();
  expect(within(row).getByText("via ACP")).toBeVisible();
  expect(within(row).getByText("1.4.0")).toBeVisible();
  expect(within(row).getByText("Ready")).toBeVisible();
  expect(within(row).queryByText(/Prefers ACP v2|falls back to v1|ACP v2|ACP v1|\bProtocol\b/i)).toBeNull();
});

it("acp-detail: an ACP agent detail page shows its name, Version and Check for update with no protocol row", async () => {
  const goose = engine({ id: "goose", name: "Goose", tier: "acp", version: "1.4.0", latest: null, auth: "not_applicable", path: "/opt/homebrew/bin/goose" });
  render(<ProviderDetail engine={goose} store={detailStore} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getByRole("button", { name: "Providers" })).toBeVisible();
  expect(screen.getByRole("heading", { name: "Goose" })).toBeVisible();
  expect(screen.getByText("Version")).toBeVisible();
  expect(screen.getByText("1.4.0")).toBeVisible();
  expect(screen.getByRole("button", { name: "Check for update" })).toBeVisible();
  await screen.findByRole("button", { name: "Add custom model" });
  expect(screen.queryByText(/Prefers ACP v2|falls back to v1|ACP v2|ACP v1|\bProtocol\b/i)).toBeNull();
  expect(screen.queryByText(/Google’s official Gemini CLI directly over ACP/)).toBeNull();
});

it("renders Gemini CLI in ProviderTable and ProviderDetail with its logo, direct ACP notice, and uninstalled setup guidance", async () => {
  seedPreference(mock, "disabled_engines", []);
  const installedGemini = engine({
    id: "gemini",
    name: "Gemini CLI",
    tier: "acp",
    version: "0.31.0",
    auth: "not_applicable",
    path: "/opt/homebrew/bin/gemini",
  });
  const store = { raw: [], instances: [], disabled: false, error: null, conflict: false, save: vi.fn(), reload: vi.fn() };
  const onOpen = vi.fn();
  render(
    <ProviderTable
      store={store}
      onOpen={onOpen}
      onEdit={() => undefined}
      engines={[installedGemini]}
      catalog={{ providers: [entry({ id: "gemini", name: "Gemini CLI" })] }}
    />,
  );
  const table = await screen.findByRole("table", { name: "Providers" });
  const row = within(table).getByText("Gemini CLI", { selector: ".name" }).closest("[role=row]") as HTMLElement;
  expect(row.querySelector("svg.provider-logo")).toHaveAttribute("data-provider", "gemini");
  await userEvent.setup().click(within(row).getByRole("button", { name: "Gemini CLI" }));
  expect(onOpen).toHaveBeenCalledWith("gemini");

  const missingGemini = engine({
    id: "gemini",
    name: "Gemini CLI",
    tier: "acp",
    installed: false,
    version: null,
    path: null,
    auth: "unknown",
    install_command: "npm install -g --ignore-scripts @google/gemini-cli",
  });
  mock.setEngines([missingGemini]);
  render(<ProviderDetail engine={missingGemini} store={detailStore} onBack={() => undefined} onEdit={() => undefined} />);
  expect(await screen.findByRole("link", { name: "Open Gemini CLI’s instructions · geminicli.com" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Install Gemini CLI" })).toHaveAttribute(
    "title",
    "npm install -g --ignore-scripts @google/gemini-cli",
  );
  expect(screen.getByText("brew install gemini-cli")).toBeVisible();
  expect(screen.getByText(/Run gemini to sign in with Google; Orbyn never stores Google credentials\./)).toBeVisible();
  expect(
    screen.getByText("Orbyn runs Google’s official Gemini CLI directly over ACP with your own CLI login and no credential proxy, and never stores or extracts tokens."),
  ).toBeVisible();
});
