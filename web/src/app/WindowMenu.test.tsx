import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi, type Mock } from "vitest";
import { useUi } from "../product/state/ui";
import { WindowMenu } from "./WindowMenu";

type Invoke = (command: string, args?: Record<string, unknown>) => unknown;

const withBridge = (invoke?: Invoke) => {
  (window as unknown as { __TAURI_INTERNALS__?: { invoke: Invoke } }).__TAURI_INTERNALS__ = invoke
    ? { invoke }
    : undefined;
};

const escape = (value: string) => value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const named = (label: string) => new RegExp(`^${escape(label)}`);
const exact = (label: string) => new RegExp(`^${escape(label)}$`);

type ExecDocument = Document & { execCommand?: (command: string) => boolean };

let invoke: Mock<Invoke>;
let exec: ReturnType<typeof vi.fn>;
const originalExec = (document as ExecDocument).execCommand;

beforeEach(() => {
  invoke = vi.fn();
  withBridge(invoke);
  exec = vi.fn();
  Object.defineProperty(document, "execCommand", { configurable: true, writable: true, value: exec });
});

afterEach(() => {
  withBridge();
  Object.defineProperty(document, "execCommand", { configurable: true, writable: true, value: originalExec });
  vi.restoreAllMocks();
});

const openMenu = async () => {
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Menu" }));
  return { user, menu: await screen.findByRole("menu", { name: "Menu" }) };
};

it("opens the Menu popup with the four groups, closes with Escape and returns focus", async () => {
  render(<WindowMenu />);
  const trigger = screen.getByRole("button", { name: "Menu" });
  expect(trigger).toHaveAttribute("aria-haspopup", "menu");
  expect(trigger).toHaveAttribute("aria-expanded", "false");

  const { user, menu } = await openMenu();
  expect(trigger).toHaveAttribute("aria-expanded", "true");
  expect(within(menu).getByText("File")).toBeInTheDocument();
  expect(within(menu).getByText("Edit")).toBeInTheDocument();
  expect(within(menu).getByText("View")).toBeInTheDocument();
  expect(within(menu).getByText("Window")).toBeInTheDocument();
  expect(within(menu).getByRole("menuitem", { name: /^New chat$/ })).toHaveFocus();

  await user.keyboard("{ArrowDown}");
  expect(within(menu).getByRole("menuitem", { name: named("Settings...") })).toHaveFocus();

  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  expect(trigger).toHaveFocus();
});

it("closes when the person presses outside it", async () => {
  render(<WindowMenu />);
  await openMenu();
  fireEvent.pointerDown(document.body);
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
});

it("sends every shell item's id", async () => {
  const items = [
    ["New chat", "new-thread"],
    ["Settings...", "settings"],
    ["Check for Updates...", "check-updates"],
    ["Close Window", "close-window"],
    ["Paste as Text", "paste-text"],
    ["Toggle Sidebar", "toggle-sidebar"],
    ["Toggle Focus View", "toggle-focus"],
    ["Command Palette", "palette"],
    ["Reload", "reload"],
    ["Force Reload", "force-reload"],
    ["Actual Size", "zoom-reset"],
    ["Zoom In", "zoom-in"],
    ["Zoom Out", "zoom-out"],
    ["Full Screen", "fullscreen"],
    ["Minimize", "minimize"],
    ["Maximize", "maximize"],
  ] as const;
  render(<WindowMenu />);

  for (const [label, id] of items) {
    const { user, menu } = await openMenu();
    await user.click(within(menu).getByRole("menuitem", { name: named(label) }));
    expect(invoke).toHaveBeenLastCalledWith("window_menu_run", { id });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  }
});

it("runs the Edit items in the page and keeps their shortcuts", async () => {
  const items = [
    ["Undo", "undo"],
    ["Redo", "redo"],
    ["Cut", "cut"],
    ["Copy", "copy"],
    ["Select All", "selectAll"],
  ] as const;
  render(<WindowMenu />);

  for (const [label, command] of items) {
    const { user, menu } = await openMenu();
    await user.click(within(menu).getByRole("menuitem", { name: exact(label) }));
    expect(exec).toHaveBeenLastCalledWith(command);
    expect(invoke).not.toHaveBeenCalledWith("window_menu_run", expect.anything());
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  }

  const { menu } = await openMenu();
  expect(within(menu).getByText("Ctrl+,")).toBeInTheDocument();
  expect(within(menu).getByText("Ctrl+Shift+V")).toBeInTheDocument();
  expect(within(menu).getByText("Ctrl+R")).toBeInTheDocument();
  expect(within(menu).getByText("Ctrl+Shift+R")).toBeInTheDocument();
  expect(within(menu).getByText("Ctrl+0")).toBeInTheDocument();
  expect(within(menu).getByText("Ctrl+=")).toBeInTheDocument();
  expect(within(menu).getByText("Ctrl+-")).toBeInTheDocument();
  expect(within(menu).getByText("Ctrl+M")).toBeInTheDocument();
});

