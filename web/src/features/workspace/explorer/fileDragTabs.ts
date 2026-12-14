import { parseFileTab, useUi, type FileTarget } from "../../../product/state/ui";
import { retargetFileTabs } from "./fileOpsTabs";
import { joinPath, type FolderPlace } from "./fileOpsModel";
import { threadPathOf } from "./model";

/** The part of `path` inside `folder`, or null when it is not below it. */
function under(folder: string, path: string): string | null {
  if (folder === "") return path;
  if (path === folder) return "";
  return path.startsWith(`${folder}/`) ? path.slice(folder.length + 1) : null;
}

/** One open tab under a moved folder, with where it moves to; null when it is outside that folder. */
function movedTarget(target: FileTarget, place: FolderPlace, cwd: string, oldPath: string, newPath: string): FileTarget | null {
  if (target.kind !== "thread" && target.kind !== "explorer") return null;
  if (place.checkout) {
    if (target.kind !== "thread" || target.repoId !== place.checkout.repoId) return null;
    const rest = under(oldPath, target.path);
    return rest === null ? null : { ...target, path: joinPath(newPath, rest) };
  }
  const worktree = place.worktree;
  if (!worktree) return null;
  if (target.kind === "explorer") {
    if (target.projectId !== place.projectId || target.worktreeId !== worktree.id) return null;
    const rest = under(oldPath, target.path);
    return rest === null ? null : { ...target, path: joinPath(newPath, rest) };
  }
  // A thread tab names the file relative to the thread's own folder, which may sit below the worktree root; the same
  // file shown as an explorer tab and as a thread tab follows together and keeps its place in the row.
  if (target.repoId !== undefined) return null;
  const before = threadPathOf(worktree.path, cwd, oldPath);
  const after = threadPathOf(worktree.path, cwd, newPath);
  if (before === null || after === null) return null;
  const rest = under(before, target.path);
  return rest === null ? null : { ...target, path: joinPath(after, rest) };
}

/**
 * A folder moved on disk takes every open tab under it with it: each tab that named a file below the old folder now
 * names the same file below the new one, in the same place in the row and still the shown tab when it was. A file's own
 * rename uses the narrower `renameTargets` in fileOpsModel.
 */
export function retargetMovedFolder(place: FolderPlace, cwd: string, oldPath: string, newPath: string): void {
  const pairs: { from: FileTarget; to: FileTarget }[] = [];
  for (const id of useUi.getState().panelTabOrder) {
    const target = parseFileTab(id);
    if (!target) continue;
    const to = movedTarget(target, place, cwd, oldPath, newPath);
    if (to) pairs.push({ from: target, to });
  }
  if (pairs.length > 0) retargetFileTabs(pairs);
}
