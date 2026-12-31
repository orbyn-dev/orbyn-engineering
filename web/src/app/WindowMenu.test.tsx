import { history } from "@codemirror/commands";
import { EditorView } from "@codemirror/view";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi, type Mock } from "vitest";
import { useAppMenu, useFocusCapture, useHoldAppMenu } from "../product/shell/appMenu";
import { useUi } from "../product/state/ui";
import { Menu, type MenuItem } from "../ui/Menu";
import { useState } from "react";
import { withTauriBridge, type TauriInvoke } from "../test-support";
import { WindowMenu } from "./WindowMenu";

const escape = (value: string) => value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const named = (label: string) => new RegExp(`^${escape(label)}`);
const exact = (label: string) => new RegExp(`^${escape(label)}$`);

type ExecDocument = Document & { execCommand?: (command: string) => boolean };

let invoke: Mock<TauriInvoke>;
let exec: ReturnType<typeof vi.fn>;
const originalExec = (document as ExecDocument).execCommand;
const originalClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");

beforeEach(() => {
  invoke = vi.fn();
  withTauriBridge(invoke);
  exec = vi.fn();
  Object.defineProperty(document, "execCommand", { configurable: true, writable: true, value: exec });
});

afterEach(() => {
  withTauriBridge();
  Object.defineProperty(document, "execCommand", { configurable: true, writable: true, value: originalExec });
  if (originalClipboard) Object.defineProperty(navigator, "clipboard", originalClipboard);
  else delete (navigator as { clipboard?: Clipboard }).clipboard;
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

const selectRange = (node: Node, start: number, end: number) => {
  const range = document.createRange();
  range.setStart(node, start);
  range.setEnd(node, end);
  const selection = window.getSelection()!;
  selection.removeAllRanges();
  selection.addRange(range);
};

const renderCodeEditor = (text = "hello world", onInput?: () => void) =>
  render(
    <>
      <div className="cm-content" role="textbox" aria-label="Code editor" contentEditable suppressContentEditableWarning tabIndex={0} onInput={onInput}>
        {text}
      </div>
      <WindowMenu code />
    </>,
  );

it.each(["input", "textarea", "contenteditable"] as const)(
  "restores focus to the prior %s before running Undo, Redo, Cut, Copy, and Select All",
  async (kind) => {
    const items = [["Undo", "undo"], ["Redo", "redo"], ["Cut", "cut"], ["Copy", "copy"], ["Select All", "selectAll"]] as const;
    if (kind === "contenteditable") renderCodeEditor("hello world");
    else render(<>{kind === "input" ? <input aria-label="Code editor" defaultValue="hello world" /> : <textarea aria-label="Code editor" defaultValue="hello world" />}<WindowMenu /></>);

    const editor = screen.getByRole("textbox", { name: "Code editor" });
    const trigger = screen.getByRole("button", { name: "Menu" });

    for (const [label, command] of items) {
      editor.focus();
      if (editor instanceof HTMLInputElement || editor instanceof HTMLTextAreaElement) editor.setSelectionRange(6, 11);
      else selectRange(editor.firstChild!, 6, 11);

      let activeDuringExec: Element | null = null;
      let selectedTextDuringExec = "";
      exec.mockImplementationOnce(() => {
        activeDuringExec = document.activeElement;
        selectedTextDuringExec = editor instanceof HTMLInputElement || editor instanceof HTMLTextAreaElement
          ? editor.value.slice(editor.selectionStart ?? 0, editor.selectionEnd ?? 0)
          : (window.getSelection()?.toString() ?? "");
        return true;
      });

      const { user, menu } = await openMenu();
      await user.click(within(menu).getByRole("menuitem", { name: exact(label) }));
      expect(exec).toHaveBeenLastCalledWith(command);
      expect(activeDuringExec).toBe(editor);
      expect(activeDuringExec).not.toBe(trigger);
      expect(selectedTextDuringExec).toBe("world");
      await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    }
  },
);

it("pastes into a CodeMirror-style contenteditable editor via insertText when clipboard text is available", async () => {
  const user = userEvent.setup();
  const readText = vi.fn().mockResolvedValue("Orbyn");
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText } });
  const toast = vi.spyOn(useUi.getState(), "pushToast");

  renderCodeEditor();
  const editor = screen.getByRole("textbox", { name: "Code editor" });
  editor.focus();
  selectRange(editor.firstChild!, 6, 11);

  let activeDuringInsert: Element | null = null;
  let selectedTextDuringInsert = "";
  exec.mockImplementation((command: string) => {
    if (command !== "insertText") return false;
    activeDuringInsert = document.activeElement;
    selectedTextDuringInsert = window.getSelection()?.toString() ?? "";
    return true;
  });

  await user.click(screen.getByRole("button", { name: "Menu" }));
  await user.click(within(await screen.findByRole("menu", { name: "Menu" })).getByRole("menuitem", { name: exact("Paste") }));

  await waitFor(() => expect(exec).toHaveBeenCalledWith("insertText", false, "Orbyn"));
  expect(activeDuringInsert).toBe(editor);
  expect(selectedTextDuringInsert).toBe("world");
  expect(readText).toHaveBeenCalledTimes(1);
  expect(toast).not.toHaveBeenCalled();
});

