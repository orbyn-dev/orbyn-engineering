import { useEffect, useState } from "react";
import { readPreferences } from "./api";
import type { Project } from "../../api/types";
import { toFailure } from "../../lib/useAsync";

/** Defaults belong to the selected physical checkout; explicit draft picks win. */
export function useDraftCheckout(project: Pick<Project, "id" | "is_git"> | null, reused: string | null, currentCheckout = false) {
  const [attempt, setAttempt] = useState(0);
  const scope = project?.id ?? null;
  const git = project?.is_git === true;
  const [picked, setPicked] = useState<{ scope: string | null; value: string | null } | null>(null);
  const [loaded, setLoaded] = useState<{ scope: string; value: string | null; error: string | null } | null>(null);
  useEffect(() => {
    if (reused !== null) setPicked({ scope, value: reused });
  }, [reused, scope]);
  // Asked for the project's own checkout: an explicit pick of it, which the device default does not override.
  useEffect(() => {
    if (currentCheckout) setPicked({ scope, value: null });
  }, [currentCheckout, scope]);
  useEffect(() => {
    if (!scope || !git) return;
    const controller = new AbortController();
    // A device setting: a project never overrides where new threads start.
    readPreferences(null, controller.signal)
      .then((views) => {
        if (controller.signal.aborted) return;
        const value = views.find((view) => view.key === "default_thread_env_mode")?.value;
        if (value !== "local" && value !== "worktree") throw new Error("The checkout default is unavailable.");
        setLoaded({ scope, value: value === "worktree" ? "" : null, error: null });
      })
      .catch((error: unknown) => {
        if (!controller.signal.aborted) setLoaded({ scope, value: null, error: toFailure(error).message });
      });
    return () => controller.abort();
  }, [scope, git, attempt]);
  const explicit = picked?.scope === scope;
  const current = loaded?.scope === scope ? loaded : null;
  const worktree = !git ? null : explicit ? picked.value : reused ?? current?.value ?? null;
  return {
    worktree,
    reload: () => { setLoaded(null); setAttempt((value) => value + 1); },
    setWorktree: (value: string | null) => setPicked({ scope, value }),
    loading: git && !explicit && reused === null && current === null,
    error: git && !explicit && reused === null ? current?.error ?? null : null,
  };
}
