import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { EngineStatus } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { KeybindingsSection } from "../pages/Keybindings";
import { AboutSection } from "./AboutSection";
import { DiffsSection } from "./DiffsSection";
import { AppearanceSection } from "../pages/Appearance";
import { useUi } from "../../../product/state/ui";
import { ProviderTable } from "../providers/ProviderTable";
import { detailsMenuItems } from "../../../product/ui/details";
import { installMockFetch } from "../../../test-support";
import { DRAFT_KEY } from "../../../product/state/draftStore";
import { wireWrites } from "../../../wire.test-support";
import { preferenceWrites } from "../rows/preferenceWrites.test-support";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});
afterEach(() => vi.restoreAllMocks());

const store = { raw: [], instances: [{ id: "codex", driver: "codex", enabled: true }], disabled: false, error: null, conflict: false,
  save: vi.fn(), reload: vi.fn() };
const engine = (patch: Partial<EngineStatus>): EngineStatus => ({
  id: "claude", name: "Claude Code", tier: "native", installed: true, path: "/bin/claude", version: "2.1.318", auth: "logged_in",
  latest: null, support: "tested", update_command: null, sign_in_command: null, updating: false, problem: null, ...patch,
} as EngineStatus);

it("shows each provider's state in the table and opens its editor from Edit", async () => {
  const user = userEvent.setup();
  const edit = vi.fn();
  render(<ProviderTable store={store} onOpen={() => undefined} onEdit={edit} engines={[
    engine({}),
    engine({ id: "codex", name: "Codex", version: "0.98", auth: "logged_out", sign_in_command: "codex login" }),
    engine({ id: "gemini", name: "Gemini CLI", tier: "acp", version: "0.31", latest: "0.33" }),
  ]} />);
  const rows = screen.getAllByRole("row").slice(1);
  expect(within(rows[0]!).getByText("Ready")).toBeVisible();
  expect(within(rows[1]!).getByText("codex login")).toBeVisible();
  expect(within(rows[2]!).getByText("Update 0.33")).toBeVisible();
  expect(within(rows[2]!).getByText("via ACP")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Edit Codex" }));
  expect(edit).toHaveBeenCalledWith("codex");
});

it("draws shortcuts as key caps and names the command a shortcut clashes with", async () => {
  mock.setKeybindings({
    path: "keys.json", issues: [],
    rules: [
      { key: "mod+k", command: "commandPalette.toggle", when: null, remove: false },
      { key: "mod+backspace", command: "thread.archive", when: null, remove: false },
    ],
    conflicts: [{ key: "mod+backspace", when: null, commands: ["thread.archive", "Delete"] }],
  });
  render(<KeybindingsSection />);
  expect(await screen.findByText("Search chats")).toBeVisible();
  expect(screen.getByText(/Archive thread and Delete both use/)).toBeVisible();
  await userEvent.type(screen.getByRole("textbox", { name: "Filter keybindings" }), "archive");
  expect(screen.queryByText("Search chats")).toBeNull();
});

it("s-x-licences: opens the licence lists from About and narrows them by package name", async () => {
  const user = userEvent.setup();
  render(<AboutSection />);
  await user.click(await screen.findByRole("button", { name: "View" }));
  const table = screen.getByRole("table", { name: "Packages" });
  const before = within(table).getAllByRole("row").length;
  await user.type(screen.getByRole("textbox", { name: "Find a package" }), "zzzz-no-such-package");
  expect(within(table).getAllByRole("row")).toHaveLength(1);
  expect(before).toBeGreaterThan(1);
  await user.click(screen.getByRole("button", { name: "About" }));
  expect(screen.getByRole("button", { name: "View" })).toBeVisible();
});

it("lists the installed agent CLIs and their versions on About", async () => {
  useWorkspace.setState({ engines: { data: [engine({}), engine({ id: "codex", name: "Codex", version: "0.98" }), engine({ id: "x", name: "Work", instance_of: "claude" })], error: null, loading: false } });
  render(<AboutSection />);
  expect(await screen.findByText("Claude Code 2.1.318 · Codex 0.98")).toBeVisible();
});

it("leads the About card with the 40 px mark tile, not a lettered placeholder", async () => {
  const { container } = render(<AboutSection />);
  const tile = container.querySelector(".set-card .logo-tile");
  expect(tile).toHaveAttribute("data-size", "40");
  expect(tile?.querySelector("svg.logo")).toHaveAttribute("data-logo", "28");
  expect(container.querySelector(".set-card img")).toBeNull();
});

it("s-about: lists the five About rows the design draws, and the orbyn.dev link, with no platform line", async () => {
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  render(<AboutSection />);
  expect(await screen.findByText(/^Orbyn Engineering/)).toBeVisible();
  expect(screen.queryByText(/^Platform /)).toBeNull();
  expect(screen.getByText("Check for updates automatically", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("Agent CLIs")).toBeVisible();
  expect(screen.getByText("Open-source licences")).toBeVisible();
  expect(screen.getByText("Website, documentation and release notes")).toBeVisible();
  expect(screen.getByRole("link", { name: "Open" })).toHaveAttribute("href", "https://orbyn.dev");
});

it("sets when app updates install from About", async () => {
  const user = userEvent.setup();
  render(<AboutSection />);
  const group = await screen.findByRole("radiogroup", { name: "Install app updates" });
  expect(within(group).getByRole("radio", { name: "Notify me" })).toBeChecked();
  await user.click(within(group).getByRole("radio", { name: "Off" }));
  await waitFor(() => expect(preferenceWrites().some((write) => write.edits.app_update_mode?.op === "set"
    && write.edits.app_update_mode.value === "off")).toBe(true));
});

it("says an app update is downloaded on the About card and offers Later and Restart to update", async () => {
  const updates = { app: { current: "0.42.1", latest: "0.43.0", notes: null, mode: "desktop", can_apply: true, blocked_reason: null, unconfigured: false, phase: "ready", release_id: "release-1", operation: 1, downloaded: 10n, total: 10n } };
  useWorkspace.setState({ updates: { data: updates as never, error: null, loading: false } });
  const user = userEvent.setup();
  render(<AboutSection />);
  expect(await screen.findByText("Update 0.43.0 downloaded")).toBeVisible();
  expect(screen.getByRole("button", { name: "Restart to update" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Later" }));
  expect(screen.queryByText("Update 0.43.0 downloaded")).toBeNull();
  useWorkspace.setState({ updates: { data: null, error: null, loading: false } as never });
});

it("turns whitespace-only changes out of the diff from Settings, the same switch the Changes menu has", async () => {
  const user = userEvent.setup();
  render(<DiffsSection />);
  const toggle = await screen.findByRole("switch", { name: "Ignore whitespace changes" });
  expect(toggle).not.toBeChecked();
  await user.click(toggle);
  expect(useUi.getState().diffIgnoreWhitespace).toBe(true);
  useUi.getState().setPrefs({ diffIgnoreWhitespace: false });
});

it("shows Font smoothing on a Mac client", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  render(<AppearanceSection />);
  await userEvent.click(screen.getByRole("button", { name: /^More appearance/ }));
  expect(screen.getByRole("switch", { name: "Font smoothing" })).toBeInTheDocument();
});

it("leaves Font smoothing out on a Windows client", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  render(<AppearanceSection />);
  await userEvent.click(screen.getByRole("button", { name: /^More appearance/ }));
  expect(screen.queryByRole("switch", { name: "Font smoothing" })).toBeNull();
});

it("shows Font smoothing through a Mac user agent when navigator.platform is empty", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("");
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X)");
  render(<AppearanceSection />);
  await userEvent.click(screen.getByRole("button", { name: /^More appearance/ }));
  expect(screen.getByRole("switch", { name: "Font smoothing" })).toBeInTheDocument();
});

it("leaves Font smoothing out for an iPhone user agent that says like Mac OS X", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("");
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)");
  render(<AppearanceSection />);
  await userEvent.click(screen.getByRole("button", { name: /^More appearance/ }));
  expect(screen.queryByRole("switch", { name: "Font smoothing" })).toBeNull();
});

