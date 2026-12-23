import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useUi } from "../../../product/state/ui";
import { Toasts } from "../../../product/ui/Toasts";
import { installMockFetch } from "../../../test-support";
import { useQuickLauncher } from "../../launcher/runtime";
import { KeybindingsSection } from "./Keybindings";

/** Settings > Keybindings as the Engineer designs draw it (frames s-keys, s-x-keys-when, s-x-keys-issues). */
let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useUi.setState({ toasts: [] });
  useQuickLauncher.setState({ status: "idle", state: null, errorMessage: null });
});
afterEach(() => {
  useQuickLauncher.setState({ status: "idle", state: null, errorMessage: null });
  vi.restoreAllMocks();
});

const rule = (key: string, command: string, when: string | null = null) => ({ key, command, when, remove: false });

it("s-keys: lists the shortcuts under a Find a shortcut field and names the two commands that share a key", async () => {
  mock.setKeybindings({
    path: "/tmp/keybindings.json", issues: [],
    rules: [
      rule("mod+b", "sidebar.toggle"), rule("mod+k", "commandPalette.toggle"), rule("mod+shift+b", "threadPanel.toggle"),
      rule("mod+j", "terminal.toggle"), rule("mod+d", "diff.toggle"), rule("mod+shift+j", "preview.toggle"),
      rule("mod+shift+f", "chat.find", "!terminalFocus"), rule("mod+shift+f", "projectSearch.toggle", "!terminalFocus"),
    ],
    conflicts: [{ key: "mod+shift+f", when: "!terminalFocus", commands: ["chat.find", "projectSearch.toggle"] }],
  });
  render(<KeybindingsSection />);
  expect(screen.getByPlaceholderText("Find a shortcut")).toBeVisible();
  expect(await screen.findByText(/^Find in thread and Search projects both use .+ when the terminal isn’t focused\.$/)).toBeVisible();
  const table = screen.getByRole("table", { name: "Keybindings" });
  for (const name of ["Toggle sidebar", "Search chats", "Toggle side panel", "Toggle terminal", "Toggle Changes", "Toggle Browser", "Find in thread", "Search projects"]) {
    expect(within(table).getByText(name)).toBeVisible();
  }
});

it("s-x-keys-when: each row says in words when it applies, and Anywhere when it always does", async () => {
  mock.setKeybindings({
    path: "/tmp/keybindings.json", issues: [], conflicts: [],
    rules: [
      rule("mod+b", "sidebar.toggle"), rule("mod+shift+b", "threadPanel.toggle", "!terminalFocus"), rule("mod+d", "diff.toggle", "!terminalFocus"),
      rule("mod+d", "terminal.split", "terminalFocus"), rule("mod+shift+j", "preview.toggle"), rule("mod+r", "preview.refresh", "previewFocus"),
      rule("mod+t", "rightPanel.new", "rightPanelOpen && !terminalFocus"),
      rule("mod+shift+f", "chat.find", "!terminalFocus && !previewFocus"), rule("mod+shift+f", "projectSearch.toggle", "!terminalFocus"),
      rule("mod+enter", "composer.sendBackground", "composerFocus && draftRoute"),
      rule("mod+alt+enter", "composer.sendAndNewThread", "composerFocus && !draftRoute"),
      rule("mod+shift+1", "usage.period.day", "usagePageOpen"),
    ],
  });
  render(<KeybindingsSection />);
  const rowOf = async (label: string) => (await screen.findByText(label)).closest('[role="row"]') as HTMLElement;
  const expected: [string, string][] = [
    ["Toggle sidebar", "Anywhere"], ["Toggle side panel", "When the terminal isn’t focused"], ["Toggle Changes", "When the terminal isn’t focused"],
    ["Split terminal", "When the terminal is focused"], ["Toggle Browser", "Anywhere"], ["Refresh preview", "When the preview is focused"],
    ["New right panel tab", "When the right panel is open and the terminal isn’t focused"],
    ["Find in thread", "When the terminal isn’t focused and the preview isn’t focused"],
    ["Search projects", "When the terminal isn’t focused"],
    ["Send in the background", "When the composer is focused and a new thread is being drafted"],
    ["Send and start a new thread", "When the composer is focused and a thread is open"],
    ["Show usage by day", "When the Usage page is open"],
  ];
  for (const [label, when] of expected) expect(within(await rowOf(label)).getByText(when)).toBeVisible();
  // The design also draws a ⌘Q, ⌘H and ⌘Tab reserved note and an Open file button next to Stored in; the app draws the Stored in path alone.
  expect(screen.getByText("Stored in")).toBeVisible();
  expect(screen.getByText("/tmp/keybindings.json")).toBeVisible();
});

it("s-x-keys-issues: a config file with skipped rules says how many problems it has and lists each one", async () => {
  mock.setKeybindings({
    path: "/tmp/keybindings.json", conflicts: [],
    issues: ["Rule 2 was skipped.", "Rule 5 was skipped."],
    rules: [rule("mod+b", "sidebar.toggle"), rule("mod+shift+b", "threadPanel.toggle", "!terminalFocus")],
  });
  render(<KeybindingsSection />);
  const banner = await screen.findByRole("alert");
  expect(banner).toHaveTextContent("2 problems in keybindings.json. The other shortcuts still work.");
  expect(screen.getByText("Rule 2 was skipped.")).toBeVisible();
  expect(screen.getByText("Rule 5 was skipped.")).toBeVisible();
  expect(screen.getByText("Toggle sidebar")).toBeVisible();
  expect(screen.getByText("Stored in")).toBeVisible();
});

it("offers Reset all only when custom overrides exist and confirms before restoring defaults", async () => {
  mock.setKeybindings({
    path: "/tmp/keybindings.json",
    issues: [],
    conflicts: [],
    rules: [
      { key: "mod+b", command: "sidebar.toggle", when: null, remove: false, custom: false, default_keys: ["mod+b"] },
      { key: "mod+shift+p", command: "commandPalette.toggle", when: "!terminalFocus", remove: false, custom: true, default_keys: ["mod+k"] },
    ],
  });
  render(<><KeybindingsSection /><Toasts /></>);
  const resetAll = await screen.findByRole("button", { name: "Reset all" });
  expect(resetAll).toBeVisible();
  fireEvent.click(resetAll);
  const dialog = await screen.findByRole("dialog", { name: "Reset all custom shortcuts?" });
  expect(within(dialog).getByText("1 custom shortcut will return to its default.")).toBeVisible();
  fireEvent.click(within(dialog).getByRole("button", { name: "Reset all" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() => expect(screen.queryByRole("button", { name: "Reset all" })).toBeNull());
  expect(await screen.findByText("Reset all shortcuts to defaults")).toBeVisible();
});

it("renders the desktop Quick launcher shortcut section inside Keybindings when supported", async () => {
  useQuickLauncher.setState({
    status: "ready",
    state: { supported: true, platform: "macos", shortcut_registered: true, visible: false } as never,
    errorMessage: null,
  });
  mock.setKeybindings({
    path: "/tmp/keybindings.json",
    issues: [],
    conflicts: [],
    rules: [rule("mod+b", "sidebar.toggle")],
  });
  render(<KeybindingsSection />);
  expect(await screen.findByRole("heading", { name: "Quick launcher" })).toBeVisible();
  expect(screen.getByText("Open the quick launcher from any app.")).toBeVisible();
});
