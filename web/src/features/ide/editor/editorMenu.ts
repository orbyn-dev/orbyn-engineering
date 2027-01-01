import { selectAll } from "@codemirror/commands";
import { gotoLine, openSearchPanel } from "@codemirror/search";
import { EditorView } from "@codemirror/view";
import { canSendPersonKey } from "../../../api/personKey";
import { isMacClient } from "../../../lib/platform";
import { useUi } from "../../../product/state/ui";
import type { ContextMenuSection } from "../../../ui/native";
import { detectDefaultBreak, normalizeLineBreaks, type LineBreak } from "./lineEndings";

export const LARGE_FILE_BYTES = 500 * 1024;
export const MINIFIED_LINE_CHARS = 10_000;

export interface LargeFileGuardResult {
  guarded: boolean;
  reason: "large" | "minified" | null;
}

/** Detects files > 500 KiB or minified files containing any single line > 10,000 chars. */
export function checkLargeFileGuard(text: string, sizeBytes?: number): LargeFileGuardResult {
  if (Math.max(sizeBytes ?? 0, text.length) > LARGE_FILE_BYTES) {
    return { guarded: true, reason: "large" };
  }
  let lineStart = 0;
  const len = text.length;
  while (lineStart < len) {
    let next = text.indexOf("\n", lineStart);
    if (next === -1) next = len;
    const lineLen = next - lineStart;
    if (lineLen > MINIFIED_LINE_CHARS) {
      return { guarded: true, reason: "minified" };
    }
    lineStart = next + 1;
  }
  return { guarded: false, reason: null };
}

export interface FileStats {
  indentLabel: "Spaces 2" | "Spaces 4" | "Tabs";
  tabSize: 2 | 4;
  eolLabel: "LF" | "CRLF" | "CR";
}

const SAMPLE_LINES = 200;
const SAMPLE_MAX_CHARS = 64 * 1024;

/** Infers indentation style (Tabs / Spaces 2 / Spaces 4) and dominant EOL from a bounded file sample. */
export function detectFileStats(text: string): FileStats {
  const breaks: LineBreak[] = [];
  let tabLines = 0;
  let space2Votes = 0;
  let space4Votes = 0;
  let lineCount = 0;
  let pos = 0;
  const len = Math.min(text.length, SAMPLE_MAX_CHARS);

  while (pos < len && lineCount < SAMPLE_LINES) {
    let end = pos;
    while (end < len && text.charCodeAt(end) !== 10 && text.charCodeAt(end) !== 13) end += 1;
    const line = text.slice(pos, end);
    if (end < len) {
      if (text.charCodeAt(end) === 13 && text.charCodeAt(end + 1) === 10) {
        breaks.push("\r\n");
        pos = end + 2;
      } else if (text.charCodeAt(end) === 13) {
        breaks.push("\r");
        pos = end + 1;
      } else {
        breaks.push("\n");
        pos = end + 1;
      }
    } else {
      pos = len;
    }
    lineCount += 1;
    if (!line) continue;
    const first = line.charCodeAt(0);
    if (first === 9) {
      tabLines += 1;
    } else if (first === 32) {
      let spaces = 0;
      while (spaces < line.length && line.charCodeAt(spaces) === 32) spaces += 1;
      if (spaces < line.length && line[spaces] !== "*") {
        if (spaces % 4 === 0) space4Votes += 1;
        else if (spaces % 2 === 0) space2Votes += 1;
      }
    }
  }

  const dominant = detectDefaultBreak(breaks);
  const eolLabel: FileStats["eolLabel"] =
    dominant === "\r\n" ? "CRLF" : dominant === "\r" ? "CR" : "LF";

  if (tabLines > 0 && tabLines >= space2Votes + space4Votes) {
    return { indentLabel: "Tabs", tabSize: 4, eolLabel };
  }
  if (space2Votes > 0) {
    return { indentLabel: "Spaces 2", tabSize: 2, eolLabel };
  }
  if (space4Votes > 0) {
    return { indentLabel: "Spaces 4", tabSize: 4, eolLabel };
  }
  return { indentLabel: "Spaces 2", tabSize: 2, eolLabel };
}