it("changes sidebar visibility without resetting a migrated width, reading column or ordering", async () => {
  useUi.setState({ workspaceLayout: "reading", sidebarCollapsed: true, sidebarWidth: 267, sidebarWidthCustom: true,
    threadSort: "created_at", chatWidth: "wide", multilineRows: true });
  render(<AppearanceSection />);
  await userEvent.click(screen.getByRole("switch", { name: "Show sidebar" }));
  expect(useUi.getState()).toMatchObject({ sidebarCollapsed: false, sidebarWidth: 267, sidebarWidthCustom: true,
    threadSort: "created_at", chatWidth: "wide", multilineRows: true });
  expect(screen.getAllByText("Any installed font name")).toHaveLength(2);
});

it("labels every action and context in words, keeps the ids in a tooltip, copies an id from the row menu, and searches both", async () => {
  mock.setKeybindings({
    path: "/tmp/keybindings.json", issues: [], conflicts: [],
    rules: [
      { key: "mod+b", command: "sidebar.toggle", when: null, remove: false },
      { key: "mod+j", command: "rightPanel.new", when: "rightPanelOpen && terminalFocus", remove: false },
    ],
  });
  const user = userEvent.setup();
  // user-event installs its own clipboard on setup, so the stand-in goes in after it.
  const write = vi.fn(async () => undefined);
  Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
  render(<KeybindingsSection />);
  const label = await screen.findByText("Toggle sidebar");
  expect(label).toHaveAttribute("title", "sidebar.toggle");
  expect(screen.queryByText("sidebar.toggle")).toBeNull();
  expect(screen.getByText("New right panel tab")).toBeVisible();
  expect(screen.getByText("Anywhere")).toBeVisible();
  expect(screen.getByText("When the right panel is open and the terminal is focused")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "More for New right panel tab" }));
  await user.click(await screen.findByRole("menuitem", { name: "Copy id" }));
  expect(write).toHaveBeenCalledWith("rightPanel.new");
  await user.type(screen.getByRole("textbox", { name: "Filter keybindings" }), "rightPanel.new");
  expect(screen.queryByText("Toggle sidebar")).toBeNull();
});

