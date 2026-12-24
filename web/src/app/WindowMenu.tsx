import { ChevronDown } from "lucide-react";
import { useRef, useState } from "react";
import { useUi } from "../product/state/ui";
import { Menu, type MenuItem } from "../ui/Menu";
import { runWindowMenuItem } from "./windowControlsApi";

/** An item the shell runs: the integrated toolbar replaces the native menu bar's File, Edit, View and Window. */
const shellItem = (label: string, id: string, shortcut?: string): MenuItem => ({
  label,
  shortcut,
  onSelect: () => runWindowMenuItem(id),
});

/** An Edit item the page runs itself. */
const pageItem = (label: string, command: string): MenuItem => ({
  label,
  onSelect: () => {
    const exec = (document as Document & { execCommand?: (command: string) => boolean }).execCommand;
    if (typeof exec === "function") exec.call(document, command);
  },
});

type PasteTarget = (() => boolean) | null;

function pasteTarget(from: EventTarget | null): PasteTarget {
  if (!(from instanceof HTMLTextAreaElement || from instanceof HTMLInputElement)) return null;
  const { selectionStart, selectionEnd, selectionDirection } = from;
  const route = window.location.href;
  return () => {
    if (!from.isConnected || from.disabled || from.readOnly || window.location.href !== route) return false;
    from.focus({ preventScroll: true });
    if (document.activeElement !== from) return false;
    if (selectionStart !== null && selectionEnd !== null) {
      from.setSelectionRange(selectionStart, selectionEnd, selectionDirection ?? "none");
    }
    return document.execCommand?.("paste") === true;
  };
}

function pasteInto(target: PasteTarget) {
  try {
    if (target?.()) return;
  } catch {
    // WebView2 can reject scripted paste by throwing or returning false.
  }
  useUi.getState().pushToast("Couldn’t paste from the menu. Focus the field and press Ctrl+V.");
}

const groups = (code: boolean, target: PasteTarget): { heading: string; items: MenuItem[] }[] => [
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
      pageItem("Undo", "undo"),
      pageItem("Redo", "redo"),
      pageItem("Cut", "cut"),
      pageItem("Copy", "copy"),
      { label: "Paste", onSelect: () => pasteInto(target) },
      shellItem("Paste as Text", "paste-text", "Ctrl+Shift+V"),
      pageItem("Select All", "selectAll"),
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
const menuItems = (code: boolean, target: PasteTarget): MenuItem[] => groups(code, target).flatMap(({ heading, items }, group) =>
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
  const previous = useRef<PasteTarget>(null);
  const [at, setAt] = useState<{ x: number; y: number; target: PasteTarget } | null>(null);

  const toggle = () => {
    if (at) {
      trigger.current?.focus();
      setAt(null);
      return;
    }
    const box = trigger.current?.getBoundingClientRect();
    // Taken before the Menu mounts, so Escape and choosing an item return here even when the
    // opener was not focused by a synthetic click.
    trigger.current?.focus();
    setAt({ x: box?.left ?? 8, y: box ? box.bottom + 4 : 8, target: previous.current });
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
        // Focus moves to this button before click, whether by pointer or Tab.
        onFocus={(event) => { previous.current = pasteTarget(event.relatedTarget); }}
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