export function joinCheckoutPath(cwd: string | undefined, relPath: string): string {
  if (!cwd) return relPath;
  const trimmed = cwd.replace(/[\\/]+$/, "");
  return relPath ? `${trimmed}/${relPath}` : trimmed;
}

export async function copyTextToClipboard(text: string, toast?: string): Promise<boolean> {
  const clipboard = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
  if (!clipboard?.writeText) return false;
  try {
    await clipboard.writeText(text);
    if (toast) useUi.getState().pushToast(toast);
    return true;
  } catch {
    return false;
  }
}

async function readTextFromClipboard(): Promise<string | null> {
  const clipboard = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
  if (!clipboard?.readText) return null;
  try {
    return await clipboard.readText();
  } catch {
    return null;
  }
}

interface ClipboardMutationSnapshot {
  view: EditorView;
  doc: EditorView["state"]["doc"];
  selection: EditorView["state"]["selection"];
  initialActive: Element | null;
  hadEditorFocus: boolean;
  opToken: number;
  canMutate?: () => boolean;
}

const activeClipboardOps = new WeakMap<EditorView, number>();

function isViewWritable(view: EditorView, canMutate?: () => boolean): boolean {
  if (!view.dom.isConnected || view.composing || view.compositionStarted) return false;
  if (view.state.readOnly || !view.state.facet(EditorView.editable)) return false;
  if (view.dom.closest("[inert], [hidden]")) return false;
  if (canMutate && !canMutate()) return false;
  return true;
}

function captureClipboardSnapshot(
  view: EditorView,
  canMutate?: () => boolean,
): ClipboardMutationSnapshot | null {
  if (!isViewWritable(view, canMutate)) return null;
  const ownerDoc = view.dom.ownerDocument;
  const initialActive = ownerDoc.activeElement;
  const hadEditorFocus = view.contentDOM.contains(initialActive);
  if (
    !hadEditorFocus &&
    initialActive &&
    initialActive !== ownerDoc.body &&
    initialActive !== ownerDoc.documentElement
  ) {
    return null;
  }
  const opToken = (activeClipboardOps.get(view) ?? 0) + 1;
  activeClipboardOps.set(view, opToken);
  return {
    view,
    doc: view.state.doc,
    selection: view.state.selection,
    initialActive,
    hadEditorFocus,
    opToken,
    canMutate,
  };
}

function matchesClipboardSnapshot(snapshot: ClipboardMutationSnapshot): boolean {
  const { view, doc, selection, initialActive, hadEditorFocus, opToken, canMutate } = snapshot;
  if (activeClipboardOps.get(view) !== opToken) return false;
  if (!isViewWritable(view, canMutate)) return false;
  if (view.state.doc !== doc) return false;
  if (!view.state.selection.eq(selection)) return false;
  const active = view.dom.ownerDocument.activeElement;
  if (hadEditorFocus) {
    return view.contentDOM.contains(active);
  }
  return active === initialActive;
}

export interface EditorSelectionRange {
  line: number;
  end: number;
  text: string;
}

export interface EditorMenuOptions {
  view: EditorView;
  path: string;
  cwd?: string;
  locked: boolean;
  canMutate?: () => boolean;
  onRevealInFinder?: (path: string) => void;
  onSendSelection?: (selection: EditorSelectionRange) => void;
}

function focusPanelInput(view: EditorView, selector: string) {
  const focusInput = (): boolean => {
    if (!view.dom.isConnected) return false;
    const input = view.dom.querySelector<HTMLInputElement>(selector);
    if (!input) return false;
    input.focus();
    input.select();
    return document.activeElement === input;
  };
  if (!focusInput()) requestAnimationFrame(() => { focusInput(); });
}

