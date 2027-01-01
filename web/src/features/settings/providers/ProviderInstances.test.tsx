import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { EngineStatus, JsonValue } from "../../../api/types";
import type { ScopedPreferencesChange } from "../../../generated/ScopedPreferencesChange";
import type { ScopedPreferencesResult } from "../../../generated/ScopedPreferencesResult";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wire, wireWrites } from "../../../wire.test-support";
import { seedPreference } from "../rows/seedPreference.test-support";
import { ProvidersSection } from "./Providers";
import { makeEngine as engine } from "./workspace/tests/test-support";

const engines = () => [
  engine({ id: "claude", name: "Claude Code", tier: "native", path: "/opt/claude" }),
  engine({ id: "work", name: "Claude Code · Work", tier: "native", path: "/opt/work", instance_of: "claude" }),
  engine({ id: "acp-base", name: "Agent", tier: "acp", path: "/opt/agent" }),
];
let mock: MockApi;
/** The service reports these engines, and the page has read them. */
async function report(list: EngineStatus[]) {
  mock.setEngines(list);
  await useWorkspace.getState().refreshEngines();
}
/** What the service holds for the person's provider instances, with the catalogue version and revision a save must start from. */
const read = () => mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["provider_instances"] }).body as ScopedPreferencesResult;
const entries = () => read().rows[0]?.value as JsonValue[];
const changes = () => wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/settings/preferences").map((call) => call.body as ScopedPreferencesChange);
const instanceWrites = () => changes().filter((change) => change.edits.provider_instances);
const inUseWrites = () => changes().flatMap((change) => change.edits.disabled_engines ? [(change.edits.disabled_engines as { value: JsonValue }).value] : []);
const probes = () => wire().filter((call) => call.path === "/api/engines/probe-binary");
// The provider index draws inside the Providers workspace; wait for its table before acting.
const settled = () => screen.findByRole("table", { name: "Providers" });
/** Opens a provider's Account & Connection tab, where named accounts are edited, renamed and removed. */
async function openAccounts(user: ReturnType<typeof userEvent.setup>, provider: string) {
  const table = await screen.findByRole("table", { name: "Providers" });
  await user.click(within(table).getByRole("button", { name: `Open ${provider}` }));
  return screen.findByRole("tabpanel");
}

beforeEach(async () => {
  mock = installMockFetch();
  useUi.setState({ toasts: [] });
  seedPreference(mock, "provider_instances", [{ id: "work", driver: "claude", name: "Work", enabled: false, forward: "mine", program: "/opt/work" }, { id: "other", driver: "acp-base", enabled: true, forward: { nested: true } }]);
  seedPreference(mock, "disabled_engines", []);
  await report(engines());
});