it("falls back to direct selection insertion for contenteditable paste when execCommand returns false", async () => {
  const user = userEvent.setup();
  const readText = vi.fn().mockResolvedValue("Orbyn");
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText } });
  const toast = vi.spyOn(useUi.getState(), "pushToast");
  const onInput = vi.fn();

  renderCodeEditor("hello world", onInput);
  const editor = screen.getByRole("textbox", { name: "Code editor" });
  editor.focus();
  selectRange(editor.firstChild!, 6, 11);
  exec.mockReturnValue(false);

  await user.click(screen.getByRole("button", { name: "Menu" }));
  await user.click(within(await screen.findByRole("menu", { name: "Menu" })).getByRole("menuitem", { name: exact("Paste") }));

  await waitFor(() => expect(editor.textContent).toBe("hello Orbyn"));
  expect(editor).toHaveFocus();
  expect(onInput).toHaveBeenCalledTimes(1);
  expect(toast).not.toHaveBeenCalled();
});

it("does not redirect a contenteditable paste after the editor unmounts", async () => {
  const toast = vi.spyOn(useUi.getState(), "pushToast").mockReturnValue(1);
  const { rerender } = renderCodeEditor("hello");
  screen.getByRole("textbox", { name: "Code editor" }).focus();
  const { user, menu } = await openMenu();
  rerender(<><input /><WindowMenu code /></>);
  await user.click(within(menu).getByRole("menuitem", { name: exact("Paste") }));
  expect(exec).not.toHaveBeenCalled();
  expect(toast).toHaveBeenCalledWith(expect.stringContaining("Ctrl+V"));
});

it("does not run Select All when the captured editor unmounts before activation", async () => {
  const { rerender } = render(<><textarea defaultValue="draft" /><WindowMenu /></>);
  screen.getByRole("textbox").focus();
  const { user, menu } = await openMenu();
  rerender(<><WindowMenu /></>);
  await user.click(within(menu).getByRole("menuitem", { name: exact("Select All") }));
  expect(exec).not.toHaveBeenCalled();
});

it("captures fresh editor focus via Tab and Enter after a right-click or cancelled pointer press on Menu", async () => {
  const user = userEvent.setup();
  render(<><input aria-label="Editor" defaultValue="hello world" /><WindowMenu /></>);
  const editor = screen.getByRole<HTMLInputElement>("textbox", { name: "Editor" });
  const trigger = screen.getByRole("button", { name: "Menu" });

  editor.focus();
  editor.setSelectionRange(0, 5);
  fireEvent.pointerDown(trigger, { button: 2, isPrimary: true });
  fireEvent.pointerDown(trigger, { button: 0, isPrimary: true });
  fireEvent.pointerCancel(trigger);

  editor.focus();
  editor.setSelectionRange(6, 11);
  await user.tab();
  expect(trigger).toHaveFocus();
  await user.keyboard("{Enter}");

  const copy = await screen.findByRole("menuitem", { name: exact("Copy") });
  let activeDuringCopy: Element | null = null;
  let selectedTextDuringCopy = "";
  exec.mockImplementationOnce(() => {
    activeDuringCopy = document.activeElement;
    selectedTextDuringCopy = editor.value.slice(editor.selectionStart ?? 0, editor.selectionEnd ?? 0);
    return true;
  });

  copy.focus();
  await user.keyboard("{Enter}");
  expect(exec).toHaveBeenLastCalledWith("copy");
  expect(activeDuringCopy).toBe(editor);
  expect(selectedTextDuringCopy).toBe("world");
});

