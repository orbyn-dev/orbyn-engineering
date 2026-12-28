import { useMemo, useSyncExternalStore } from "react";

interface Checkout {
  projectId: string;
  cwd: string;
  repoId?: string;
  /** Raw task-folder child name, never the sanitized repository label. */
  repoFolder?: string;
}

function fileKey(path: string, checkout: Checkout) {
  const folder = checkout.repoFolder ? `/${checkout.repoFolder}` : "";
  const cwd = checkout.cwd.replaceAll("\\", "/").replace(/\/+$/, "");
  return JSON.stringify([checkout.projectId, checkout.repoId ?? checkout.projectId, `${cwd}${folder}/${path}`]);
}

// Only mounted tabs retain a subscription. Editing many files in Code must not
// leave a permanent entry per path or reload namesakes in other checkouts.
const listeners = new Set<(path: string, key?: string) => void>();

export function noteFilesChanged(paths: readonly string[], checkout?: Checkout): void {
  if (!listeners.size) return;
  for (const path of new Set(paths)) {
    if (!path) continue;
    const key = checkout && fileKey(path, checkout);
    for (const listener of listeners) listener(path, key);
  }
}

export function useFileTabRefresh(path: string | null, checkout?: Checkout): number {
  const key = path && checkout ? fileKey(path, checkout) : undefined;
  const tab = useMemo(() => {
    let version = 0;
    return {
      subscribe(notify: () => void) {
        const listener = (changed: string, savedKey?: string) => {
          if (savedKey === undefined ? changed === path : savedKey === key) {
            version++;
            notify();
          }
        };
        listeners.add(listener);
        return () => { listeners.delete(listener); };
      },
      snapshot: () => version,
    };
  }, [path, key]);
  return useSyncExternalStore(tab.subscribe, tab.snapshot, () => 0);
}
