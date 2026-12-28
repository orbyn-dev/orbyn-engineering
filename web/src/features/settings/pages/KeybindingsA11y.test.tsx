import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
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
  expect(await screen.findByText("Reset to default")).toBeVisible();
  expect(screen.getByRole("button", { name: "Undo" })).toBeVisible();
  await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Reset to default"]));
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
