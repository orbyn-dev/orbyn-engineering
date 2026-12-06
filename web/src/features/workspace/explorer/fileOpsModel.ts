import type { Thread } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { fileName, type FileTarget } from "../../../product/state/ui";
import {
  checkoutFileTarget,
  checkoutFileKey,
  checkoutFolderKey,
  checkoutKey,
  fileKey,
  folderKey,
  groupKey,
  threadPathOf,
  worktreeKey,
  type Row,
  type ThreadCheckout,
} from "./model";
import { levelKey, repoLevelKey } from "./store";

export type CreateKind = "file" | "folder";

/**
 * A folder the person may change: a folder of the open thread's own checkout (its folder, or a subfolder of the
 * worktree it runs in), or a folder of a multi-repository thread's chosen repository when that repository is trusted
 * (and has a `readRepoId` when it is not the primary one). The mutate route is scoped to that repository's worktree
 * (`?repo_id=` for non-primary repositories), so paths are relative to that repository's root.
 */
export interface FolderPlace {
  kind: "worktree" | "checkout";
  projectId: string;
  worktree?: ExplorerWorktree;
  checkout?: ThreadCheckout;
  /** The folder as the explorer names it: relative to the worktree or the repository; "" is its root. */
  levelPath: string;
  /** The row that draws this level: a folder row, or the worktree/repository root row. */
  parentKey: string;
  /** The folder as the mutate route names it: relative to the thread's own folder; "" is that folder. */
  opFolder: string;
  /** The folder on disk, for the delete confirm's Where row. */
  displayPath: string;
  /** The depth of the row that draws this level; the inline name field is one deeper. */
  depth: number;
}

/** A file row the person may rename or delete, with the folder that holds it. */
export interface FilePlace {
  row: Row;
  folder: FolderPlace;
  /** The file as the explorer names it. */
  path: string;
  name: string;
}

export const joinPath = (folder: string, name: string) => (folder === "" ? name : `${folder}/${name}`);

/** The folder of a `/` path: "" at the root. */
export const parentOf = (path: string) => (path.includes("/") ? path.slice(0, path.lastIndexOf("/")) : "");

/** A path on disk, with the separator its root uses. */
export function diskPath(base: string, relative: string): string {
  const root = base.replace(/[\\/]+$/, "");
  if (relative === "") return root;
  const separator = base.includes("\\") ? "\\" : "/";
  return `${root}${separator}${relative.split("/").join(separator)}`;
}

const checkoutPlace = (projectId: string, checkout: ThreadCheckout, levelPath: string, cwd: string, depth: number): FolderPlace => ({
  kind: "checkout",
  projectId,
  checkout,
  levelPath,
  parentKey: levelPath === "" ? checkoutKey(checkout) : checkoutFolderKey(checkout, levelPath),
  opFolder: levelPath,
  displayPath: diskPath(diskPath(cwd, checkout.repoName), levelPath),
  depth,
});

const checkoutWritable = (checkout: ThreadCheckout, thread: Thread): boolean =>
  checkout.threadId === thread.id &&
  checkout.trusted !== false &&
  (checkout.primary || checkout.readRepoId !== undefined);

/** The `repo_id` query parameter `mutateFile` sends for `place`: undefined for a worktree or primary checkout. */
export const mutateRepoId = (place: FolderPlace): string | undefined =>
  place.kind === "checkout" ? place.checkout?.readRepoId : undefined;

const worktreePlace = (projectId: string, worktree: ExplorerWorktree, levelPath: string, cwd: string, depth: number, opFolder?: string, parentKey?: string): FolderPlace => ({
  kind: "worktree",
  projectId,
  worktree,
  levelPath,
  parentKey: parentKey ?? (levelPath === "" ? worktreeKey(projectId, worktree.id) : folderKey(projectId, worktree.id, levelPath)),
  opFolder: opFolder ?? threadPathOf(worktree.path, cwd, levelPath) ?? "",
  displayPath: diskPath(worktree.path, levelPath),
  depth,
});

/** The folder a row draws, when the open thread may change what is in it. */
export function folderPlaceOf(row: Row, thread: Thread | null): FolderPlace | null {
  if (!thread || row.kind !== "dir" || row.path === undefined) return null;
  if (row.checkout) {
    if (!checkoutWritable(row.checkout, thread)) return null;
    return checkoutPlace(row.projectId, row.checkout, row.path, thread.cwd, row.depth);
  }
  if (!row.worktree) return null;
  const opFolder = threadPathOf(row.worktree.path, thread.cwd, row.path);
  if (opFolder === null) return null;
  return worktreePlace(row.projectId, row.worktree, row.path, thread.cwd, row.depth, opFolder);
}

/** The thread's own worktree row, when its root is the thread's folder: New file and New folder create there. */
export function worktreeRootPlace(row: Row, thread: Thread | null): FolderPlace | null {
  if (!thread || row.kind !== "worktree" || !row.current || !row.worktree) return null;
  const opFolder = threadPathOf(row.worktree.path, thread.cwd, "");
  // A subfolder thread's folder sits inside the worktree: its worktree row's root is not writable through the thread.
  if (opFolder === null) return null;
  return worktreePlace(row.projectId, row.worktree, "", thread.cwd, row.depth);
}

/** The root of the repository the open thread's explorer is showing, when the mutate route can reach it. */
export function checkoutRootPlace(rows: readonly Row[], thread: Thread | null, checkout: ThreadCheckout | null): FolderPlace | null {
  if (!thread || !checkout || !checkoutWritable(checkout, thread)) return null;
  const root = rows.find((row) => row.kind === "repo" && row.checkout === checkout);
  if (!root) return null;
  return checkoutPlace(root.projectId, checkout, "", thread.cwd, root.depth);
}

