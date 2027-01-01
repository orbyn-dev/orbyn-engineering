import { hasEdits } from "../../session/codeRecovery";
import type { CodeSession, Document } from "../../session/codeSession";

function parentFoldersOf(path: string): string[] {
  const parts = path.split("/").filter(Boolean);
  return parts.slice(0, -1).map((_, idx) => parts.slice(0, idx + 1).join("/"));
}

function isProtectedDoc(doc: Document): boolean {
  return hasEdits(doc) || Boolean(doc.saving) || Boolean(doc.conflict || doc.conflictKind);
}

/**
 * Updates open tabs, active/split pointers, expanded folders, closed-tab history,
 * and saved cursor positions when a file or folder is renamed/moved in Explorer.
 * Preserves any unsaved, saving, or conflicted destination buffers on collision.
 * Returns true if any open tab matched and was updated in place.
 */
export function remapRenamedPaths(
  session: CodeSession,
  oldPath: string,
  newPath: string,
  directory: boolean,
): boolean {
  if (!oldPath || !newPath || oldPath === newPath) return false;
  const prefix = oldPath + "/";
  const matches = (candidate: string) =>
    candidate === oldPath || (directory && candidate.startsWith(prefix));
  const remap = (candidate: string) => {
    if (candidate === oldPath) return newPath;
    if (directory && candidate.startsWith(prefix)) return newPath + candidate.slice(oldPath.length);
    return candidate;
  };

  const state = session.store.getState();
  const protectedTargets = new Set<string>();
  for (const doc of [...state.docs, ...(session.restoringDrafts?.() ?? [])]) {
    if (!matches(doc.file.path) && isProtectedDoc(doc)) {
      protectedTargets.add(doc.file.path);
    }
  }

  const remappedPaths = new Map<string, string>();
  for (const doc of state.docs) {
    if (!matches(doc.file.path)) continue;
    const targetPath = remap(doc.file.path);
    if (!protectedTargets.has(targetPath)) {
      remappedPaths.set(doc.file.path, targetPath);
    }
  }

  const claimedTargets = new Set(remappedPaths.values());
  const seen = new Set<string>();
  const nextDocs: Document[] = [];

  for (const doc of state.docs) {
    const targetPath = remappedPaths.get(doc.file.path);
    if (targetPath !== undefined) {
      if (seen.has(targetPath)) continue;
      seen.add(targetPath);
      nextDocs.push({ ...doc, file: { ...doc.file, path: targetPath }, pinned: true });
      continue;
    }
    if (!matches(doc.file.path) && claimedTargets.has(doc.file.path)) continue;
    if (seen.has(doc.file.path)) continue;
    seen.add(doc.file.path);
    nextDocs.push(doc);
  }

  for (const [sourcePath, targetPath] of remappedPaths) {
    const point = session.positions.get(sourcePath);
    session.positions.delete(sourcePath);
    if (point) session.positions.set(targetPath, point);
    else session.positions.delete(targetPath);
  }

  const remappedAnyDoc = remappedPaths.size > 0;
  const mappedActive = state.active ? remappedPaths.get(state.active) : undefined;
  const mappedSecond = state.second ? remappedPaths.get(state.second) : undefined;
  const nextActive = mappedActive
    ?? (!directory && remappedPaths.has(oldPath) && state.second !== oldPath && state.second !== newPath
      ? newPath
      : state.active);
  const nextSecond = mappedSecond ?? state.second;
  const nextExpanded = [
    ...new Set([
      ...state.expanded.map((folder) =>
        matches(folder) && !protectedTargets.has(remap(folder)) ? remap(folder) : folder,
      ),
      ...parentFoldersOf(newPath),
    ]),
  ];
  const nextClosedTabs = state.closedTabs
    .map((closed) => (matches(closed) && !protectedTargets.has(remap(closed)) ? remap(closed) : closed))
    .filter((closed) => !seen.has(closed));

  session.store.setState({
    docs: nextDocs,
    active: nextActive,
    second: nextSecond === nextActive ? null : nextSecond,
    expanded: nextExpanded,
    closedTabs: nextClosedTabs,
  });

  return remappedAnyDoc;
}