describe("provider instance dialog", () => {
  it("keeps Save off until something changes, then saves through environment CAS and keeps peers", async () => {
    const user = userEvent.setup(); render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    await user.click(await screen.findByRole("button", { name: "Edit account: Claude Code · Work" }));
    const dialog = await screen.findByRole("dialog", { name: /Edit/ });
    const held = read();
    const save = within(dialog).getByRole("button", { name: "Save" });
    expect(save).toBeDisabled();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    const name = within(dialog).getByRole("textbox", { name: "Display name" });
    await user.clear(name); await user.type(name, "Work renamed");
    await user.click(within(dialog).getByRole("button", { name: "Colour #3b82f6" }));
    await user.click(save);
    await waitFor(() => expect(instanceWrites()).toHaveLength(1));
    expect(instanceWrites()[0]).toMatchObject({ scope: {}, membership_version: held.catalog.version, if_match: { provider_instances: held.rows[0]?.revision } });
    expect(entries()).toEqual([{ id: "work", driver: "claude", name: "Work renamed", accent: "#3b82f6", enabled: false, forward: "mine", program: "/opt/work" }, { id: "other", driver: "acp-base", enabled: true, forward: { nested: true } }]);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
  it("saves a Claude auto-compact window only inside its range", async () => {
    const user = userEvent.setup(); render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    await user.click(await screen.findByRole("button", { name: "Edit account: Claude Code · Work" }));
    const dialog = await screen.findByRole("dialog");
    const field = within(dialog).getByRole("textbox", { name: "Auto-compact window" });
    await user.type(field, "99999");
    expect(within(dialog).getByText("Use 100000 to 1000000.")).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();
    await user.clear(field); await user.type(field, "300000");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(entries()[0]).toMatchObject({ auto_compact_window: "300000" }));
  });
  it("saves Claude config directory and router base URL with URL validation", async () => {
    const user = userEvent.setup(); render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    await user.click(await screen.findByRole("button", { name: "Edit account: Claude Code · Work" }));
    const dialog = await screen.findByRole("dialog");
    const configDir = within(dialog).getByRole("textbox", { name: "Config directory" });
    const baseUrl = within(dialog).getByRole("textbox", { name: "Router base URL" });
    await user.type(configDir, "~/.claude-work");
    await user.type(baseUrl, "not-a-url");
    expect(within(dialog).getByText("Use an https:// URL or a loopback http:// URL.")).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();
    // Non-loopback http:// and URLs with userinfo must be rejected.
    await user.clear(baseUrl); await user.type(baseUrl, "http://router.example.com");
    expect(within(dialog).getByText("Use an https:// URL or a loopback http:// URL.")).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();
    await user.clear(baseUrl); await user.type(baseUrl, "https://user:pass@router.example.com");
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();
    // Loopback http:// is accepted.
    await user.clear(baseUrl); await user.type(baseUrl, "http://localhost:8787");
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeEnabled();
    await user.clear(baseUrl); await user.type(baseUrl, "https://router.example.com");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(entries()[0]).toMatchObject({
      config_dir: "~/.claude-work",
      base_url: "https://router.example.com",
    }));
  });
  it("names the reason under the path when the save is refused and leaves the list alone", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    await user.click(await screen.findByRole("button", { name: "Edit account: Claude Code · Work" }));
    const dialog = await screen.findByRole("dialog");
    const path = within(dialog).getByRole("textbox", { name: "Binary path" });
    await user.clear(path); await user.type(path, "/opt/claude");
    const before = entries();
    mock.fail("/api/settings/preferences", 1, 400, "invalid_input", "work names an empty program.");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByText("work names an empty program.")).toBeVisible();
    expect(entries()).toEqual(before);
    expect(path).toBeInvalid();
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeEnabled();
  });
  const openPath = async (user: ReturnType<typeof userEvent.setup>) => {
    render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    await user.click(await screen.findByRole("button", { name: "Edit account: Claude Code · Work" }));
    const dialog = await screen.findByRole("dialog");
    return { dialog, path: within(dialog).getByRole("textbox", { name: "Binary path" }), save: () => within(dialog).getByRole("button", { name: "Save" }) };
  };
  it("runs the program check when you leave the path field, not while you type", async () => {
    const user = userEvent.setup();
    const { dialog, path } = await openPath(user);
    await user.clear(path); await user.type(path, "/opt/claude");
    expect(probes()).toHaveLength(0);
    await user.tab();
    expect(await within(dialog).findByText("Found. Version 2.1.318.")).toBeVisible();
    expect(probes()).toEqual([{ method: "POST", path: "/api/engines/probe-binary", body: { path: "/opt/claude" } }]);
  });
  it("saves a bare program name the engines find on PATH", async () => {
    const user = userEvent.setup();
    const { dialog, path, save } = await openPath(user);
    await user.clear(path); await user.type(path, "my-agent"); await user.tab();
    expect(await within(dialog).findByText("Give the full path to the program.")).toBeVisible();
    expect(save()).toBeEnabled();
  });
  it("blocks Save on an absolute path with no file", async () => {
    const user = userEvent.setup();
    const { dialog, path, save } = await openPath(user);
    await user.clear(path); await user.type(path, "/opt/claud"); await user.tab();
    expect(await within(dialog).findByText("No file at this path.")).toBeVisible();
    expect(save()).toBeDisabled();
  });
  it("does not block Save when the program exists but its version check fails", async () => {
    const user = userEvent.setup();
    const { dialog, path, save } = await openPath(user);
    await user.clear(path); await user.type(path, "/opt/broken"); await user.tab();
    expect(await within(dialog).findByText("Its version command failed.")).toBeVisible();
    expect(save()).toBeEnabled();
  });
  it("turns a provider in use on or off for the scope, through the providers-in-use preference", async () => {
    const user = userEvent.setup(); render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    const toggle = await screen.findByRole("switch", { name: "Use Claude Code · Work" });
    await waitFor(() => expect(toggle).toBeEnabled());
    await user.click(toggle);
    await waitFor(() => expect(inUseWrites()).toEqual([["work"]]));
  });
  it("offers Edit on instances only", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    await screen.findByRole("button", { name: "Edit account: Claude Code · Work" });
    expect(screen.queryByRole("button", { name: "Edit account: Claude Code" })).toBeNull();
  });
});

