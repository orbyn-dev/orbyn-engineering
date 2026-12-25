import type { CodeSession } from "../../session/codeSession";

function parentFoldersOf(path: string): string[] {
  const parts = path.split("/").filter(Boolean);
  return parts.slice(0, -1).map((_, idx) => parts.slice(0, idx + 1).join("/"));
}

/**
 * Updates open tabs, active/split pointers, expanded folders, closed-tab history,
 * and saved cursor positions when a file or folder is renamed/moved in Explorer.
 * Returns true if any open tab matched and was updated in place.
 */
export function remapRenamedPaths(
  session: CodeSession,
  oldPath: string,
  newPath: string,
  directory: boolean,
): boolean {
  const prefix = oldPath + "/";
  const matches = (candidate: string) =>
    candidate === oldPath || (directory && candidate.startsWith(prefix));
  const remap = (candidate: string) => {
    if (candidate === oldPath) return newPath;
    if (directory && candidate.startsWith(prefix)) return newPath + candidate.slice(oldPath.length);
    return candidate;
  };

  let remappedAnyDoc = false;
  const state = session.store.getState();
  const seen = new Set<string>();
  const nextDocs = [];

  for (const doc of state.docs) {
    const isHit = matches(doc.file.path);
    const targetPath = isHit ? remap(doc.file.path) : doc.file.path;
    if (isHit) remappedAnyDoc = true;
    if (seen.has(targetPath)) continue;
    seen.add(targetPath);
    nextDocs.push(
      isHit
        ? { ...doc, file: { ...doc.file, path: targetPath }, pinned: true }
        : doc,
    );
  }

  for (const [key, point] of [...session.positions.entries()]) {
    if (!matches(key)) continue;
    session.positions.delete(key);
    session.positions.set(remap(key), point);
  }

  const nextActive = state.active && matches(state.active)
    ? remap(state.active)
    : !directory && remappedAnyDoc
      ? newPath
      : state.active;
  const nextSecond = state.second && matches(state.second)
    ? remap(state.second)
    : state.second;
  const nextExpanded = [
    ...new Set([
      ...state.expanded.map((folder) => (matches(folder) ? remap(folder) : folder)),
      ...parentFoldersOf(newPath),
    ]),
  ];
  const nextClosedTabs = state.closedTabs
    .map((closed) => (matches(closed) ? remap(closed) : closed))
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
