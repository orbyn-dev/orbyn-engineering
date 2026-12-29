import { ChevronDown } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useUi } from "../product/state/ui";
import { Menu, type MenuItem } from "../ui/Menu";
import { runWindowMenuItem } from "./windowControlsApi";

/** An item the shell runs: the integrated toolbar replaces the native menu bar's File, Edit, View and Window. */
const shellItem = (label: string, id: string, shortcut?: string): MenuItem => ({
  label,
  shortcut,
  onSelect: () => runWindowMenuItem(id),
});

type ExecCommandFn = (command: string, showUI?: boolean, value?: string) => boolean;

function execDocumentCommand(command: string, value?: string): boolean {
  const exec = (document as Document & { execCommand?: ExecCommandFn }).execCommand;
  if (typeof exec !== "function") return false;
  return value === undefined
    ? exec.call(document, command) === true
    : exec.call(document, command, false, value) === true;
}

function isContentEditableElement(element: HTMLElement): boolean {
  if (element.isContentEditable === true) return true;
  if (element.isContentEditable === false) return false;
  // jsdom leaves isContentEditable undefined; resolve contenteditable attribute inheritance.
  let node: HTMLElement | null = element;
  while (node) {
    const attr = node.getAttribute("contenteditable");
    if (attr !== null) {
      const normalized = attr.toLowerCase();
      if (normalized === "" || normalized === "true" || normalized === "plaintext-only") return true;
      if (normalized === "false") return false;
    }
    node = node.parentElement;
  }
  return false;
}

// A cloned DOM Range is live: replacing the document can silently move it
// onto unrelated text. Keep the original nodes and selection direction instead.
function captureRangeIn(element: HTMLElement) {
  const selection = window.getSelection();
  if (!selection?.anchorNode || !selection.focusNode) return null;
  const { anchorNode, anchorOffset, focusNode, focusOffset } = selection;
  const text = element.textContent;
  const valid = () => element.contains(anchorNode) && element.contains(focusNode) && element.textContent === text;
  if (!valid()) return null;
  return {
    valid,
    restore: () => selection.setBaseAndExtent(anchorNode, anchorOffset, focusNode, focusOffset),
    matches: () => selection.anchorNode === anchorNode && selection.anchorOffset === anchorOffset &&
      selection.focusNode === focusNode && selection.focusOffset === focusOffset,
  };
}

function insertTextAtSelection(element: HTMLElement, text: string): boolean {
  const selection = window.getSelection();
  if (!selection) return false;
  let range: Range;
  if (selection.rangeCount > 0 && element.contains(selection.getRangeAt(0).commonAncestorContainer)) {
    range = selection.getRangeAt(0);
  } else {
    range = document.createRange();
    range.selectNodeContents(element);
    range.collapse(false);
  }
  range.deleteContents();
  const node = document.createTextNode(text);
  range.insertNode(node);
  range.setStartAfter(node);
  range.collapse(true);
  selection.removeAllRanges();
  selection.addRange(range);
  const inputEvent =
    typeof InputEvent === "function"
      ? new InputEvent("input", { bubbles: true, inputType: "insertFromPaste", data: text })
      : new Event("input", { bubbles: true });
  element.dispatchEvent(inputEvent);
  return true;
}

type PasteTarget = (() => boolean | Promise<boolean>) | null;

interface EditTarget {
  restore(changesText: boolean): boolean;
  paste: PasteTarget;
}

/** An Edit item the page runs itself after restoring focus to the prior target. */
const pageItem = (label: string, command: string, target: EditTarget | null): MenuItem => ({
  label,
  onSelect: () => {
    const changesText = command !== "copy" && command !== "selectAll";
    if (target && !target.restore(changesText)) return;
    // CodeMirror handles history in beforeinput, outside the browser undo stack.
    const editor = document.activeElement;
    if (editor?.matches(".cm-content") && (command === "undo" || command === "redo")) {
      const event = new InputEvent("beforeinput", {
        bubbles: true, cancelable: true, inputType: command === "undo" ? "historyUndo" : "historyRedo",
      });
      if (!editor.dispatchEvent(event)) return;
    }
    execDocumentCommand(command);
  },
});