it("names the two panel toggles Toggle Changes and Toggle Browser and shows where the file is stored", async () => {
  mock.setKeybindings({
    path: "/tmp/keybindings.json", issues: [], conflicts: [],
    rules: [
      { key: "mod+d", command: "diff.toggle", when: "!terminalFocus", remove: false },
      { key: "mod+shift+j", command: "preview.toggle", when: null, remove: false },
    ],
  });
  render(<KeybindingsSection />);
  expect(await screen.findByText("Toggle Changes")).toBeVisible();
  expect(screen.getByText("Toggle Browser")).toBeVisible();
  expect(screen.getByText("Stored in")).toBeVisible();
  expect(screen.getByText("/tmp/keybindings.json")).toBeVisible();
});

it("lists the Details popover rows with the outside editor named in full", () => {
  expect(detailsMenuItems().map((item) => item.label)).toContain("Open in an outside editor");
  expect(detailsMenuItems().map((item) => item.label)).not.toContain("Open in editor");
});

it("starts triage by opening a draft holding the playbook, and sends nothing", async () => {
  // The mock service has no triage route, so the page's own fetch is answered with the playbook the real service builds.
  const service = fetch;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => String(url) === "/api/triage/playbook"
    ? new Response(JSON.stringify({ prompt: "Triage this install.", source_url: "https://example.test/src", source_exact: true }), { status: 200, headers: { "content-type": "application/json" } })
    : service(url, init)));
  const user = userEvent.setup();
  render(<AboutSection />);
  expect(await screen.findByText("Starts a thread with a support playbook for this version. Nothing is sent until you send it.")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Start triage" }));
  await vi.waitFor(() => expect(useUi.getState().drafts[DRAFT_KEY]).toBe("Triage this install."));
  expect(window.location.hash).toContain("new");
  expect(wireWrites().filter((call) => !call.path.endsWith("/preferences/query"))).toEqual([]);
});