describe("provider pages", () => {
  it("adds an instance from what was found, with the path filled in", async () => {
    const user = userEvent.setup(); render(<ProvidersSection />);
    await settled();
    await user.click(await screen.findByRole("button", { name: "Add provider" }));
    const addTable = await screen.findByRole("table", { name: "Add provider" });
    expect(within(addTable).getByText("/opt/claude · 2.1.318")).toBeVisible();
    await user.click(within(addTable).getByRole("button", { name: "Add instance for Claude Code" }));
    const editor = await screen.findByRole("dialog", { name: "Add Claude Code" });
    expect(within(editor).getByRole("textbox", { name: "Binary path" })).toHaveValue("/opt/claude");
    await user.type(within(editor).getByRole("textbox", { name: "Display name" }), "Personal");
    await user.click(within(editor).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(entries()).toHaveLength(3));
    expect(entries()[2]).toMatchObject({ id: "claude_personal", driver: "claude", name: "Personal", program: "/opt/claude", enabled: true });
  });
  it("names who is signed in under each provider, and the instance beside it", async () => {
    await report([engine({ id: "claude", name: "Claude Code", tier: "native", account: "sam@example.com" }),
      engine({ id: "work", name: "Claude Code · Work", tier: "native", instance_of: "claude", account: "sam@acme.com" }),
      engine({ id: "codex", name: "Codex", tier: "native", auth: "logged_out" })]);
    render(<ProvidersSection />);
    const table = await screen.findByRole("table", { name: "Providers" });
    expect(within(table).getByRole("button", { name: "Open Claude Code" })).toBeVisible();
    expect(screen.getByText("Signed in · sam@example.com")).toBeVisible();
    expect(screen.getByText("Work · sam@acme.com")).toBeVisible();
    expect(screen.getAllByText("Sign in required").length).toBeGreaterThan(0);
  });
  it("shows the signed-in account on the provider's page", async () => {
    const user = userEvent.setup();
    await report([engine({ id: "claude", name: "Claude Code", tier: "native", account: "sam@example.com" })]);
    render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    expect(await screen.findByText("Signed in as sam@example.com")).toBeVisible();
  });
  it("shows provider globals in Advanced without duplicating Native sessions or moved surfaces", async () => {
    const user = userEvent.setup();
    await report([engine({ id: "claude", name: "Claude Code", tier: "native" }), engine({ id: "codex", name: "Codex", tier: "native" })]);
    mock.setNativeSessionCount("claude", 12);
    mock.setNativeSessionCount("codex", 6);
    render(<ProvidersSection />);
    await user.click(await screen.findByRole("button", { name: /^Advanced/ }));
    expect(await screen.findByRole("switch", { name: "Check providers for updates" })).toBeVisible();
    expect(screen.getByRole("switch", { name: "Prefer saved logins" })).toBeVisible();
    expect(screen.queryByText("Native sessions")).toBeNull();
    expect(screen.queryByText("Agent history import")).toBeNull();
    expect(screen.queryByText("ACP registry")).toBeNull();
  });
  it("opens a provider and returns to the index", async () => {
    const user = userEvent.setup(); render(<ProvidersSection />);
    const table = await screen.findByRole("table", { name: "Providers" });
    await user.click(within(table).getByRole("button", { name: "Open Claude Code" }));
    expect(await screen.findByRole("heading", { name: "Claude Code" })).toBeVisible();
    expect(await screen.findByText("/opt/work")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "All providers" }));
    expect(await screen.findByRole("table", { name: "Providers" })).toBeVisible();
  });
  it("removes only the selected instance record", async () => {
    const user = userEvent.setup(); render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    await user.click(await screen.findByRole("button", { name: "Remove Claude Code · Work" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove Claude Code · Work?" });
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(entries()).toEqual([{ id: "other", driver: "acp-base", enabled: true, forward: { nested: true } }]));
  });
  it("opens a provider from the keyboard and Escape returns focus to its trigger", async () => {
    const user = userEvent.setup(); render(<ProvidersSection />);
    const table = await screen.findByRole("table", { name: "Providers" });
    const trigger = within(table).getByRole("button", { name: "Open Claude Code" });
    trigger.focus();
    expect(trigger).toHaveFocus();
    await user.keyboard("{Enter}");
    const heading = await screen.findByRole("heading", { name: "Claude Code" });
    await waitFor(() => expect(heading).toHaveFocus());
    await user.keyboard("{Escape}");
    await waitFor(() => expect(within(screen.getByRole("table", { name: "Providers" })).getByRole("button", { name: "Open Claude Code" })).toHaveFocus());
    expect(await screen.findByRole("table", { name: "Providers" })).toBeVisible();
  });
});

