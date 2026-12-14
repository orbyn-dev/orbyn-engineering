import { useState, type ReactNode } from "react";
import type { Thread } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { canSendPersonKey } from "../../../api/personKey";
import { rpcWritesApi } from "../../../api/rpcWrites";
import { toFailure } from "../../../lib/useAsync";
import { noteFilesChanged } from "../../../product/state/fileTabRefresh";
import { fileName, useUi, type FileTarget } from "../../../product/state/ui";
import { copyText } from "../../../product/ui/copyText";
import { ContextMenu, type ContextMenuItem, type ContextMenuSection } from "../../../ui/native";
import { FileOpCreateRow } from "./FileOpField";
import { CannotDeleteFolderDialog, DeleteFileDialog, type CannotDeleteState, type DeleteDialogState } from "./FileOpDialogs";
import {
  childOpPath,
  childPath,
  createdFileTarget,
  currentRootPlace,
  diskPath,
  fileKeyOf,
  filePlaceOf,
  folderKeyOf,
  folderPlaceOf,
  levelKeyOf,
  mutateRepoId,
  parentPlaceOf,
  renameTargets,
  rowFileTarget,
  worktreeRootPlace,
  type CreateKind,
  type FilePlace,
  type FolderPlace,
} from "./fileOpsModel";
import { openFileTarget, retargetFileTabs } from "./fileOpsTabs";
import { retargetMovedFolder } from "./fileDragTabs";
import { renameMoveOf } from "./fileDragModel";
import { threadPathOf, type Row, type ThreadCheckout } from "./model";
import { useExplorer } from "./store";

/** The rows' worktrees when the project's list has not been read: no checkout is offered from them. */
const NO_WORKTREES: readonly ExplorerWorktree[] = [];

/** The row's label as a field the person is editing, passed to the row that draws it. */
export interface RenameView {
  initial: string;
  /** Rename selects the name before its extension; a folder selects all of it. */
  beforeExtension: boolean;
  busy: boolean;
  error: string | null;
  onSubmit(value: string): void;
  onCancel(): void;
}

interface CreateState {
  kind: CreateKind;
  place: FolderPlace;
  label: string;
  busy: boolean;
  error: string | null;
}

interface RenameState {
  rowKey: string;
  kind: "file" | "folder";
  /** The folder that holds the item: the level to read again. */
  folder: FolderPlace;
  /** The item's old path as the explorer names it. */
  path: string;
  name: string;
  busy: boolean;
  error: string | null;
}

export interface FileOps {
  /** Whether the thread's own checkout can be changed here: the header's + is offered only then. */
  offered: boolean;
  /** The create/rename/delete sections a row's menu adds; none for a row of another checkout. */
  menuFor(row: Row): ContextMenuSection[];
  /** Where the header's menu is open, and how it opens and closes. */
  newMenu: { x: number; y: number } | null;
  openNewMenu(x: number, y: number): void;
  closeNewMenu(): void;
  /** The New field's place among `rows`, and the row itself; -1 and null when no field is open. */
  createIndex: number;
  createRow: ReactNode;
  /** The inline rename view for a row, when it is the row being renamed. */
  renameFor(row: Row): RenameView | undefined;
  startRename(row: Row): boolean;
  requestDelete(row: Row): boolean;
  /** The New menu and the confirm/alert dialogs, drawn once by the explorer. */
  layer: ReactNode;
}

/** A path on disk for a folder row the person may not be able to change: the copies work on any row. */
function folderDiskPath(row: Row, thread: Thread | null): string {
  if (row.checkout) return diskPath(diskPath(thread?.cwd ?? "", row.checkout.repoName), row.path ?? "");
  if (row.worktree) return diskPath(row.worktree.path, row.path ?? "");
  return row.path ?? "";
}

/**
 * Create, rename and delete in the open thread's own checkout. Every control is offered only where the mutate route can
 * reach the row: the thread's own folder, and a trusted repository's tree of a multi-repository thread. The service's
 * own refusal sentence stays under the field or dialog that failed.
 */