it("says why triage couldn't start and opens no draft", async () => {
  mock.fail("/api/triage/playbook", 1, 500, "internal", "The playbook is missing.");
  useUi.getState().setDraft(DRAFT_KEY, "");
  const user = userEvent.setup();
  render(<AboutSection />);
  await user.click(await screen.findByRole("button", { name: "Start triage" }));
  await vi.waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Couldn't start triage: The playbook is missing."));
  expect(useUi.getState().drafts[DRAFT_KEY]).toBeUndefined();
});

it("s-x-about: About draws the card with the version, Platform, Check for updates automatically, Agent CLIs with Check, Triage a problem, Open-source licences and orbyn.dev, in that order", async () => {
  mock.patchInfo({ platform: "macos" });
  useWorkspace.setState({ engines: { data: [engine({}), engine({ id: "codex", name: "Codex", version: "0.166.0" })], error: null, loading: false } });
  const { container } = render(<AboutSection />);
  expect(await screen.findByText("Platform")).toBeVisible();
  const lines = [...container.querySelectorAll(".setting-line")];
  const titles = lines.map((line) => line.querySelector(".setting-line-title, [class*='title']")?.textContent ?? line.textContent ?? "");
  const at = (text: string) => lines.findIndex((line) => line.textContent?.startsWith(text));
  expect(at("Platform")).toBeGreaterThanOrEqual(0);
  const order = ["Platform", "Check for updates automatically", "Agent CLIs", "Triage a problem", "Open-source licences", "orbyn.dev"].map(at);
  expect(order.every((index) => index >= 0), titles.join(" | ")).toBe(true);
  expect([...order].sort((a, b) => a - b)).toEqual(order);
  expect(lines[at("Platform")]).toHaveTextContent("macOS");
  expect(screen.getByText(/^Orbyn Engineering /)).toBeVisible();
  expect(screen.getByRole("switch", { name: /Check for updates automatically/ })).toBeInTheDocument();
  expect(screen.getByText("Claude Code 2.1.318 · Codex 0.166.0")).toBeVisible();
  expect(screen.getByRole("button", { name: "Check" })).toBeVisible();
  expect(screen.getByText("Starts a thread with a support playbook for this version. Nothing is sent until you send it.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Start triage" })).toBeVisible();
  expect(screen.getByRole("button", { name: "View" })).toBeVisible();
  expect(screen.getByText("Website, documentation and release notes")).toBeVisible();
  expect(screen.getByRole("link", { name: "Open" })).toHaveAttribute("href", "https://orbyn.dev");
  // The frame draws a Third-party notices row, tagged Not for the beta; the build has none.
  expect(screen.queryByText("Third-party notices")).toBeNull();
});

it("s-x-about-triage-error: when triage can't start, a toast says why with the service's reason, and no draft opens", async () => {
  mock.fail("/api/triage/playbook", 1, 500, "internal", "The playbook is missing.");
  useUi.getState().setDraft(DRAFT_KEY, "");
  useUi.setState({ toasts: [] });
  const user = userEvent.setup();
  render(<AboutSection />);
  await user.click(await screen.findByRole("button", { name: "Start triage" }));
  await vi.waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Couldn't start triage: The playbook is missing."]));
  expect(useUi.getState().drafts[DRAFT_KEY]).toBeUndefined();
  expect(wireWrites().filter((call) => !call.path.endsWith("/preferences/query"))).toEqual([]);
});