it.each(["pointer", "keyboard"])("pastes once into the original field and selection via %s", async (method) => {
  const user = userEvent.setup();
  const toast = vi.spyOn(useUi.getState(), "pushToast");
  render(<><textarea defaultValue="a draft" /><WindowMenu /></>);
  const field = screen.getByRole<HTMLTextAreaElement>("textbox");
  field.focus();
  field.setSelectionRange(2, 5, "backward");
  if (method === "keyboard") {
    await user.tab();
    await user.keyboard("{Enter}");
  } else {
    await user.click(screen.getByRole("button", { name: "Menu" }));
  }
  const paste = await screen.findByRole("menuitem", { name: "Paste" });
  field.setSelectionRange(0, 0);
  exec.mockImplementation(() => {
    expect(field).toHaveFocus();
    expect([field.selectionStart, field.selectionEnd, field.selectionDirection]).toEqual([2, 5, "backward"]);
    return true;
  });
  if (method === "keyboard") {
    paste.focus();
    await user.keyboard("{Enter}");
  } else await user.click(paste);
  expect(exec).toHaveBeenCalledExactlyOnceWith("paste");
  expect(toast).not.toHaveBeenCalled();
});

it.each(["missing", "refused", "throws"])("explains the Ctrl+V fallback when menu paste is %s", async (mode) => {
  const toast = vi.spyOn(useUi.getState(), "pushToast").mockReturnValue(1);
  render(<><input /><WindowMenu /></>);
  const field = screen.getByRole("textbox");
  field.focus();
  if (mode === "missing") Object.defineProperty(document, "execCommand", { configurable: true, value: undefined });
  else if (mode === "throws") exec.mockImplementation(() => { throw new DOMException("denied"); });
  else exec.mockReturnValue(false);
  const { user, menu } = await openMenu();
  await user.click(within(menu).getByRole("menuitem", { name: "Paste" }));
  expect(field).toHaveFocus();
  expect(toast).toHaveBeenCalledExactlyOnceWith(expect.stringContaining("Ctrl+V"));
  expect(exec).toHaveBeenCalledTimes(mode === "missing" ? 0 : 1);
});

it("does not redirect a paste after the original editor disappears", async () => {
  const toast = vi.spyOn(useUi.getState(), "pushToast").mockReturnValue(1);
  const { rerender } = render(<><textarea /><WindowMenu /></>);
  screen.getByRole("textbox").focus();
  const { user, menu } = await openMenu();
  rerender(<><input /><WindowMenu /></>);
  await user.click(within(menu).getByRole("menuitem", { name: "Paste" }));
  expect(exec).not.toHaveBeenCalled();
  expect(toast).toHaveBeenCalledWith(expect.stringContaining("Ctrl+V"));
});

it("hides Code actions and Go group in Chat mode", async () => {
  render(<WindowMenu />);
  const { menu } = await openMenu();
  expect(within(menu).queryByText("Go")).toBeNull();
  for (const label of [
    "Open Folder...",
    "Save",
    "Save All",
    "Close Tab",
    "Reveal in File Explorer",
    "Find",
    "Replace",
    "Toggle Explorer",
    "Toggle Terminal",
    "Toggle Chat",
    "Split Editor",
    "Go to File...",
    "Go to Line...",
  ]) {
    expect(within(menu).queryByRole("menuitem", { name: named(label) })).toBeNull();
  }
});

it("does not show Chat actions over the Code workspace and sends every Code menu item's id", async () => {
  render(<WindowMenu code />);
  const { menu } = await openMenu();
  for (const label of ["New chat", "Toggle Sidebar", "Toggle Focus View", "Command Palette"]) {
    expect(within(menu).queryByRole("menuitem", { name: named(label) })).toBeNull();
  }
  expect(within(menu).getByText("Go")).toBeInTheDocument();
  expect(within(menu).getByRole("menuitem", { name: named("Settings...") })).toBeVisible();
  fireEvent.pointerDown(document.body);
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());

  const codeItems: ReadonlyArray<readonly [RegExp, string]> = [
    [/^Open Folder\.\.\./, "ide-open-folder"],
    [/^Save\s*Ctrl\+S$/, "ide-save"],
    [/^Save All/, "ide-save-all"],
    [/^Close Tab/, "ide-close-tab"],
    [/^Reveal in File Explorer$/, "ide-reveal"],
    [/^Find/, "ide-find"],
    [/^Replace$/, "ide-replace"],
    [/^Toggle Explorer/, "ide-toggle-explorer"],
    [/^Toggle Terminal/, "ide-toggle-terminal"],
    [/^Toggle Chat/, "ide-toggle-chat"],
    [/^Split Editor/, "ide-split-editor"],
    [/^Go to File\.\.\./, "ide-go-to-file"],
    [/^Go to Line\.\.\./, "ide-go-to-line"],
  ];

  for (const [pattern, id] of codeItems) {
    const opened = await openMenu();
    await opened.user.click(within(opened.menu).getByRole("menuitem", { name: pattern }));
    expect(invoke).toHaveBeenLastCalledWith("window_menu_run", { id });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  }
});
