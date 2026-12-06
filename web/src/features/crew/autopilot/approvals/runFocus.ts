import { create } from "zustand";

/** A run or project id is service data: one the shared check refuses never reaches the DOM or a route. */
const validRunId = (id: string): boolean => id.length <= 96 && /^[A-Za-z0-9:_-][A-Za-z0-9:_.-]*$/.test(id);

interface RunFocus {
  /** The background run a Review queue item asked the Background tab to open: the tab reads it once, then clears it. */
  id: string | null;
  /** The project that run belongs to, when the asker knows it: the tab opens on that project instead of the first git project. */
  project: string | null;
  /** Asks for one run's page. A run or project id the shared check refuses is ignored. */
  ask(runId: string, project?: string | null): boolean;
  clear(): void;
}

export const useRunFocus = create<RunFocus>((set) => ({
  id: null,
  project: null,
  ask: (runId, project) => {
    if (!validRunId(runId)) return false;
    set({ id: runId, project: project && validRunId(project) ? project : null });
    return true;
  },
  clear: () => set({ id: null, project: null }),
}));
