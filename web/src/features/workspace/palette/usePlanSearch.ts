import { useMemo } from "react";
import type { Thread } from "../../../api/types";
import { AWAKE } from "../../../lib/dataRefresh";
import { useAsync } from "../../../lib/useAsync";
import { useConnectionKind } from "../../../product/state/connection";
import { useRoute } from "../../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { projectSessionPlans } from "../api";

function available(thread: Thread | undefined): thread is Thread {
  return !!thread && !thread.project_removed && !thread.scratch && !thread.lifecycle?.archived_at;
}

/** Only the open thread establishes a project. Never query every recent project or fetch plan bodies. */
export function usePlanSearch(enabled: boolean) {
  const route = useRoute();
  const projects = useVisibleProjects();
  const threads = useWorkspace((state) => state.threads);
  const failed = useWorkspace((state) => !!state.projects.error);
  const offline = useConnectionKind();
  const active = route.name === "thread" ? threads[route.id] : undefined;
  const project = enabled && !offline && !failed && available(active)
    ? projects?.find((item) => item.id === active.project_id && item.trusted)
    : undefined;
  const catalog = useWorkspace((state) => project ? state.threadIds[project.id] : undefined);
  const scope = project && active && catalog?.data?.includes(active.id) && !catalog.error && !catalog.loading ? project.id : null;
  const read = useAsync(JSON.stringify(["palette-plans", scope]), async (signal) => ({
    scope, plans: scope ? await projectSessionPlans(scope, signal) : [],
  }), {
    enabled: !!scope, fresh: true,
    refreshOn: (topic) => topic === AWAKE || topic.startsWith("session-plan:"),
  });
  const rows = useMemo(() => {
    if (!scope || !project || read.data?.scope !== scope) return [];
    const ids = new Set(catalog?.data);
    return read.data.plans.flatMap((plan) => {
      const thread = threads[plan.thread_id];
      if (!available(thread) || !ids.has(thread.id) || thread.project_id !== scope || thread.lifecycle?.parent_thread_id) return [];
      return [{ plan, thread, project: project.name }];
    });
  }, [scope, project, read.data, catalog, threads]);
  return { rows, loading: !!scope && read.status === "loading", failed: !!scope && read.status === "error", retry: read.reload };
}
