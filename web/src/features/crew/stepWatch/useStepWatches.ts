import { useEffect } from "react";
import { useAsync } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { stepWatchApi } from "./api";

const updates = new Set<() => void>();
export function refreshStepWatches() {
  for (const update of updates) update();
}

/** Read the local projection. Only the service contacts the forge. */
export function useStepWatches(project: string, thread?: string, repos: string[] = []) {
  const remote = useConnection((state) => state.remote);
  const enabled = !remote && !!project && (!thread || repos.length > 0);
  const read = useAsync(JSON.stringify(["step-watches", project, thread, repos]), async (signal) => {
    if (!thread) return stepWatchApi.project(project, signal);
    const results = await Promise.all(repos.map((repo) => stepWatchApi.thread(thread, project, repo, signal)));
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