describe("local ACP command removal", () => {
  const localAcpEntry = { id: "acp_custom", driver: "_local_acp", name: "Custom ACP", enabled: true, program: "/opt/custom-acp" };
  it("manages a parentless local command in the index even after turning it off", async () => {
    const user = userEvent.setup();
    seedPreference(mock, "provider_instances", [...entries(), localAcpEntry]);
    await report([...engines(), engine({ id: "acp_custom", name: "Custom ACP", tier: "acp", instance_of: "_local_acp" })]);
    render(<ProvidersSection />);
    const index = within(await settled());
    const row = within((await index.findByText("via ACP")).closest("tr")!);
    expect(row.getByText("Custom ACP")).toBeVisible();
    expect((await row.findByText("Limited")).closest(".pw-pill")).toBeVisible();
    expect(row.queryByRole("button", { name: "Open Custom ACP" })).toBeNull();
    expect(index.queryByRole("button", { name: /Edit .*Work/ })).toBeNull();
    const toggle = row.getByRole("switch", { name: "Use Custom ACP" });
    await user.click(toggle);
    await waitFor(() => expect(toggle).not.toBeChecked());
    expect(inUseWrites()).toEqual([["acp_custom"]]);
    await user.click(row.getByRole("button", { name: "Edit Custom ACP" }));
    expect(await screen.findByRole("textbox", { name: "Executable" })).toHaveValue(localAcpEntry.program);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await user.click(toggle);
    await waitFor(() => expect(toggle).toBeChecked());
    expect(instanceWrites()).toEqual([]);
  });

  it.each([true, false])("derives command use from mixed project lists (off in both projects = %s)", async (bothOff) => {
    seedPreference(mock, "provider_instances", [localAcpEntry]);
    await report([engine({ id: "acp_custom", name: "Custom ACP", tier: "acp", instance_of: "_local_acp" })]);
    const handle = mock.handle.bind(mock);
    vi.spyOn(mock, "handle").mockImplementation((method, url, body, confirm) => {
      const result = handle(method, url, body, confirm);
      if (url === "/api/settings/preferences/query") {
        const row = (result.body as ScopedPreferencesResult).rows.find((entry) => entry.key === "disabled_engines");
        if (row) {
          row.value = null;
          row.mixed = true;
          row.members = [["acp_custom"], bothOff ? ["acp_custom", "claude"] : ["claude"]].map((value, index) => ({
            project_id: String(index), name: String(index), view: { ...row.environment, value },
          }));
        }
      }
      return result;
    });
    render(<ProvidersSection />);
    const row = within((await within(await settled()).findByText("via ACP")).closest("tr")!);
    if (bothOff) {
      const toggle = await row.findByRole("switch", { name: "Use Custom ACP" });
      expect(toggle).not.toBeChecked();
      expect(toggle).toBeDisabled();
    } else {
      expect(await row.findByText("Mixed")).toBeVisible();
      expect(row.queryByRole("switch")).toBeNull();
    }
    expect(inUseWrites()).toEqual([]);
  });

  it("keeps a disabled command editable and removable without claiming a runtime", async () => {
    const user = userEvent.setup();
    const peers = entries();
    seedPreference(mock, "provider_instances", [...peers, { ...localAcpEntry, enabled: false }]);
    await report([]);
    render(<ProvidersSection />);
    const row = within((await within(await settled()).findByText("via ACP")).closest("tr")!);
    expect(row.getByText("Disabled")).toBeVisible();
    expect(row.queryByRole("switch")).toBeNull();
    expect(row.getByRole("button", { name: "Edit Custom ACP" })).toBeEnabled();
    await user.click(row.getByRole("button", { name: "Remove Custom ACP" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove Custom ACP?" });
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(entries()).toEqual(peers));
    expect(instanceWrites()).toHaveLength(1);
  });

  const seedLocalAcp = async (parentless = false) => {
    seedPreference(mock, "provider_instances", [
      { id: "work", driver: "claude", name: "Work", enabled: false, forward: "mine", program: "/opt/work" },
      localAcpEntry,
      { id: "other", driver: "acp-base", enabled: true, forward: { nested: true } },
    ]);
    await report([
      ...engines(),
      engine({ id: "acp_custom", name: "Custom ACP", tier: "acp", path: "/opt/custom-acp", instance_of: parentless ? "_local_acp" : undefined }),
    ]);
  };

  it("shows Edit and Remove for a named local ACP account in Account & Connection", async () => {
    const user = userEvent.setup();
    await seedLocalAcp();
    render(<ProvidersSection />);
    await openAccounts(user, "Custom ACP");
    const edit = await screen.findByRole("button", { name: "Edit account: Custom ACP" });
    expect(edit).toHaveTextContent("Edit account");
    expect(edit.getAttribute("aria-label")?.startsWith("Edit account")).toBe(true);
    const remove = screen.getByRole("button", { name: "Remove Custom ACP" });
    expect(remove).toHaveTextContent("Remove…");
    expect(remove).toHaveClass("set-remove");
    expect(remove).toBeEnabled();
    expect(edit.parentElement).toBe(remove.parentElement);
    expect(screen.queryByRole("button", { name: "Remove Claude Code · Work" })).toBeNull();
  });

  it("confirms and removes only the _local_acp entry via CAS, keeping peers and refreshing engines", async () => {
    const user = userEvent.setup();
    await seedLocalAcp();
    render(<ProvidersSection />);
    await openAccounts(user, "Custom ACP");
    const held = read();
    const engineReadsBefore = wire().filter((call) => call.method === "GET" && call.path === "/api/engines").length;
    await user.click(await screen.findByRole("button", { name: "Remove Custom ACP" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove Custom ACP?" });
    expect(within(dialog).getByText("It leaves Orbyn’s list. Its sign-in and sessions stay with the engine.")).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(instanceWrites()).toHaveLength(1));
    expect(instanceWrites()[0]).toMatchObject({
      scope: {},
      membership_version: held.catalog.version,
      if_match: { provider_instances: held.rows[0]?.revision },
    });
    expect(entries()).toEqual([
      { id: "work", driver: "claude", name: "Work", enabled: false, forward: "mine", program: "/opt/work" },
      { id: "other", driver: "acp-base", enabled: true, forward: { nested: true } },
    ]);
    await waitFor(() => expect(wire().filter((call) => call.method === "GET" && call.path === "/api/engines").length).toBeGreaterThan(engineReadsBefore));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(useUi.getState().toasts.some((t) => t.text.includes("Custom ACP removed"))).toBe(true);
  });

  it("shows the error in ConfirmDialog and leaves provider_instances untouched when the write fails", async () => {
    const user = userEvent.setup();
    await seedLocalAcp();
    render(<ProvidersSection />);
    await openAccounts(user, "Custom ACP");
    const before = entries();
    await user.click(await screen.findByRole("button", { name: "Remove Custom ACP" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove Custom ACP?" });
    mock.fail("/api/settings/preferences", 1, 400, "invalid_input", "Could not save preferences.");
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    const alert = await within(dialog).findByRole("alert");
    expect(alert).toHaveTextContent("Could not save preferences.");
    expect(entries()).toEqual(before);
    expect(screen.getByRole("dialog", { name: "Remove Custom ACP?" })).toBeVisible();
  });

  it.each(["index", "connections"])("guards Remove for a running local ACP command in %s", async (surface) => {
    const user = userEvent.setup();
    await seedLocalAcp(surface === "index");
    useWorkspace.setState({
      threads: {
        t1: {
          id: "t1",
          project_id: "p1",
          title: "Debug build",
          engine: "acp_custom",
          model: null,
          cwd: "/code/app",
          worktree: null,
          skill_profile: null,
          scratch: false,
          created_at: "2026-01-01T00:00:00Z",
          updated_at: "2026-01-01T00:00:00Z",
          last_run_state: "running",
          active_run: {
            id: "r1",
            thread_id: "t1",
            state: "running",
            error: null,
            started_at: "2026-01-01T00:00:00Z",
            ended_at: null,
          },
        },
      },
    });
    let unmount: (() => void) | undefined;
    try {
      ({ unmount } = render(<ProvidersSection />));
      if (surface === "connections") await openAccounts(user, "Custom ACP");
      await screen.findByRole("switch", { name: "Use Custom ACP" });
      const remove = await screen.findByRole("button", { name: "Remove Custom ACP" });
      expect(remove).toBeDisabled();
      expect(remove).toHaveAttribute("title", "A thread is running on Custom ACP: “Debug build”. Stop it, then remove it.");
      expect(screen.getByText("A thread is running on Custom ACP: “Debug build”. Stop it, then remove it.")).toBeVisible();
    } finally {
      unmount?.();
      useWorkspace.setState({ threads: {} });
    }
  });
});

describe("extended instance editor fields", () => {
  it("validates environment variables and rejects secret-like keys before saving non-secret pairs", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    await user.click(await screen.findByRole("button", { name: "Edit account: Claude Code · Work" }));
    const dialog = await screen.findByRole("dialog");

    await user.click(within(dialog).getByRole("button", { name: "Add variable" }));
    const keyInput = within(dialog).getByRole("textbox", { name: "Environment key 1" });
    const valueInput = within(dialog).getByRole("textbox", { name: "Environment value 1" });

    await user.type(keyInput, "OPENAI_API_KEY");
    await user.type(valueInput, "sk-test");
    expect(within(dialog).getByText("Secret-like keys belong in Secret keys below.")).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();

    await user.clear(keyInput);
    await user.type(keyInput, "LOG_LEVEL");
    await user.clear(valueInput);
    await user.type(valueInput, "debug");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(entries()[0]).toMatchObject({ environment: { LOG_LEVEL: "debug" } }));
  });

  it("saves and removes write-only keychain secret keys without ever displaying secret values", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    await user.click(await screen.findByRole("button", { name: "Edit account: Claude Code · Work" }));
    const dialog = await screen.findByRole("dialog");

    const keyInput = await within(dialog).findByRole("textbox", { name: "Secret key name" });
    const valueInput = within(dialog).getByLabelText("Secret value") as HTMLInputElement;
    expect(valueInput.type).toBe("password");

    const secretText = "sk-live-never-render-this-value";
    await user.type(keyInput, "OPENAI_API_KEY");
    await user.type(valueInput, secretText);
    await user.click(within(dialog).getByRole("button", { name: "Add secret" }));

    expect(await within(dialog).findByText("OPENAI_API_KEY")).toBeVisible();
    expect(valueInput.value).toBe("");
    expect(dialog.textContent).not.toContain(secretText);
    expect(wireWrites()).toContainEqual({
      method: "PUT",
      path: "/api/settings/provider-instances/work/secrets/OPENAI_API_KEY",
      body: { value: secretText },
    });

    await user.click(within(dialog).getByRole("button", { name: "Remove secret OPENAI_API_KEY" }));
    expect(wireWrites().filter((call) => call.method === "DELETE")).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Remove secret" }));
    await waitFor(() => expect(within(dialog).queryByText("OPENAI_API_KEY")).toBeNull());
    expect(wireWrites()).toContainEqual({
      method: "DELETE",
      path: "/api/settings/provider-instances/work/secrets/OPENAI_API_KEY",
    });
  });

  it("saves optional per-project enablement checklist", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({
      projects: {
        data: [
          { id: "p-app", name: "App Repo", path: "/code/app", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-01-01T00:00:00Z" },
          { id: "p-api", name: "API Repo", path: "/code/api", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-01-01T00:00:00Z" },
        ],
        error: null,
        loading: false,
      },
    });
    render(<ProvidersSection />);
    await openAccounts(user, "Claude Code");
    await user.click(await screen.findByRole("button", { name: "Edit account: Claude Code · Work" }));
    const dialog = await screen.findByRole("dialog");

    await user.click(within(dialog).getByRole("checkbox", { name: "App Repo" }));
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(entries()[0]).toMatchObject({ projects: ["p-app"] }));
  });

  it("edits opencode server_url and launch_args, and antigravity auth/GCP fields", async () => {
    const user = userEvent.setup();
    seedPreference(mock, "provider_instances", [
      { id: "oc_team", driver: "opencode", name: "Team", enabled: true },
      { id: "ag_ent", driver: "antigravity", name: "Enterprise", enabled: true },
    ]);
    await report([
      engine({ id: "opencode", name: "OpenCode", tier: "acp", path: "/opt/opencode" }),
      engine({ id: "oc_team", name: "OpenCode · Team", tier: "acp", path: "/opt/opencode", instance_of: "opencode" }),
      engine({ id: "antigravity", name: "Antigravity", tier: "acp", path: "/opt/antigravity" }),
      engine({ id: "ag_ent", name: "Antigravity · Enterprise", tier: "acp", path: "/opt/antigravity", instance_of: "antigravity" }),
    ]);

    render(<ProvidersSection />);
    await openAccounts(user, "OpenCode");

    // OpenCode: server_url validation + launch_args
    await user.click(await screen.findByRole("button", { name: "Edit account: OpenCode · Team" }));
    let dialog = await screen.findByRole("dialog");
    const serverUrl = within(dialog).getByRole("textbox", { name: "Server URL" });
    await user.type(serverUrl, "https://user:pass@opencode.internal");
    expect(within(dialog).getByText("Use an http:// or https:// URL without embedded credentials.")).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();

    await user.clear(serverUrl);
    await user.type(serverUrl, "https://opencode.internal:4096");
    await user.type(within(dialog).getByRole("textbox", { name: "Launch arguments" }), "--verbose --port 4096");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(entries()[0]).toMatchObject({
      server_url: "https://opencode.internal:4096",
      launch_args: ["--verbose", "--port", "4096"],
    }));

    // Antigravity: auth_method, gcp_project, gcp_location
    await user.click(screen.getByRole("button", { name: "All providers" }));
    await openAccounts(user, "Antigravity");
    await user.click(await screen.findByRole("button", { name: "Edit account: Antigravity · Enterprise" }));
    dialog = await screen.findByRole("dialog");
    await user.selectOptions(within(dialog).getByRole("combobox", { name: "Auth method" }), "vertex");
    await user.type(within(dialog).getByRole("textbox", { name: "GCP project" }), "acme-prod");
    await user.type(within(dialog).getByRole("textbox", { name: "GCP location" }), "us-central1");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(entries()[1]).toMatchObject({
      auth_method: "vertex",
      gcp_project: "acme-prod",
      gcp_location: "us-central1",
    }));
  });

  it("pluralizes credential alias copy in the rebind dialog when multiple aliases are saved", async () => {
    const user = userEvent.setup();
    seedPreference(mock, "provider_instances", [
      { id: "oc_team", driver: "opencode", name: "Team", enabled: true, server_url: "https://old.example.com/v1" },
    ]);
    mock.handle("PUT", "/api/settings/provider-instances/oc_team/secrets/OPENAI_API_KEY", { value: "k1" });
    mock.handle("PUT", "/api/settings/provider-instances/oc_team/secrets/ANTHROPIC_API_KEY", { value: "k2" });
    await report([
      engine({ id: "opencode", name: "OpenCode", tier: "acp", path: "/opt/opencode" }),
      engine({ id: "oc_team", name: "OpenCode · Team", tier: "acp", path: "/opt/opencode", instance_of: "opencode" }),
    ]);
    render(<ProvidersSection />);
    await openAccounts(user, "OpenCode");
    await user.click(await screen.findByRole("button", { name: "Change endpoint: OpenCode · Team" }));
    const editor = await screen.findByRole("dialog", { name: "Edit OpenCode · Team" });
    const url = within(editor).getByRole("textbox", { name: "Server URL" });
    await user.clear(url);
    await user.type(url, "https://new.example.com/v1");
    await user.click(within(editor).getByRole("button", { name: "Save" }));
    const bind = await screen.findByRole("dialog", { name: /Send .* to a new endpoint\?/ });
    expect(within(bind).getByText("Credential aliases")).toBeVisible();
    expect(bind.textContent).toMatch(/The credentials .* are bound to old\.example\.com\.[\s\S]*will not send the credentials[\s\S]*until you bind them explicitly\./);
  });
});