function editTarget(from: EventTarget | null): EditTarget | null {
  if (
    !(from instanceof HTMLElement) ||
    from === document.body ||
    from === document.documentElement ||
    from.closest("[data-menu-root]")
  ) {
    return null;
  }
  const route = window.location.href;
  if (from instanceof HTMLTextAreaElement || from instanceof HTMLInputElement) {
    const { selectionStart, selectionEnd, selectionDirection, type, value } = from;
    const valid = (changesText: boolean) => from.isConnected && window.location.href === route &&
      from.type === type && from.value === value && !from.matches(":disabled") && (!changesText || !from.readOnly);
    const restore = (changesText: boolean) => {
      if (!valid(changesText)) return false;
      from.focus({ preventScroll: true });
      if (document.activeElement !== from || !valid(changesText)) return false;
      if (selectionStart !== null && selectionEnd !== null) {
        try {
          from.setSelectionRange(selectionStart, selectionEnd, selectionDirection ?? "none");
        } catch {
          // Non-text input types (e.g. checkbox, button) do not support setSelectionRange.
        }
      }
      return true;
    };
    return {
      restore,
      paste: () => {
        if (!restore(true)) return false;
        return execDocumentCommand("paste");
      },
    };
  }
  if (isContentEditableElement(from)) {
    const savedRange = captureRangeIn(from);
    const valid = (changesText: boolean) => from.isConnected && window.location.href === route &&
      isContentEditableElement(from) && savedRange?.valid() &&
      !from.closest('[inert], [hidden], [aria-disabled="true"]') &&
      (!changesText || !from.closest('[aria-readonly="true"]'));
    const ownsSelection = () => document.activeElement === from && valid(true) && savedRange?.matches();
    const restore = (changesText: boolean) => {
      if (!savedRange || !valid(changesText)) return false;
      from.focus({ preventScroll: true });
      if (document.activeElement !== from || !valid(changesText)) return false;
      savedRange.restore();
      return document.activeElement === from && savedRange.matches();
    };
    return {
      restore,
      paste: () => {
        if (!restore(true)) return false;
        try {
          if (execDocumentCommand("paste")) return true;
        } catch {
          // Fall through to async clipboard read when scripted paste is rejected.
        }
        const readText = navigator.clipboard?.readText;
        if (typeof readText !== "function" || !ownsSelection()) return false;
        return readText.call(navigator.clipboard).then(
          (text) => {
            // A late clipboard response must never reclaim focus or overwrite a later edit.
            if (!ownsSelection()) return false;
            if (!text) return true;
            try {
              if (execDocumentCommand("insertText", text)) return true;
            } catch {
              // Fall through to direct selection insertion when insertText is unavailable.
            }
            return !!ownsSelection() && insertTextAtSelection(from, text);
          },
          () => false,
        );
      },
    };
  }
  return {
    restore: () => {
      if (!from.isConnected || window.location.href !== route) return false;
      from.focus({ preventScroll: true });
      return document.activeElement === from;
    },
    paste: null,
  };
}

function pushPasteToast() {
  useUi.getState().pushToast("Couldn’t paste from the menu. Focus the field and press Ctrl+V.");
}

function pasteInto(target: PasteTarget) {
  try {
    const result = target?.();
    if (result === true) return;
    if (result && typeof result === "object" && "then" in result) {
      void result.then((ok) => {
        if (!ok) pushPasteToast();
      }, pushPasteToast);
      return;
    }
  } catch {
    // WebView2 can reject scripted paste by throwing or returning false.
  }
  pushPasteToast();
}

const groups = (code: boolean, target: EditTarget | null): { heading: string; items: MenuItem[] }[] => [
  {
    heading: "File",
    items: [
      shellItem("New chat", "new-thread"),
      ...(code ? [
        shellItem("Open Folder...", "ide-open-folder", "Ctrl+O"),
        shellItem("Save", "ide-save", "Ctrl+S"),
        shellItem("Save All", "ide-save-all", "Ctrl+Alt+S"),
        shellItem("Close Tab", "ide-close-tab", "Ctrl+W"),
        shellItem("Reveal in File Explorer", "ide-reveal"),
      ] : []),
      shellItem("Settings...", "settings", "Ctrl+,"),
      shellItem("Check for Updates...", "check-updates"),
      shellItem("Close Window", "close-window"),
    ],
  },
  {
    heading: "Edit",
    items: [
      pageItem("Undo", "undo", target),
      pageItem("Redo", "redo", target),
      pageItem("Cut", "cut", target),
      pageItem("Copy", "copy", target),
      { label: "Paste", onSelect: () => pasteInto(target?.paste ?? null) },
      shellItem("Paste as Text", "paste-text", "Ctrl+Shift+V"),
      pageItem("Select All", "selectAll", target),
      ...(code ? [
        shellItem("Find", "ide-find", "Ctrl+F"),
        shellItem("Replace", "ide-replace"),
      ] : []),
    ],
  },
  {
    heading: "View",
    items: [
      shellItem("Toggle Sidebar", "toggle-sidebar"),
      shellItem("Toggle Focus View", "toggle-focus"),
      shellItem("Command Palette", "palette"),
      ...(code ? [
        shellItem("Toggle Explorer", "ide-toggle-explorer", "Ctrl+B"),
        shellItem("Toggle Terminal", "ide-toggle-terminal", "Ctrl+J"),
        shellItem("Toggle Chat", "ide-toggle-chat", "Ctrl+Alt+B"),
        shellItem("Split Editor", "ide-split-editor", "Ctrl+\\"),
      ] : []),
      shellItem("Reload", "reload", "Ctrl+R"),
      shellItem("Force Reload", "force-reload", "Ctrl+Shift+R"),
      shellItem("Actual Size", "zoom-reset", "Ctrl+0"),
      shellItem("Zoom In", "zoom-in", "Ctrl+="),
      shellItem("Zoom Out", "zoom-out", "Ctrl+-"),
      shellItem("Full Screen", "fullscreen"),
    ],
  },
  ...(code ? [{
    heading: "Go",
    items: [
      shellItem("Go to File...", "ide-go-to-file", "Ctrl+P"),
      shellItem("Go to Line...", "ide-go-to-line", "Ctrl+G"),
    ],
  }] : []),
  {
    heading: "Window",
    items: [
      shellItem("Minimize", "minimize", "Ctrl+M"),
      shellItem("Maximize", "maximize"),
    ],
  },
];

