import { create } from "zustand";
import { importHistorySession } from "./api";
import type { HistorySession } from "../../generated/HistorySession";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";

/**
 * The welcome history import as a task that outlives the step's component. The step can be
 * unmounted (Back) and mounted again (Continue) over the same scan; it then observes the one
 * running task instead of starting a second, so each session is imported exactly once and the
 * progress carries on. Run in background closes the welcome and the loop keeps running here.
 */
export interface ImportTask {
  /** Identifies the scan these sessions came from; a re-entry with the same sessions reuses the task. */
  key: string;
  total: number;
  done: number;
  failed: number;
  /** Set once the loop over every session has settled. */
  complete: boolean;
}

/** The scan's identity: the sessions it would import, in order. Re-entering the step gives the same key. */
const keyFor = (sessions: readonly HistorySession[]): string => sessions.map((session) => `${session.engine}:${session.session_id}`).join("\n");

const useStore = create<{ task: ImportTask | null }>(() => ({ task: null }));

const update = (patch: Partial<ImportTask>) => {
  const task = useStore.getState().task;
  if (task) useStore.setState({ task: { ...task, ...patch } });
};

/**
 * Begin importing this scan's sessions, or do nothing when the same scan is already running or
 * finished. Safe to call on every mount of the step; the loop runs exactly once per scan.
 */
export function startHistoryImport(sessions: readonly HistorySession[]): void {
  // Nothing to start, and never replace a running task with an empty one: a step that remounts with no
  // sessions (a new wizard whose scan found none) must observe the existing task, not stop it at 0 of 0.
  if (sessions.length === 0) return;
  const key = keyFor(sessions);
  if (useStore.getState().task?.key === key) return;
  useStore.setState({ task: { key, total: sessions.length, done: 0, failed: 0, complete: false } });
  void (async () => {
    let ok = 0;
    let bad = 0;
    for (const session of sessions) {
      try {
        await importHistorySession(session.engine, session.session_id);
        ok += 1;
      } catch {
        bad += 1;
      }
      // A stale call from an older scan must not overwrite the current task.
      if (useStore.getState().task?.key !== key) return;
      update({ done: ok, failed: bad });
    }
    if (useStore.getState().task?.key !== key) return;
    update({ complete: true });
    // Only an import with nothing left behind finishes the step; a failure leaves it open to reopen.
    if (bad === 0) useUi.getState().setPrefs({ welcomeHistoryDone: true });
    await useWorkspace.getState().refreshAll();
  })();
}

/** The running or finished import task, or `null` when none has started. */
export const useHistoryImport = (): ImportTask | null => useStore((state) => state.task);

/** Whether an import task has already started for this wizard, read outside React. */
export const hasHistoryImportTask = (): boolean => useStore.getState().task !== null;

/** Drops the task so each test starts with no import running. Test-only. */
export const resetHistoryImportForTests = (): void => useStore.setState({ task: null }, true);

/**
 * Drops a finished import that left sessions behind, so a welcome opened again rescans and offers those
 * sessions afresh; the ones that did import carry a thread and drop out of the scan. A running or fully
 * done task stays. Returns whether a task was dropped.
 */
export const dropFailedImport = (): boolean => {
  const task = useStore.getState().task;
  if (!task || !task.complete || task.failed === 0) return false;
  useStore.setState({ task: null });
  return true;
};