export function useFileOps({
  rows,
  thread,
  checkout,
  focusKey,
  focusByKey,
  openFile,
}: {
  rows: readonly Row[];
  thread: Thread | null;
  checkout: ThreadCheckout | null;
  focusKey: string | null;
  focusByKey(key: string): void;
  openFile(target: FileTarget): void;
}): FileOps {
  const [create, setCreate] = useState<CreateState | null>(null);
  const [rename, setRename] = useState<RenameState | null>(null);
  const [deleting, setDeleting] = useState<DeleteDialogState | null>(null);
  const [cannotDelete, setCannotDelete] = useState<CannotDeleteState | null>(null);
  const [newMenu, setNewMenu] = useState<{ x: number; y: number } | null>(null);
  // A folder outside Git draws its files under its project row, with no worktree row to name the checkout.
  const storedWorktrees = useExplorer((state) => (thread ? state.worktrees[thread.project_id]?.data?.worktrees : undefined));
  const worktrees: readonly ExplorerWorktree[] = storedWorktrees ?? NO_WORKTREES;

  const canWrite = canSendPersonKey() && thread !== null;

  const reloadLevel = async (place: FolderPlace) => {
    const store = useExplorer.getState();
    if (place.kind === "worktree") await store.loadLevel(place.projectId, place.worktree!.id, place.levelPath, { refresh: true });
    else await store.loadRepoLevel(place.projectId, place.checkout!.threadId, place.checkout!.readRepoId, place.levelPath, { refresh: true });
  };

  /** A folder's own entries, read first when the level was never unfolded. */
  const countIn = async (place: FolderPlace): Promise<number> => {
    const store = useExplorer.getState();
    const key = levelKeyOf(place);
    const held = place.kind === "worktree" ? store.levels[key] : store.repoLevels[key];
    if (held?.data) return held.data.entries.length;
    if (place.kind === "worktree") await store.loadLevel(place.projectId, place.worktree!.id, place.levelPath);
    else await store.loadRepoLevel(place.projectId, place.checkout!.threadId, place.checkout!.readRepoId, place.levelPath);
    const after = useExplorer.getState();
    return (place.kind === "worktree" ? after.levels[key] : after.repoLevels[key])?.data?.entries.length ?? 0;
  };

  const openField = (key: string) => {
    const state = useUi.getState();
    state.setPrefs({ explorerOpen: { ...state.explorerOpen, [key]: true } });
  };

  const beginCreate = (place: FolderPlace, kind: CreateKind) => {
    setRename(null);
    setCreate({ kind, place, label: kind === "file" ? "New file name" : "New folder name", busy: false, error: null });
    openField(place.parentKey);
  };

  const cancelCreate = () => {
    const place = create?.place;
    setCreate(null);
    if (place) focusByKey(place.parentKey);
  };

  const submitCreate = async (value: string) => {
    if (!create || !thread) return;
    if (value.trim() === "") return cancelCreate();
    const { kind, place } = create;
    setCreate((held) => (held ? { ...held, busy: true, error: null } : held));
    try {
      await rpcWritesApi.mutateFile(
        thread.id,
        {
          action: kind === "file" ? "create_file" : "create_directory",
          path: childOpPath(place, value),
        },
        mutateRepoId(place),
      );
    } catch (failure) {
      setCreate((held) => (held ? { ...held, busy: false, error: toFailure(failure).message } : held));
      return;
    }
    setCreate(null);
    await reloadLevel(place);
    const path = childPath(place, value);
    if (kind === "folder") {
      const key = folderKeyOf(place, path);
      openField(key);
      focusByKey(key);
    } else {
      openFile(createdFileTarget(place, value));
      focusByKey(fileKeyOf(place, path));
    }
  };

  const startRename = (row: Row): boolean => {
    if (!canWrite || !thread) return false;
    if (row.kind === "file") {
      const file = filePlaceOf(row, thread);
      if (!file) return false;
      setCreate(null);
      setRename({ rowKey: row.key, kind: "file", folder: file.folder, path: file.path, name: file.name, busy: false, error: null });
      return true;
    }
    if (row.kind === "dir") {
      const item = folderPlaceOf(row, thread);
      if (!item || item.levelPath === "") return false;
      const parent = parentPlaceOf(item, thread);
      if (!parent) return false;
      setCreate(null);
      setRename({ rowKey: row.key, kind: "folder", folder: parent, path: item.levelPath, name: fileName(item.levelPath), busy: false, error: null });
      return true;
    }
    return false;
  };

  const cancelRename = () => {
    const rowKey = rename?.rowKey;
    setRename(null);
    if (rowKey) focusByKey(rowKey);
  };

  const submitRename = async (value: string) => {
    if (!rename || !thread) return;
    if (value.trim() === "" || value === rename.name) return cancelRename();
    const { kind, folder, path, name } = rename;
    // A typed path with `/` is a move from the checkout root; a plain name stays a rename in the folder.
    const move = renameMoveOf(value, folder, thread.cwd);
    setRename((held) => (held ? { ...held, busy: true, error: null } : held));
    try {
      await rpcWritesApi.mutateFile(
        thread.id,
        {
          action: "move",
          path: childOpPath(folder, name),
          destination: move.destination,
        },
        mutateRepoId(folder),
      );
    } catch (failure) {
      setRename((held) => (held ? { ...held, busy: false, error: toFailure(failure).message } : held));
      return;
    }
    setRename(null);
    const target = { ...folder, levelPath: move.folderPath };
    if (kind === "file") retargetFileTabs(renameTargets(folder, thread.cwd, path, move.nextPath));
    else retargetMovedFolder(folder, thread.cwd, path, move.nextPath);
    await reloadLevel(folder);
    if (move.folderPath !== folder.levelPath) await reloadLevel(target);
    focusByKey(kind === "file" ? fileKeyOf(target, move.nextPath) : folderKeyOf(target, move.nextPath));
  };

  /** The tab label an open file already has, or null when it is not open. */
  const openLabel = (file: FilePlace, current: Thread): string | null => {
    const targets: FileTarget[] = [rowFileTarget(file.folder, file.path)];
    if (file.folder.worktree) {
      const relative = threadPathOf(file.folder.worktree.path, current.cwd, file.path);
      if (relative !== null) targets.push({ kind: "thread", path: relative });
    }
    if (!openFileTarget(targets)) return null;
    return file.folder.checkout ? `${fileName(file.path)} (${file.folder.checkout.name})` : fileName(file.path);
  };

  const requestDelete = (row: Row): boolean => {
    if (!canWrite || !thread) return false;
    const file = filePlaceOf(row, thread);
    if (file) {
      setDeleting({
        name: file.name,
        where: file.folder.displayPath,
        openLabel: openLabel(file, thread),
        onClose: () => setDeleting(null),
        onConfirm: async () => {
          await rpcWritesApi.mutateFile(thread.id, { action: "delete", path: childOpPath(file.folder, file.name) }, mutateRepoId(file.folder));
          const paths = [file.path];
          if (file.folder.worktree) {
            const relative = threadPathOf(file.folder.worktree.path, thread.cwd, file.path);
            if (relative !== null) paths.push(relative);
          }
          noteFilesChanged(paths);
          await reloadLevel(file.folder);
          setDeleting(null);
          focusByKey(file.folder.parentKey);
        },
      });
      return true;
    }
    const folder = folderPlaceOf(row, thread);
    if (!folder) return false;
    void (async () => {
      const count = await countIn(folder);
      if (count > 0) {
        setCannotDelete({ name: fileName(folder.levelPath), count, onClose: () => setCannotDelete(null) });
        return;
      }
      const parent = parentPlaceOf(folder, thread) ?? folder;
      setDeleting({
        name: fileName(folder.levelPath),
        where: folder.displayPath,
        openLabel: null,
        onClose: () => setDeleting(null),
        onConfirm: async () => {
          await rpcWritesApi.mutateFile(thread.id, { action: "delete", path: folder.opFolder }, mutateRepoId(folder));
          await reloadLevel(parent);
          setDeleting(null);
          focusByKey(parent.parentKey);
        },
      });
    })();
    return true;
  };

  const focusedPlace = (): FolderPlace | null => {
    const row = rows.find((one) => one.key === focusKey);
    return row && row.kind === "dir" ? folderPlaceOf(row, thread) : null;
  };
  const newTarget = (): FolderPlace | null => focusedPlace() ?? currentRootPlace(rows, thread, checkout, worktrees);
  const offered = canWrite && newTarget() !== null;

  const newFile = (place: FolderPlace): ContextMenuItem => ({ id: "new-file", label: "New file", onSelect: () => beginCreate(place, "file") });
  const newFolder = (place: FolderPlace): ContextMenuItem => ({ id: "new-folder", label: "New folder", onSelect: () => beginCreate(place, "folder") });
  const renameItem = (row: Row): ContextMenuItem => ({ id: "rename", label: "Rename", shortcut: "F2", onSelect: () => startRename(row) });
  const deleteItem = (row: Row): ContextMenuItem => ({ id: "delete", label: "Delete…", destructive: true, onSelect: () => requestDelete(row) });

  const menuFor = (row: Row): ContextMenuSection[] => {
    const sections: ContextMenuSection[] = [];
    if (canWrite && thread) {
      if (row.kind === "file") {
        if (filePlaceOf(row, thread)) {
          sections.push(
            { id: "ops-edit", items: [renameItem(row)] },
            { id: "ops-danger", items: [deleteItem(row)] },
          );
        }
      } else if (row.kind === "dir") {
        const place = folderPlaceOf(row, thread);
        if (place) {
          sections.push(
            { id: "ops-create", items: [newFile(place), newFolder(place), renameItem(row)] },
            { id: "ops-danger", items: [deleteItem(row)] },
          );
        }
      } else if (row.kind === "worktree") {
        const place = worktreeRootPlace(row, thread);
        if (place) sections.push({ id: "ops-create", items: [newFile(place), newFolder(place)] });
      }
    }
    if (row.kind === "dir" && row.path !== undefined) {
      const relative = row.path;
      const absolute = folderDiskPath(row, thread);
      sections.push({
        id: "ops-copy",
        items: [
          { id: "copy-path", label: "Copy path", onSelect: () => void copyText(absolute, "Path copied") },
          { id: "copy-relative-path", label: "Copy relative path", onSelect: () => void copyText(relative, "Path copied") },
        ],
      });
    }
    return sections;
  };

  const newSections: ContextMenuSection[] = offered
    ? [
        {
          id: "new",
          items: [
            { id: "new-file", label: "New file", onSelect: () => { const place = newTarget(); if (place) beginCreate(place, "file"); } },
            { id: "new-folder", label: "New folder", onSelect: () => { const place = newTarget(); if (place) beginCreate(place, "folder"); } },
          ],
        },
      ]
    : [];

  const parentIndex = create ? rows.findIndex((row) => row.key === create.place.parentKey) : -1;
  const createIndex = create && parentIndex >= 0 ? parentIndex + 1 : -1;
  const createRow =
    create && createIndex >= 0 ? (
      <FileOpCreateRow
        key={`new:${create.place.parentKey}:${create.kind}`}
        depth={create.place.depth + 1}
        label={create.label}
        busy={create.busy}
        error={create.error}
        onSubmit={(value) => void submitCreate(value)}
        onCancel={cancelCreate}
      />
    ) : null;

  const renameFor = (row: Row): RenameView | undefined =>
    rename && rename.rowKey === row.key
      ? {
          initial: rename.name,
          beforeExtension: rename.kind === "file",
          busy: rename.busy,
          error: rename.error,
          onSubmit: (value) => void submitRename(value),
          onCancel: cancelRename,
        }
      : undefined;

  const layer = (
    <>
      <ContextMenu
        open={newMenu !== null}
        position={newMenu}
        ariaLabel="New"
        sections={newSections}
        onClose={() => setNewMenu(null)}
      />
      {deleting ? <DeleteFileDialog state={deleting} /> : null}
      {cannotDelete ? <CannotDeleteFolderDialog state={cannotDelete} /> : null}
    </>
  );

  return {
    offered,
    menuFor,
    newMenu,
    openNewMenu: (x, y) => setNewMenu({ x, y }),
    closeNewMenu: () => setNewMenu(null),
    createIndex,
    createRow,
    renameFor,
    startRename,
    requestDelete,
    layer,
  };
}
