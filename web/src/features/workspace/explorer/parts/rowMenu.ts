import type { Thread } from "../../../../api/types";
import type { EditorInfo } from "../../../../generated/EditorInfo";
import { primaryEditor } from "../../../../product/composer/editorPreferences";
import { formatShortcut } from "../../../../product/shell/shortcuts";
import { copyText } from "../../../../product/ui/copyText";
import type { ContextMenuSection } from "../../../../ui/native";
import type { FileMention, Row } from "../model";
import { canStartThreadIn, startThreadIn } from "../startThread";

export interface RowMenuDeps {
  threads: readonly Thread[];
  current: Thread | undefined;
  editors: EditorInfo[];
  preferredEditor: string | null;
  opsMenuFor(row: Row): ContextMenuSection[];
  openFile(row: Row): void;
  outsideEditor(row: Row): void;
  addToThread(row: Row): void;
  mentioned(row: Row): FileMention | null;
  ownsFile(row: Row): boolean;
  threadPath(row: Row): string | null;
  openInManager(editorId: string, path: string): void;
}

export interface BuiltRowMenu {
  label: string;
  sections: ContextMenuSection[];
}

/** Builds ContextMenu sections for worktree, folder, or file rows in the explorer tree. */
export function buildRowMenu(row: Row, deps: RowMenuDeps): BuiltRowMenu | null {
  if (row.kind === "worktree" && row.worktree) {
    const worktree = row.worktree;
    const actionItems = [
      ...(canStartThreadIn(worktree, deps.threads)
        ? [{ id: "new-thread-here", label: "New thread here", onSelect: () => startThreadIn(row.projectId, worktree) }]
        : []),
      { id: "copy-path", label: "Copy path", onSelect: () => void copyText(worktree.path, "Path copied") },
    ];
    return {
      label: "Worktree actions",
      sections: [
        ...deps.opsMenuFor(row),
        { id: "worktree-actions", items: actionItems },
      ],
    };
  }

  if (row.kind === "dir" && row.path !== undefined && (row.worktree || row.checkout)) {
    return {
      label: "Folder actions",
      sections: deps.opsMenuFor(row),
    };
  }

  if (row.kind === "file" && row.checkout && row.path !== undefined) {
    const path = row.path;
    const file = deps.mentioned(row);
    return {
      label: "File actions",
      sections: [
        {
          id: "file-primary",
          items: [
            { id: "open", label: "Open", shortcut: "↵", onSelect: () => deps.openFile(row) },
            ...(file ? [{ id: "add-to-thread", label: "Add to this thread", shortcut: "@", onSelect: () => deps.addToThread(row) }] : []),
            { id: "copy-path", label: "Copy path", onSelect: () => void copyText(path, "Path copied") },
          ],
        },
        ...deps.opsMenuFor(row),
      ],
    };
  }

  if (row.kind !== "file" || !row.worktree || row.path === undefined) return null;
  const { worktree, path } = row;
  const owned = deps.ownsFile(row);
  const file = deps.mentioned(row);
  const editor = owned ? primaryEditor(deps.editors, deps.preferredEditor) : null;
  const manager = owned ? deps.editors.find((one) => one.file_manager) : undefined;
  const separator = worktree.path.includes("\\") ? "\\" : "/";
  const fullPath = `${worktree.path.replace(/[\\/]+$/, "")}${separator}${path.split("/").join(separator)}`;

  return {
    label: "File actions",
    sections: [
      {
        id: "file-primary",
        items: [
          { id: "open", label: "Open", shortcut: "↵", onSelect: () => deps.openFile(row) },
          ...(editor
            ? [{ id: "open-outside-editor", label: "Open in an outside editor", shortcut: formatShortcut("alt+↵"), onSelect: () => deps.outsideEditor(row) }]
            : []),
          ...(file
            ? [{ id: "add-to-thread", label: "Add to this thread", shortcut: "@", onSelect: () => deps.addToThread(row) }]
            : []),
        ],
      },
      {
        id: "file-copy",
        items: [
          { id: "copy-path", label: "Copy path", onSelect: () => void copyText(fullPath, "Path copied") },
          { id: "copy-relative-path", label: "Copy relative path", onSelect: () => void copyText(path, "Path copied") },
          ...(manager && deps.current
            ? [{ id: "reveal-in-manager", label: `Reveal in ${manager.name}`, onSelect: () => deps.openInManager(manager.id, deps.threadPath(row) ?? path) }]
            : []),
        ],
      },
      ...deps.opsMenuFor(row),
    ],
  };
}