it("keeps selected text intact when contenteditable paste reads an empty clipboard", async () => {
  const user = userEvent.setup();
  const readText = vi.fn().mockResolvedValue("");
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText } });
  const toast = vi.spyOn(useUi.getState(), "pushToast");

  renderCodeEditor();
  const editor = screen.getByRole("textbox", { name: "Code editor" });
  editor.focus();
  selectRange(editor.firstChild!, 6, 11);
  exec.mockReturnValue(false);

  await user.click(screen.getByRole("button", { name: "Menu" }));
  await user.click(within(await screen.findByRole("menu", { name: "Menu" })).getByRole("menuitem", { name: exact("Paste") }));

  await waitFor(() => expect(readText).toHaveBeenCalledTimes(1));
  expect(editor.textContent).toBe("hello world");
  expect(exec).not.toHaveBeenCalledWith("insertText", expect.anything(), expect.anything());
  expect(toast).not.toHaveBeenCalled();
});

/** A page menu that holds the app menu, as a chat's own menu does. */
function PageMenu() {
  const host = useAppMenu((state) => state.host);
  const capture = useFocusCapture((from) => host?.capture(from) ?? null);
  const [items, setItems] = useState<MenuItem[] | null>(null);
  useHoldAppMenu();
  return <>
    <button type="button" {...capture.handlers(items !== null)}
      onClick={(event) => setItems(capture.take(event.currentTarget)?.() ?? null)}>More</button>
    {items ? <Menu x={0} y={0} label="More" items={items} onClose={() => setItems(null)} /> : null}
  </>;
}

it("steps aside while a page's own menu holds the items, and comes back when that page leaves", () => {
  const view = render(<><WindowMenu /><PageMenu /></>);
  expect(screen.getByRole("button", { name: "Menu" })).toHaveAttribute("data-hosted");
  view.rerender(<><WindowMenu code /><PageMenu /></>);
  expect(screen.getByRole("button", { name: "Menu" })).not.toHaveAttribute("data-hosted");
  view.rerender(<WindowMenu />);
  expect(screen.getByRole("button", { name: "Menu" })).not.toHaveAttribute("data-hosted");
  view.unmount();
  expect(useAppMenu.getState()).toEqual({ host: null, holders: 0 });
});

it("stays un-hosted and visible while Settings is open over a mounted page holding the app menu", () => {
  const view = render(<><WindowMenu /><PageMenu /></>);
  expect(screen.getByRole("button", { name: "Menu" })).toHaveAttribute("data-hosted");
  view.rerender(<><WindowMenu settings /><PageMenu /></>);
  const trigger = screen.getByRole("button", { name: "Menu" });
  expect(trigger).not.toHaveAttribute("data-hosted");
  expect(trigger).toBeVisible();
  view.rerender(<><WindowMenu /><PageMenu /></>);
  expect(screen.getByRole("button", { name: "Menu" })).toHaveAttribute("data-hosted");
  view.unmount();
  expect(useAppMenu.getState()).toEqual({ host: null, holders: 0 });
});

it("runs Edit items from a page's menu on the field and selection that had focus", async () => {
  const user = userEvent.setup();
  render(<><textarea defaultValue="a draft" /><WindowMenu /><PageMenu /></>);
  const field = screen.getByRole<HTMLTextAreaElement>("textbox");
  field.focus();
  field.setSelectionRange(2, 5);
  await user.click(screen.getByRole("button", { name: "More" }));
  field.setSelectionRange(0, 0);
  exec.mockImplementation(() => {
    expect(field).toHaveFocus();
    expect([field.selectionStart, field.selectionEnd]).toEqual([2, 5]);
    return true;
  });
  await user.click(await screen.findByRole("menuitem", { name: exact("Copy") }));
  expect(exec).toHaveBeenCalledWith("copy");
});

