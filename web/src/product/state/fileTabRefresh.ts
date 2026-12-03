import { useSyncExternalStore } from "react";

/**
 * A person's file action changed the folder a tab is reading. A tab whose path changed reads again, so a deleted
 * file's open tab says it is no longer there instead of keeping the bytes it had.
 */
const versions = new Map<string, number>();
const listeners = new Set<() => void>();

const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};

export function noteFilesChanged(paths: readonly string[]): void {
  let changed = false;
  for (const path of new Set(paths)) {
    if (path === "") continue;
    versions.set(path, (versions.get(path) ?? 0) + 1);
    changed = true;
  }
  if (changed) for (const listener of [...listeners]) listener();
}

/** How many times this path changed under an open tab; a file tab reads again when it changes. */
export function useFileTabRefresh(path: string | null): number {
  return useSyncExternalStore(
    subscribe,
    () => (path === null ? 0 : (versions.get(path) ?? 0)),
    () => 0,
  );
}
