import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { KeybindingsView } from "../../../api/types";
import { invalidateKeybindingsCache, useGlobalKeys } from "../../../app/shell/keys";
import { useUi } from "../../../product/state/ui";
import { Toasts } from "../../../product/ui/Toasts";
import { installMockFetch } from "../../../test-support";
import { auditA11y } from "../../crew/shared/a11yAudit.test-support";
import { KeybindingsSection } from "./Keybindings";

function GlobalKeysHost() {
  useGlobalKeys({ name: "settings", section: "keybindings" });
  return null;
}

/** The structural audit over Remove shortcut: the open row menu, then the page with its Not set row and the Undo toast. */
let mock: MockApi;
beforeEach(() => {
  invalidateKeybindingsCache();
  mock = installMockFetch();
  useUi.setState({ toasts: [] });
});
afterEach(() => {
  invalidateKeybindingsCache();
  vi.restoreAllMocks();
});

it("passes the audit with the row menu open, and with the Not set row and the Undo toast", async () => {
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [
      { key: "mod+b", command: "sidebar.toggle", when: null, remove: false, custom: false, default_keys: ["mod+b"] },
      { key: "mod+j", command: "terminal.toggle", when: null, remove: false, custom: false, default_keys: ["mod+j"] },
    ],
  });
  const { container } = render(<><KeybindingsSection /><Toasts /></>);
  fireEvent.click(await screen.findByRole("button", { name: "More for Toggle sidebar" }));
  const menu = await screen.findByRole("menu", { name: "Keybinding actions" });
  expect(auditA11y(document.body)).toEqual([]);
  fireEvent.click(within(menu).getByRole("menuitem", { name: "Remove shortcut" }));
  expect(await screen.findByRole("button", { name: "Undo" })).toBeVisible();
  await waitFor(() => expect(screen.getByText("Not set")).toBeVisible());
  expect(auditA11y(container)).toEqual([]);
  expect(auditA11y(document.body)).toEqual([]);
});

it("suppresses duplicate Keybindings reloaded toast on Reset to default while keeping Undo (UX-274)", async () => {
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [
      { key: "mod+shift+p", command: "commandPalette.toggle", when: "!terminalFocus", remove: false, custom: true, default_keys: ["mod+k"] },
    ],
  });
  render(<><GlobalKeysHost /><KeybindingsSection /><Toasts /></>);
  fireEvent.click(await screen.findByRole("button", { name: "More for Search chats" }));
  const menu = await screen.findByRole("menu", { name: "Keybinding actions" });
  fireEvent.click(within(menu).getByRole("menuitem", { name: /Reset to default/ }));
  expect(await screen.findByText("Reset Search chats to default")).toBeVisible();
  expect(screen.getByRole("button", { name: "Undo" })).toBeVisible();
  await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Reset Search chats to default"]));
  expect(screen.queryByText("Keybindings reloaded")).toBeNull();
});

it("restores focus to row actions after capture cancel, capture save, Remove shortcut, Reset to default, and Undo (UX-275)", async () => {
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [
      { key: "mod+b", command: "sidebar.toggle", when: "!terminalFocus", remove: false, custom: false, default_keys: ["mod+b"] },
      { key: "mod+shift+p", command: "commandPalette.toggle", when: "!terminalFocus", remove: false, custom: true, default_keys: ["mod+k"] },
    ],
  });
  render(<><KeybindingsSection /><Toasts /></>);

  // Capture -> Escape returns focus to Change shortcut.
  const editSidebar = await screen.findByRole("button", { name: "Change shortcut for Toggle sidebar" });
  editSidebar.focus();
  fireEvent.click(editSidebar);
  fireEvent.keyDown(screen.getByRole("button", { name: "Press keys…" }), { key: "Escape", code: "Escape" });
  await waitFor(() => expect(screen.getByRole("button", { name: "Change shortcut for Toggle sidebar" })).toHaveFocus());

  // Capture -> save new key (causing row key change) keeps focus on Change shortcut.
  fireEvent.click(screen.getByRole("button", { name: "Change shortcut for Toggle sidebar" }));
  fireEvent.keyDown(screen.getByRole("button", { name: "Press keys…" }), { key: "y", code: "KeyY", ctrlKey: true });
  await waitFor(() => expect(screen.queryByRole("button", { name: "Press keys…" })).toBeNull());
  await waitFor(() => expect(screen.getByRole("button", { name: "Change shortcut for Toggle sidebar" })).toHaveFocus());

  // Menu -> Reset to default (row remounts with default key) keeps focus on More button.
  fireEvent.click(screen.getByRole("button", { name: "More for Search chats" }));
  const resetMenu = await screen.findByRole("menu", { name: "Keybinding actions" });
  fireEvent.click(within(resetMenu).getByRole("menuitem", { name: /Reset to default/ }));
  const undoReset = await screen.findByRole("button", { name: "Undo" });
  await waitFor(() => expect(screen.getByRole("button", { name: "More for Search chats" })).toHaveFocus());

  // Undo on Reset toast restores focus to More button after toast dismisses.
  undoReset.focus();
  fireEvent.click(undoReset);
  await waitFor(() => expect(screen.getByRole("button", { name: "More for Search chats" })).toHaveFocus());

  // Menu -> Remove shortcut keeps focus on More button, and Undo restores it too.
  fireEvent.click(screen.getByRole("button", { name: "More for Toggle sidebar" }));
  const removeMenu = await screen.findByRole("menu", { name: "Keybinding actions" });
  fireEvent.click(within(removeMenu).getByRole("menuitem", { name: "Remove shortcut" }));
  await waitFor(() => expect(screen.getByText("Not set")).toBeVisible());
  await waitFor(() => expect(screen.getByRole("button", { name: "More for Toggle sidebar" })).toHaveFocus());
  const undoRemove = screen.getByRole("button", { name: "Undo" });
  undoRemove.focus();
  fireEvent.click(undoRemove);
  await waitFor(() => expect(screen.queryByText("Not set")).toBeNull());
  await waitFor(() => expect(screen.getByRole("button", { name: "More for Toggle sidebar" })).toHaveFocus());
});