/** Builds native Orbyn ContextMenu sections for the CodeMirror 6 editor. */
export function buildEditorMenuSections({
  view,
  path,
  cwd,
  locked,
  canMutate,
  onRevealInFinder,
  onSendSelection,
}: EditorMenuOptions): ContextMenuSection[] {
  const mac = isMacClient();
  const mod = (key: string) => (mac ? `⌘${key}` : `Ctrl+${key}`);
  const { from, to, empty } = view.state.selection.main;
  const selectionRange: EditorSelectionRange | null = empty
    ? null
    : {
      line: view.state.doc.lineAt(from).number,
      end: view.state.doc.lineAt(to).number,
      text: view.state.sliceDoc(from, Math.min(to, from + 4096)),
    };
  const canOpenOutside = canSendPersonKey() && Boolean(onRevealInFinder);

  return [
    {
      id: "edit",
      items: [
        {
          id: "cut",
          label: "Cut",
          shortcut: mod("X"),
          disabled: locked || empty,
          onSelect: () => {
            if (locked) return;
            const snapshot = captureClipboardSnapshot(view, canMutate);
            if (!snapshot || snapshot.selection.main.empty) return;
            const { from: cutFrom, to: cutTo } = snapshot.selection.main;
            const textToCopy = snapshot.doc.sliceString(cutFrom, cutTo);
            void copyTextToClipboard(textToCopy).then((copied) => {
              if (!copied || !matchesClipboardSnapshot(snapshot)) return;
              snapshot.view.dispatch({
                changes: { from: cutFrom, to: cutTo, insert: "" },
                selection: { anchor: cutFrom },
              });
              if (snapshot.hadEditorFocus) snapshot.view.focus();
            });
          },
        },
        {
          id: "copy",
          label: "Copy",
          shortcut: mod("C"),
          disabled: empty,
          onSelect: () => {
            const { from: copyFrom, to: copyTo, empty: copyEmpty } = view.state.selection.main;
            if (copyEmpty) return;
            void copyTextToClipboard(view.state.sliceDoc(copyFrom, copyTo));
            view.focus();
          },
        },
        {
          id: "paste",
          label: "Paste",
          shortcut: mod("V"),
          disabled: locked,
          onSelect: () => {
            if (locked) return;
            const snapshot = captureClipboardSnapshot(view, canMutate);
            if (!snapshot) return;
            void readTextFromClipboard().then((clip) => {
              if (!clip || !matchesClipboardSnapshot(snapshot)) return;
              const { from: pasteFrom, to: pasteTo } = snapshot.selection.main;
              const insertedLength = normalizeLineBreaks(clip).length;
              snapshot.view.dispatch({
                changes: { from: pasteFrom, to: pasteTo, insert: clip },
                selection: { anchor: pasteFrom + insertedLength },
              });
              if (snapshot.hadEditorFocus) snapshot.view.focus();
            });
          },
        },
        {
          id: "select-all",
          label: "Select All",
          shortcut: mod("A"),
          onSelect: () => {
            view.focus();
            selectAll(view);
          },
        },
      ],
    },
    {
      id: "navigate",
      items: [
        {
          id: "find",
          label: "Find",
          shortcut: mod("F"),
          onSelect: () => {
            view.focus();
            openSearchPanel(view);
            focusPanelInput(view, '.cm-panel.cm-search input[name="search"]');
          },
        },
        {
          id: "goto-line",
          label: "Go to Line",
          shortcut: mac ? "⌃G" : "Ctrl+G",
          onSelect: () => {
            view.focus();
            gotoLine(view);
            focusPanelInput(view, ".cm-panel.cm-goto-line input");
          },
        },
      ],
    },
    {
      id: "file",
      items: [
        {
          id: "copy-path",
          label: "Copy Path",
          onSelect: () => {
            void copyTextToClipboard(joinCheckoutPath(cwd, path), "Path copied");
          },
        },
        {
          id: "copy-relative-path",
          label: "Copy Relative Path",
          onSelect: () => {
            void copyTextToClipboard(path, "Relative path copied");
          },
        },
        {
          id: "reveal-in-finder",
          label: "Reveal in Finder",
          disabled: !canOpenOutside,
          onSelect: () => {
            if (canOpenOutside) onRevealInFinder?.(path);
          },
        },
        {
          id: "send-selection",
          label: "Send Selection to Chat",
          disabled: !selectionRange || !onSendSelection,
          onSelect: () => {
            if (selectionRange && onSendSelection) onSendSelection(selectionRange);
          },
        },
      ],
    },
  ];
}
