import { useEffect, useState } from "react";
import { readPreferences } from "../api";
import { useUi } from "../../../product/state/ui";

/** The naming modes whose branch name is written while the thread is created. */
const WAITING_MODES = new Set(["semantic", "custom"]);

/** The draft project's effective naming mode; null until it is known, and null when it cannot be read. */
function useBranchNamingMode(projectId: string | null) {
  const revision = useUi((state) => state.preferencesRevision);
  const [loaded, setLoaded] = useState<{ scope: string | null; mode: string | null } | null>(null);
  useEffect(() => {
    const controller = new AbortController();
    setLoaded(null);
    readPreferences(projectId, controller.signal)
      .then((views) => {
        if (controller.signal.aborted) return;
        const value = views.find((view) => view.key === "branch_naming_mode")?.value;
        setLoaded({ scope: projectId, mode: typeof value === "string" ? value : null });
      })
      .catch(() => {
        if (!controller.signal.aborted) setLoaded({ scope: projectId, mode: null });
      });
    return () => controller.abort();
  }, [projectId, revision]);
  return loaded?.scope === projectId ? loaded.mode : null;
}

/** True while a launch into a new worktree has to wait for the service to name its branch. */
export function useNamingWait(projectId: string | null, active: boolean) {
  const mode = useBranchNamingMode(projectId);
  return active && mode !== null && WAITING_MODES.has(mode);
}

/** The quiet line under the draft composer while a new worktree's branch is named. */
export function NamingBranch() {
  return <p className="draft-naming" role="status">Naming the branch…</p>;
}