/** Where the header's New menu creates when no folder is focused: the open thread's own checkout root. */
export function currentRootPlace(rows: readonly Row[], thread: Thread | null, checkout: ThreadCheckout | null, worktrees: readonly ExplorerWorktree[] = []): FolderPlace | null {
  if (!thread) return null;
  if (checkout) return checkoutRootPlace(rows, thread, checkout);
  const own = rows.find((row) => row.kind === "worktree" && row.current && row.worktree);
  if (own) return worktreeRootPlace(own, thread);
  // A folder outside Git draws its files directly under the project row, with no worktree row of its own.
  const project = rows.find((row) => row.kind === "project" && row.projectId === thread.project_id);
  const flat = worktrees.find((worktree) => worktree.threads.some((one) => one.id === thread.id));
  const hasWorktreeGroup = rows.some((row) => row.key === groupKey(project?.projectId ?? "", "worktrees"));
  if (!project || project.open !== true || hasWorktreeGroup || !flat || threadPathOf(flat.path, thread.cwd, "") !== "") return null;
  return worktreePlace(project.projectId, flat, "", thread.cwd, project.depth, "", project.key);
}

/** The file row's folder, when the open thread may rename or delete the file. */
export function filePlaceOf(row: Row, thread: Thread | null): FilePlace | null {
  if (!thread || row.kind !== "file" || row.path === undefined) return null;
  const path = row.path;
  const folderPath = parentOf(path);
  if (row.checkout) {
    if (!checkoutWritable(row.checkout, thread)) return null;
    return { row, folder: checkoutPlace(row.projectId, row.checkout, folderPath, thread.cwd, row.depth - 1), path, name: fileName(path) };
  }
  if (!row.worktree) return null;
  const opFolder = threadPathOf(row.worktree.path, thread.cwd, folderPath);
  if (opFolder === null) return null;
  return { row, folder: worktreePlace(row.projectId, row.worktree, folderPath, thread.cwd, row.depth - 1, opFolder), path, name: fileName(path) };
}

/** The folder that holds `place`, which is where a folder's own delete reloads and returns focus. */
export function parentPlaceOf(place: FolderPlace, thread: Thread | null): FolderPlace | null {
  if (!thread) return null;
  const parent = parentOf(place.levelPath);
  if (place.kind === "checkout" && place.checkout) {
    if (!checkoutWritable(place.checkout, thread)) return null;
    return checkoutPlace(place.projectId, place.checkout, parent, thread.cwd, place.depth - 1);
  }
  if (!place.worktree) return null;
  const opFolder = threadPathOf(place.worktree.path, thread.cwd, parent);
  if (opFolder === null) return null;
  return worktreePlace(place.projectId, place.worktree, parent, thread.cwd, place.depth - 1, opFolder);
}

export const childPath = (place: FolderPlace, name: string) => joinPath(place.levelPath, name);
export const childOpPath = (place: FolderPlace, name: string) => joinPath(place.opFolder, name);
export const childDiskPath = (place: FolderPlace, name: string) => diskPath(place.displayPath, name);

/** The explorer row key of a child folder. */
export const folderKeyOf = (place: FolderPlace, path: string): string =>
  place.kind === "worktree" ? folderKey(place.projectId, place.worktree!.id, path) : checkoutFolderKey(place.checkout!, path);

/** The explorer row key of a child file. */
export const fileKeyOf = (place: FolderPlace, path: string): string =>
  place.kind === "worktree" ? fileKey(place.projectId, place.worktree!.id, path) : checkoutFileKey(place.checkout!, path);

/** The store key of the level this folder draws. */
export const levelKeyOf = (place: FolderPlace): string =>
  place.kind === "worktree"
    ? levelKey(place.projectId, place.worktree!.id, place.levelPath)
    : repoLevelKey(place.projectId, place.checkout!.threadId, place.checkout!.readRepoId, place.levelPath);

/** A file's tab target when it is opened from its explorer row. */
export function rowFileTarget(place: FolderPlace, path: string): FileTarget {
  if (place.checkout) return checkoutFileTarget(place.checkout, path);
  return { kind: "explorer", projectId: place.projectId, worktreeId: place.worktree!.id, path };
}

/** The tab a newly created file opens as: the open thread's own file, as a message names it. */
export function createdFileTarget(place: FolderPlace, name: string): FileTarget {
  if (place.checkout) return checkoutFileTarget(place.checkout, childPath(place, name));
  return { kind: "thread", path: childOpPath(place, name) };
}

/** Every tab a file may be open as, before and after a rename. */
export function renameTargets(place: FolderPlace, cwd: string, path: string, nextPath: string): { from: FileTarget; to: FileTarget }[] {
  const pairs: { from: FileTarget; to: FileTarget }[] = [];
  if (place.checkout) {
    pairs.push({ from: checkoutFileTarget(place.checkout, path), to: checkoutFileTarget(place.checkout, nextPath) });
    return pairs;
  }
  const worktree = place.worktree!;
  pairs.push({
    from: { kind: "explorer", projectId: place.projectId, worktreeId: worktree.id, path },
    to: { kind: "explorer", projectId: place.projectId, worktreeId: worktree.id, path: nextPath },
  });
  const oldThreadPath = threadPathOf(worktree.path, cwd, path);
  const newThreadPath = threadPathOf(worktree.path, cwd, nextPath);
  if (oldThreadPath !== null && newThreadPath !== null) {
    pairs.push({ from: { kind: "thread", path: oldThreadPath }, to: { kind: "thread", path: newThreadPath } });
  }
  return pairs;
}
