import type { Thread } from "../../../api/types";
import { fileName } from "../../../product/state/ui";
import {
  checkoutRootPlace,
  childOpPath,
  filePlaceOf,
  folderPlaceOf,
  joinPath,
  parentOf,
  parentPlaceOf,
  worktreeRootPlace,
  type FolderPlace,
} from "./fileOpsModel";
import { insidePath, type Row } from "./model";

/**
 * The private type a file-tree move carries. The mention drag's type is `application/x-orbyn-file`, which the composer
 * accepts as a file mention; this one is never read there, so a folder, or a file that can only be moved, is never added
 * to a message.
 */
export const FILE_MOVE_TYPE = "application/x-orbyn-file-move";

/** The drop ring's fade-in (Designer spec): it is instant under reduced motion. */
export const DROP_RING_MS = 80;

/** A folder as the move route names it: the checkout root has no trailing `/` (`repo/` is the root, not a child). */
const opFolderOf = (place: FolderPlace) => place.opFolder.replace(/\/+$/, "");

/** One row that may be dragged to move it: a file or folder of the open thread's own checkout. */
export interface MoveSource {
  rowKey: string;
  name: string;
  isFolder: boolean;
  /** Its path as the explorer tree names it, relative to the worktree or repository. */
  path: string;
  /** The folder that holds it; the move route names it relative to the thread's own folder. */
  folder: FolderPlace;
  /** The item as the move route names it. */
  opPath: string;
}

/** The one row a move may land on: a folder of the same checkout, or the checkout's own root row. */
export interface MoveTarget {
  rowKey: string;
  folder: FolderPlace;
}

/** What one valid drop sends, and where its row lands. */
export interface MovePlan {
  /** The whole path after the move, as the move route names it. */
  destination: string;
  /** The item's path in the target's tree, for the row key and the open tabs. */
  nextPath: string;
}

/** A row that can be moved, with the folder that holds it, or null for every other row. */
export function moveSourceOf(row: Row, thread: Thread | null): MoveSource | null {
  if (!thread) return null;
  if (row.kind === "file") {
    const file = filePlaceOf(row, thread);
    if (!file) return null;
    return { rowKey: row.key, name: file.name, isFolder: false, path: file.path, folder: file.folder, opPath: joinPath(opFolderOf(file.folder), file.name) };
  }
  if (row.kind === "dir") {
    const folder = folderPlaceOf(row, thread);
    const parent = folder ? parentPlaceOf(folder, thread) : null;
    if (!folder || !parent) return null;
    return { rowKey: row.key, name: fileName(folder.levelPath), isFolder: true, path: folder.levelPath, folder: parent, opPath: opFolderOf(folder) };
  }
  return null;
}

/** A row a move may land on: a folder of the open thread's own checkout, or its current worktree/repository root row. */
export function moveTargetOf(row: Row, thread: Thread | null, rows: readonly Row[]): MoveTarget | null {
  if (!thread) return null;
  if (row.kind === "dir") {
    const folder = folderPlaceOf(row, thread);
    return folder ? { rowKey: row.key, folder } : null;
  }
  if (row.kind === "worktree" && row.current) {
    const folder = worktreeRootPlace(row, thread);
    return folder ? { rowKey: row.key, folder } : null;
  }
  if (row.kind === "repo" && row.current && row.checkout) {
    const folder = checkoutRootPlace(rows, thread, row.checkout);
    return folder ? { rowKey: row.key, folder } : null;
  }
  return null;
}

/** True when two folder places belong to the same writable checkout (same worktree or same thread repository). */
function sameCheckout(a: FolderPlace, b: FolderPlace): boolean {
  if (a.kind !== b.kind || a.projectId !== b.projectId) return false;
  if (a.kind === "checkout") {
    return (
      a.checkout !== undefined &&
      b.checkout !== undefined &&
      a.checkout.threadId === b.checkout.threadId &&
      a.checkout.repoId === b.checkout.repoId &&
      a.checkout.readRepoId === b.checkout.readRepoId
    );
  }
  return a.worktree !== undefined && b.worktree !== undefined && a.worktree.id === b.worktree.id;
}

/**
 * The move one valid drop sends, or null when there is nothing to do: a cross-checkout or cross-repository drop, the
 * folder that already holds the item, and a folder over itself send no request. A folder over one of its own subfolders
 * is sent, and the service decides.
 */
export function planMove(source: MoveSource, target: MoveTarget): MovePlan | null {
  if (!sameCheckout(source.folder, target.folder)) return null;
  const targetOp = opFolderOf(target.folder);
  if (targetOp === opFolderOf(source.folder)) return null;
  if (source.isFolder && targetOp === source.opPath) return null;
  return {
    destination: joinPath(targetOp, source.name),
    nextPath: joinPath(target.folder.levelPath, source.name),
  };
}

/** A typed name, or a typed path from the checkout root, as the rename field's one move. */
export interface RenameMove {
  /** What the move route receives: the typed path as it is, or the same folder's child for a plain name. */
  destination: string;
  /** The item's path in the explorer tree after the move. */
  nextPath: string;
  /** The folder that receives it, in the explorer tree. */
  folderPath: string;
  /** True for a path typed with a `/`; a plain name stays a same-folder rename. */
  relative: boolean;
}

/**
 * Rename (F2) interprets a typed path containing `/` as a move from the checkout root: the path is sent as typed, so an
 * empty segment, a leading `/` or a `..` segment reaches the service unread by the web. A plain name stays a rename in
 * the folder the row is in.
 */
export function renameMoveOf(value: string, place: FolderPlace, cwd: string): RenameMove {
  if (!value.includes("/")) {
    return {
      destination: childOpPath(place, value),
      nextPath: joinPath(place.levelPath, value),
      folderPath: place.levelPath,
      relative: false,
    };
  }
  // The field's path is rooted at the checkout the tree shows. A thread in a worktree subfolder names its own folder,
  // so the explorer path keeps that prefix; a repository's tree is already rooted at that repository's worktree.
  let nextPath = value;
  if (!place.checkout && place.worktree) {
    const base = insidePath(place.worktree.path, cwd);
    if (base !== null && base !== "") nextPath = joinPath(base, value);
  }
  return { destination: value, nextPath, folderPath: parentOf(nextPath), relative: true };
}
