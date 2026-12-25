import { useMemo } from "react";
import type { Thread } from "../../../api/types";
import { useWorkspace } from "../workspace";

/** Keep each consumer's snapshot stable across unrelated projects and non-thread store writes. */
export function useProjectThreads(projects: readonly string[] | string) {
  const select = useMemo(() => {
    const scope = new Set(typeof projects === "string" ? [projects] : projects);
    let source: Record<string, Thread> | undefined;
    let visible: Thread[] = [];
    return ({ threads }: { threads: Record<string, Thread> }) => {
      if (source === threads) return visible;
      source = threads;
      const all = Object.values(threads);
      const next = scope.size ? all.filter((thread) => scope.has(thread.project_id)) : all;
      if (next.length !== visible.length || next.some((thread, i) => thread !== visible[i])) visible = next;
      return visible;
    };
  }, [projects]);
  return useWorkspace(select);
}
