import { useLayoutEffect } from "react";
import { create } from "zustand";
import { useAsync } from "../../../lib/useAsync";
import { listScheduledTasks } from "../api";

// A manual request outlives its task page. Release just that task when the request settles.
export const usePendingRuns = create<ReadonlySet<string>>(() => new Set<string>());

const listTasks = (signal?: AbortSignal) => listScheduledTasks(signal);

export function useTaskList() {
  const tasks = useAsync("tasks", listTasks);
  const reload = tasks.reload;
  // The list also needs the new status if the person left the detail during the request.
  useLayoutEffect(() => usePendingRuns.subscribe((now, before) => {
    if (now.size < before.size) void reload();
  }), [reload]);
  return tasks;
}
