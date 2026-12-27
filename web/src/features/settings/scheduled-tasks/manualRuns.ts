import { useEffect, useLayoutEffect } from "react";
import { create } from "zustand";
import { AWAKE, topics, useRefreshOn } from "../../../lib/dataRefresh";
import { useAsync } from "../../../lib/useAsync";
import { connectionKind, useConnection } from "../../../product/state/connection";
import { listScheduledTasks } from "../api";

// A manual request outlives its task page. Release just that task when the request settles.
export const usePendingRuns = create<ReadonlySet<string>>(() => new Set<string>());

const listTasks = (signal?: AbortSignal) => listScheduledTasks(signal);

/** A wake or reconnect can reveal a missed run, pause or cancellation. Only read, never replay. */
export function useTaskRefresh(reload: () => Promise<void>) {
  useRefreshOn(topics(AWAKE), () => {
    if (!connectionKind(useConnection.getState())) return reload();
  });
  useEffect(() => useConnection.subscribe((next, previous) => {
    if (connectionKind(previous) && !connectionKind(next)) void reload();
  }), [reload]);
}

export function useTaskList() {
  const tasks = useAsync("tasks", listTasks);
  const reload = tasks.reload;
  useTaskRefresh(reload);
  // The list also needs the new status if the person left the detail during the request.
  useLayoutEffect(() => usePendingRuns.subscribe((now, before) => {
    if (now.size < before.size) void reload();
  }), [reload]);
  return tasks;
}