it("restores the CodeMirror selection for native Paste and uses its undo and redo history", async () => {
  const { container } = render(<WindowMenu code />);
  const rects = Object.getOwnPropertyDescriptor(Range.prototype, "getClientRects");
  if (!rects) Object.defineProperty(Range.prototype, "getClientRects", { configurable: true, value: () => [] });
  const view = new EditorView({ parent: container, doc: "draft", extensions: [history()] });
  try {
    view.focus();
    view.dispatch({ selection: { anchor: 4, head: 1 } });
    const observed = vi.fn();
    exec.mockImplementation((command: string) => {
      if (command !== "paste") return false;
      const selection = document.getSelection();
      observed(document.activeElement, selection?.toString());
      view.dispatch(view.state.replaceSelection("x"));
      return true;
    });
    for (const [label, expected] of [["Paste", "dxt"], ["Undo", "draft"], ["Redo", "dxt"]] as const) {
      expect(view.contentDOM, label).toHaveFocus();
      expect(view.contentDOM.contains(document.getSelection()?.anchorNode ?? null), label).toBe(true);
      const { user, menu } = await openMenu();
      document.getSelection()?.removeAllRanges();
      await user.click(within(menu).getByRole("menuitem", { name: label }));
      expect(view.contentDOM, label).toHaveFocus();
      expect(view.state.doc.toString()).toBe(expected);
      expect(observed).toHaveBeenCalledExactlyOnceWith(view.contentDOM, "raf");
    }
  } finally {
    view.destroy();
    if (!rects) Reflect.deleteProperty(Range.prototype, "getClientRects");
  }
});

it.each(["readonly", "changed", "redirected"])("rejects a %s field before a clipboard command", async (mode) => {
  render(<><textarea aria-label="Draft" defaultValue="draft" /><input aria-label="Other" /><WindowMenu /></>);
  const field = screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Draft" });
  const other = screen.getByRole("textbox", { name: "Other" });
  field.focus();
  const { user, menu } = await openMenu();
  if (mode === "readonly") field.readOnly = true;
  if (mode === "changed") field.value = "another document";
  if (mode === "redirected") field.onfocus = () => other.focus();
  await user.click(within(menu).getByRole("menuitem", { name: "Cut" }));
  expect(exec).not.toHaveBeenCalled();
});

it.each(["keyboard", "readonly", "replaced"])("keeps contenteditable paste bound to the original selection via %s", async (mode) => {
  const user = userEvent.setup();
  render(<><div contentEditable role="textbox" suppressContentEditableWarning>draft</div><WindowMenu /></>);
  const field = screen.getByRole("textbox");
  field.focus();
  const selection = document.getSelection()!;
  selection.setBaseAndExtent(field.firstChild!, 4, field.firstChild!, 1);
  await user.tab();
  await user.keyboard("{Enter}");
  if (mode === "readonly") field.setAttribute("contenteditable", "false");
  if (mode === "replaced") field.textContent = "new document";
  selection.removeAllRanges();
  exec.mockReturnValue(true);
  await user.click(await screen.findByRole("menuitem", { name: "Paste" }));
  if (mode === "keyboard") {
    expect(exec).toHaveBeenCalledExactlyOnceWith("paste");
    expect(field).toHaveFocus();
    expect([selection.anchorOffset, selection.focusOffset]).toEqual([4, 1]);
  } else {
    expect(exec).not.toHaveBeenCalled();
  }
});

it.each(["focus moved", "selection moved", "document replaced", "read-only"])(
  "drops a pending clipboard read after %s",
  async (mode) => {
    const user = userEvent.setup();
    const toast = vi.spyOn(useUi.getState(), "pushToast").mockReturnValue(1);
    let finish!: (text: string) => void;
    const readText = vi.fn(() => new Promise<string>(resolve => { finish = resolve; }));
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { readText } });
    renderCodeEditor();
    const editor = screen.getByRole("textbox");
    editor.focus();
    selectRange(editor.firstChild!, 6, 11);
    await user.click(screen.getByRole("button", { name: "Menu" }));
    await user.click(await screen.findByRole("menuitem", { name: "Paste" }));
    expect(readText).toHaveBeenCalledOnce();
    if (mode === "focus moved") screen.getByRole("button", { name: "Menu" }).focus();
    if (mode === "selection moved") selectRange(editor.firstChild!, 1, 1);
    if (mode === "document replaced") editor.textContent = "other";
    if (mode === "read-only") editor.setAttribute("aria-readonly", "true");
    const active = document.activeElement;
    finish("synthetic");
    await readText.mock.results[0]!.value;
    expect(document.activeElement).toBe(active);
    expect(exec).toHaveBeenCalledExactlyOnceWith("paste");
    expect(editor).not.toHaveTextContent("synthetic");
    await waitFor(() => expect(toast).toHaveBeenCalledOnce());
  },
);