const codeOmissions = new Set(["New chat", "Toggle Sidebar", "Toggle Focus View", "Command Palette"]);
const menuItems = (code: boolean, target: EditTarget | null): MenuItem[] => groups(code, target).flatMap(({ heading, items }, group) =>
  items.filter(item => !code || !codeOmissions.has(item.label)).map((item, index) => ({
    ...item,
    heading: index === 0 ? heading : undefined,
    separatorBefore: index === 0 && group > 0,
  })),
);

/**
 * The Windows integrated toolbar's Menu button. It opens one popup with the File, Edit, View and
 * Window groups; the page runs Undo through Select All, and every other item goes to the shell.
 * A paste can still be refused by the web view, which has no document-level paste permission.
 */
export function WindowMenu({ code = false }: { code?: boolean }) {
  const trigger = useRef<HTMLButtonElement>(null);
  const previous = useRef<EditTarget | null>(null);
  const targetCaptured = useRef(false);
  const [at, setAt] = useState<{ x: number; y: number; target: EditTarget | null } | null>(null);

  const captureFrom = (candidate: EventTarget | null) => {
    if (candidate === trigger.current) return;
    previous.current = editTarget(candidate);
  };

  // Keyboard focus also clears contenteditable selections before onFocus.
  useEffect(() => {
    const capture = (event: FocusEvent) => {
      if (event.relatedTarget !== trigger.current || targetCaptured.current) return;
      previous.current = editTarget(event.target);
      targetCaptured.current = true;
    };
    document.addEventListener("blur", capture, true);
    return () => document.removeEventListener("blur", capture, true);
  }, []);

  const toggle = () => {
    targetCaptured.current = false;
    if (at) {
      trigger.current?.focus();
      setAt(null);
      return;
    }
    const captured =
      previous.current ??
      (document.activeElement !== trigger.current ? editTarget(document.activeElement) : null);
    const box = trigger.current?.getBoundingClientRect();
    // Taken before the Menu mounts, so Escape and choosing an item return here even when the
    // opener was not focused by a synthetic click.
    trigger.current?.focus();
    setAt({ x: box?.left ?? 8, y: box ? box.bottom + 4 : 8, target: captured });
    previous.current = null;
  };

  return (
    <>
      <button
        ref={trigger}
        type="button"
        className="window-menu-trigger"
        aria-haspopup="menu"
        aria-expanded={!!at}
        // Capture before pointer focus can collapse a contenteditable selection.
        onPointerDown={(event) => {
          if (at || !event.isPrimary || event.button !== 0) return;
          captureFrom(document.activeElement);
          targetCaptured.current = true;
        }}
        onPointerUp={() => { targetCaptured.current = false; }}
        onPointerCancel={() => { targetCaptured.current = false; }}
        onBlur={() => { targetCaptured.current = false; }}
        // Focus moves to this button before click, whether by pointer or Tab.
        onFocus={(event) => {
          if (targetCaptured.current) {
            targetCaptured.current = false;
            return;
          }
          captureFrom(event.relatedTarget);
        }}
        onClick={toggle}
      >
        Menu
        <ChevronDown size={13} aria-hidden />
      </button>
      {at ? (
        <Menu
          x={at.x}
          y={at.y}
          origin="top left"
          label="Menu"
          minWidth={236}
          items={menuItems(code, at.target)}
          onClose={() => setAt(null)}
        />
      ) : null}
    </>
  );
}
