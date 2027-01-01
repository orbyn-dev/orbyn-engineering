import { useEffect } from "react";
import { useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { stepWatchApi } from "./api";

const updates = new Set<() => void>();
export function refreshStepWatches() {
  for (const update of updates) update();
}

export type StepWatchRepoScope = string | { repoId: string; wireRepoId?: string | null };

/** Read the local projection. Only the service contacts the forge. */
export function useStepWatches(project: string, thread?: string, repos: StepWatchRepoScope[] = []) {
  const remote = useConnection((state) => state.remote);
  const enabled = !remote && !!project && (!thread || repos.length > 0);
  const read = useAsync(JSON.stringify(["step-watches", project, thread, repos]), async (signal) => {
    if (!thread) return stepWatchApi.project(project, signal);
    const results = await Promise.all(repos.map((entry) =>
      typeof entry === "string"
        ? stepWatchApi.thread(thread, project, entry, signal)
        : stepWatchApi.thread(thread, project, entry.repoId, signal, entry.wireRepoId)));
    return results.flat();
  }, { enabled });
  const { reload } = read;
  useEffect(() => {
    if (!enabled) return;
    const update = () => {
      if (typeof document !== "undefined" && (document.hidden || document.querySelector(".main-view[hidden]"))) return;
      void reload();
    };
    updates.add(update);
    const timer = window.setInterval(update, 30_000);
    document.addEventListener("visibilitychange", update);
    window.addEventListener("online", update);
    return () => {
      updates.delete(update);
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", update);
      window.removeEventListener("online", update);
    };
  }, [enabled, reload]);
  return read;
}
