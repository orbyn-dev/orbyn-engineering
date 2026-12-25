import type { ApiFailure } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { sameData } from "../workspaceThreadMerge";

export interface Loadable<T> {
  data: T | null;
  error: ApiFailure | null;
  loading: boolean;
}

export const idle = <T>(): Loadable<T> => ({ data: null, error: null, loading: false });

export function nextLoadable<T>(previous: Loadable<T>, data: T): Loadable<T> | null {
  if (previous.data !== null && sameData(previous.data, data)) {
    return previous.error || previous.loading ? { data: previous.data, error: null, loading: false } : null;
  }
  return { data, error: null, loading: false };
}

export function applyPutThread<
  S extends { threads: Record<string, Thread>; threadIds: Record<string, Loadable<string[]>> },
>(state: S, thread: Thread): S | { threads: Record<string, Thread>; threadIds: Record<string, Loadable<string[]>> } {
  const existing = state.threads[thread.id];
  const known = state.threadIds[thread.project_id];
  const ids = known?.data ?? [];
  const sameThread = existing !== undefined && sameData(existing, thread);
  const hasId = ids.includes(thread.id);
  if (sameThread && hasId) return state;
  const target = known ?? idle<string[]>();
  return {
    threads: sameThread ? state.threads : { ...state.threads, [thread.id]: thread },
    threadIds: hasId
      ? state.threadIds
      : { ...state.threadIds, [thread.project_id]: { ...target, data: [thread.id, ...ids] } },
  };
}
