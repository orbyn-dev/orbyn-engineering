import type { PluginsOverview } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { SNAP_SHOT_ID } from "./pluginsStoreHelpers";

interface SnapshotSyncStore {
  overview: PluginsOverview | null;
  savingIds: Record<string, boolean>;
  togglePlugin(id: string, enabled: boolean): Promise<unknown>;
}

/**
 * Keeps the `snap_shot` built-in plugin toggle and `useUi.snapshotEnabled` unified two-way,
 * queuing any user toggle made while overview is loading or a save is in flight so it wins once settled.
 */
export function createSnapshotPrefSync(getStore: () => SnapshotSyncStore) {
  let syncing = false;
  let pending: boolean | null = null;

  const setPref = (enabled: boolean): void => {
    if (useUi.getState().snapshotEnabled === enabled) return;
    syncing = true;
    try {
      useUi.getState().setPrefs({ snapshotEnabled: enabled });
    } finally {
      syncing = false;
    }
  };

  const flushPending = (overview: PluginsOverview | null): boolean => {
    if (pending === null) return false;
    const desired = pending;
    pending = null;
    setPref(desired);
    const current = overview?.plugins.find((plugin) => plugin.id === SNAP_SHOT_ID);
    if (current && current.enabled !== desired) {
      void getStore().togglePlugin(SNAP_SHOT_ID, desired);
    }
    return true;
  };

  useUi.subscribe((state, prev) => {
    if (syncing || state.snapshotEnabled === prev.snapshotEnabled) return;
    const store = getStore();
    if (!store.overview || store.savingIds[SNAP_SHOT_ID]) {
      pending = state.snapshotEnabled;
      return;
    }
    pending = null;
    const current = store.overview.plugins.find((plugin) => plugin.id === SNAP_SHOT_ID);
    if (current && current.enabled !== state.snapshotEnabled) {
      void store.togglePlugin(SNAP_SHOT_ID, state.snapshotEnabled);
    }
  });

  return {
    onOverviewLoaded(overview: PluginsOverview): void {
      if (flushPending(overview)) return;
      const snapShot = overview.plugins.find((plugin) => plugin.id === SNAP_SHOT_ID);
      if (snapShot) setPref(snapShot.enabled);
    },
    onToggleStarted(enabled: boolean): void {
      pending = null;
      setPref(enabled);
    },
    onToggleSettled(overview: PluginsOverview | null, resolvedEnabled: boolean): void {
      if (!flushPending(overview)) setPref(resolvedEnabled);
    },
    reset(): void {
      pending = null;
    },
  };
}
