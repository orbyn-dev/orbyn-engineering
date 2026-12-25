import { EditorView } from "@codemirror/view";
import type { CodeSelectionPayload } from "./chromeTypes";

export interface EditorSelectionSnapshot {
  path: string;
  line: number;
  endLine: number;
  excerpt: string | null;
  hasSelection: boolean;
}

export interface SplitPanePaths {
  active: string | null;
  second: string | null;
}

function findActiveSplitColumn(panes: SplitPanePaths): { column: HTMLElement | null; path: string | null } {
  if (typeof document === "undefined") return { column: null, path: panes.active };
  const columns = Array.from(document.querySelectorAll<HTMLElement>(".code-workspace .code-split > .code-column"));
  if (columns.length === 0) return { column: null, path: panes.active };

  const pathForIndex = (index: number) => (index === 1 && panes.second ? panes.second : panes.active);
  const activeEl = document.activeElement;

  for (let i = 0; i < columns.length; i++) {
    const col = columns[i]!;
    if (col.querySelector(".cm-editor.cm-focused") || (activeEl instanceof Node && col.contains(activeEl))) {
      return { column: col, path: pathForIndex(i) };
    }
  }
  for (let i = 0; i < columns.length; i++) {
    const col = columns[i]!;
    if (col.getAttribute("data-pane-active") === "true") {
      return { column: col, path: pathForIndex(i) };
    }
  }
  return { column: columns[0] ?? null, path: panes.active };
}

/** Resolves the file path of the currently active/focused split editor column. */
export function activeSplitPanePath(panes: SplitPanePaths): string | null {
  return findActiveSplitColumn(panes).path;
}

/** Reads the active CodeMirror selection or cursor line paired strictly with its owning split pane path. */
export function readCodeEditorSelection(panes: SplitPanePaths): EditorSelectionSnapshot | null {
  if (typeof document === "undefined") return null;
  const { column, path } = findActiveSplitColumn(panes);
  if (!path) return null;
  const target = column
    ? column.querySelector<HTMLElement>(".code-editor .cm-editor")
    : document.querySelector<HTMLElement>(".code-workspace .code-editor .cm-editor");
  if (!target) return null;
  const view = EditorView.findFromDOM(target);
  if (!view) return null;
  const range = view.state.selection.main;
  const startLine = view.state.doc.lineAt(range.from);
  const endPos = range.to > range.from ? range.to - 1 : range.to;
  const endLine = view.state.doc.lineAt(Math.max(range.from, endPos));
  const hasSelection = range.to > range.from;
  const excerpt = hasSelection ? view.state.sliceDoc(range.from, range.to) : startLine.text;
  return {
    path,
    line: startLine.number,
    endLine: endLine.number,
    excerpt: excerpt || null,
    hasSelection,
  };
}

/** Converts an editor selection snapshot into a handoff payload for docked Thread actions. */
export function toHandoffSelection(
  snapshot: EditorSelectionSnapshot | null,
  fallbackLine?: number | null,
  fallbackExcerpt?: string | null,
): CodeSelectionPayload | undefined {
  if (snapshot) {
    return {
      line: snapshot.line,
      end: snapshot.endLine,
      text: snapshot.excerpt ?? "",
    };
  }
  if (fallbackLine != null) {
    return {
      line: fallbackLine,
      end: fallbackLine,
      text: fallbackExcerpt ?? "",
    };
  }
  return undefined;
}