const openRowMenu = async (label: string) => {
  fireEvent.click(await screen.findByRole("button", { name: `More for ${label}` }));
  return screen.findByRole("menu", { name: "Keybinding actions" });
};
const resetRow = async (label: string) => {
  fireEvent.click(within(await openRowMenu(label)).getByRole("menuitem", { name: /Reset to default/ }));
};
const ruleOf = (key: string, command: string, custom = false, default_keys = [key], when: string | null = null) =>
  ({ key, command, when, remove: false, custom, default_keys });

it("scrolls restored focus cleanly into view after shortcut reset (UX-275)", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [ruleOf("mod+b", "sidebar.toggle"), ruleOf("mod+shift+p", "commandPalette.toggle", true, ["mod+k"], "!terminalFocus")],
  });
  const scrollIntoView = vi.fn();
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { configurable: true, writable: true, value: scrollIntoView });

  render(<><KeybindingsSection /><Toasts /></>);
  await resetRow("Search chats");
  const moreBtn = await screen.findByRole("button", { name: "More for Search chats" });
  await waitFor(() => expect(moreBtn).toHaveFocus());
  await waitFor(() => expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" }));
  expect(readFileSync(join(import.meta.dirname, "keybindings.css"), "utf8")).toMatch(/\.kb-table \.set-tr\s*\{[^}]*scroll-margin-block:\s*88px/);
});

it("keeps distinct named Undo notices and persistent row-menu Undo reset across bursts and expired toasts (UX-556 & UX-562)", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [ruleOf("mod+k", "sidebar.toggle", true, ["mod+b"]), ruleOf("mod+shift+p", "commandPalette.toggle", true, ["mod+k"], "!terminalFocus")],
  });
  render(<><KeybindingsSection /><Toasts /></>);

  await resetRow("Search chats");
  expect(await screen.findByText("Reset Search chats to default")).toBeVisible();
  await resetRow("Toggle sidebar");
  expect(await screen.findByText("Reset Toggle sidebar to default")).toBeVisible();
  expect(screen.getByText("Reset Search chats to default")).toBeVisible();

  act(() => { useUi.setState({ toasts: [] }); });
  const sidebarUndo = within(await openRowMenu("Toggle sidebar")).getAllByRole("menuitem")[0]!;
  expect(sidebarUndo).toHaveTextContent(/Undo reset/);
  expect(within(sidebarUndo).getByText("⌘K")).toBeVisible();
  expect(sidebarUndo).toHaveFocus();
  fireEvent.click(sidebarUndo);

  expect(await screen.findByText(/Toggle sidebar and Search chats both use ⌘K/)).toBeVisible();
  const searchUndo = within(await openRowMenu("Search chats")).getAllByRole("menuitem")[0]!;
  expect(searchUndo).toHaveTextContent(/Undo reset/);
  expect(within(searchUndo).getByText("⌘⇧P")).toBeVisible();
  fireEvent.click(searchUndo);

  await waitFor(() => expect(screen.queryByText(/both use/)).toBeNull());
  expect(within(screen.getByText("Search chats").closest('[role="row"]') as HTMLElement).getByLabelText("⌘⇧P")).toBeVisible();
  expect(within(await openRowMenu("Search chats")).queryByRole("menuitem", { name: /Undo reset/ })).toBeNull();
});

it("refreshes open Settings keybindings rows immediately on external reload while preserving key capture (UX-563)", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  const viewWith = (key: string): KeybindingsView => ({
    path: "keys.json", issues: [], conflicts: [],
    rules: [ruleOf("mod+b", "sidebar.toggle"), ruleOf(key, "commandPalette.toggle", true, ["mod+k"], "!terminalFocus")],
  });
  mock.setKeybindings(viewWith("mod+shift+p"));
  render(<><KeybindingsSection /><Toasts /></>);
  expect(within((await screen.findByText("Search chats")).closest('[role="row"]') as HTMLElement).getByLabelText("Ctrl+Shift+P")).toBeVisible();

  await resetRow("Search chats");
  await waitFor(() => expect(within(screen.getByText("Search chats").closest('[role="row"]') as HTMLElement).getByLabelText("Ctrl+K")).toBeVisible());
  fireEvent.click(screen.getByRole("button", { name: "Change shortcut for Toggle sidebar" }));
  const captureBtn = screen.getByRole("button", { name: "Press keys…" });
  expect(captureBtn).toHaveFocus();

  act(() => { window.dispatchEvent(new CustomEvent("orbyn:keymap-reloaded", { detail: viewWith("mod+shift+u") })); });
  await waitFor(() => expect(within(screen.getByText("Search chats").closest('[role="row"]') as HTMLElement).getByLabelText("Ctrl+Shift+U")).toBeVisible());
  expect(screen.getByRole("button", { name: "Press keys…" })).toBe(captureBtn);
  expect(captureBtn).toHaveFocus();

  act(() => { window.dispatchEvent(new CustomEvent("orbyn:keymap-reloaded", { detail: viewWith("mod+shift+v") })); });
  await waitFor(() => expect(within(screen.getByText("Search chats").closest('[role="row"]') as HTMLElement).getByLabelText("Ctrl+Shift+V")).toBeVisible());

  fireEvent.keyDown(captureBtn, { key: "Escape", code: "Escape" });
  expect(within(await openRowMenu("Search chats")).queryByRole("menuitem", { name: /Undo reset/ })).toBeNull();
});
