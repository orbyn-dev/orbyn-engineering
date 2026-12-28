import { useEffect, useLayoutEffect } from "react";
import { create } from "zustand";
import { AWAKE, topics, useRefreshOn } from "../../lib/dataRefresh";
import { connectionKind, useConnection } from "../state/connection";

type Action = "run" | "toggle";
export const useTaskActions = create<ReadonlyMap<string, Action>>(() => new Map<string, Action>());

/** Settings and thread details can both submit the same task, even across navigation. */
export async function submitTaskAction(id: string, action: Action, write: () => Promise<void>) {
  if (connectionKind(useConnection.getState()) || useTaskActions.getState().has(id)) return;
  useTaskActions.setState((pending) => new Map(pending).set(id, action), true);
  try {
    await write();
  } finally {
    useTaskActions.setState((pending) => {
      const next = new Map(pending);
      next.delete(id);
      return next;
    }, true);
  }
}

/** A wake or reconnect can reveal a missed run, pause or cancellation. Only read, never replay. */
export function useTaskRefresh(reload: () => Promise<void>) {
  useRefreshOn(topics(AWAKE), () => {
    if (!connectionKind(useConnection.getState())) return reload();
  });
  useEffect(() => useConnection.subscribe((next, previous) => {
    if (connectionKind(previous) && !connectionKind(next)) void reload();
  }), [reload]);
}

/** Refresh the currently mounted list, even if the original writer has unmounted. */
export function useTaskListRefresh(reload: () => Promise<void>, includes?: (id: string) => boolean) {
  useTaskRefresh(reload);
  useLayoutEffect(() => useTaskActions.subscribe((now, before) => {
    if (now.size >= before.size || connectionKind(useConnection.getState())) return;
    for (const id of before.keys()) {
      if (!now.has(id) && (!includes || includes(id))) {
        void reload();
        break;
      }
    }
  }), [reload, includes]);
}
