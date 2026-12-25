import { useCallback, useEffect, useRef } from "react";
import { create } from "zustand";
import type { ApiFailure } from "../../../../api/client";
import { isAbortError, toFailure } from "../../../../lib/useAsync";

interface Snapshot<T> {
  data: T | null;
  error: ApiFailure | null;
  lastUpdatedAt: number | null;
  refreshing: boolean;
}

interface Owner {
  users: number;
  refresh(invalidate?: boolean): void;
  stop(): void;
}

/** One request and one set of event listeners per mounted thread and resource.
 * Replies never survive a thread switch. A change during a read queues one
 * replacement read instead of publishing the obsolete reply or racing it. */
export function createThreadRead<T>(
  load: (id: string, signal: AbortSignal, fresh: boolean, scope: string) => Promise<T>,
  watch: (id: string, invalidate: () => void, refresh: () => void) => () => void,
) {
  const blank: Snapshot<T> = { data: null, error: null, lastUpdatedAt: null, refreshing: false };
  const useReads = create<ReadonlyMap<string, Snapshot<T>>>(() => new Map());
  const owners = new Map<string, Owner>();

  function start(id: string, key: string, scope: string): Owner {
    const abort = new AbortController();
    let current = blank;
    let queued = false;
    const publish = (state: Snapshot<T>) => {
      current = state;
      useReads.setState((reads) => new Map(reads).set(key, state), true);
    };
    async function refresh(fresh = false) {
      if (abort.signal.aborted) return;
      if (current.refreshing) {
        queued ||= fresh;
        return;
      }
      publish({ ...current, refreshing: true });
      do {
        queued = false;
        let next: Snapshot<T>;
        try {
          const data = await load(id, abort.signal, fresh, scope);
          next = { data, error: null, lastUpdatedAt: Date.now(), refreshing: false };
        } catch (error) {
          next = { ...current, error: isAbortError(error) ? null : toFailure(error), refreshing: false };
        }
        if (abort.signal.aborted) return;
        if (!queued) {
          publish(next);
          return;
        }
        fresh = true;
      } while (queued);
    }
    const unwatch = watch(id, () => void refresh(true), () => void refresh());
    return {
      users: 0,
      refresh,
      stop() {
        if (abort.signal.aborted) return;
        abort.abort();
        unwatch();
        owners.delete(key);
        useReads.setState((reads) => {
          const next = new Map(reads);
          next.delete(key);
          return next;
        }, true);
      },
    };
  }

  return function useThreadRead(id: string, scope = "", token?: string | number) {
    const key = JSON.stringify([id, scope]);
    const state = useReads((reads) => reads.get(key) ?? blank);
    const previous = useRef({ key, token });
    useEffect(() => {
      if (!id) return;
      const owner = owners.get(key) ?? start(id, key, scope);
      owners.set(key, owner);
      owner.users++;
      if (owner.users === 1) owner.refresh();
      return () => {
        if (--owner.users !== 0) return;
        // Strict Mode re-subscribes in the same turn. Keep only pending work
        // until then, and discard completed views immediately.
        if (useReads.getState().get(key)?.refreshing) {
          queueMicrotask(() => { if (!owner.users) owner.stop(); });
        } else owner.stop();
      };
    }, [id, key, scope]);
    useEffect(() => {
      if (previous.current.key === key && previous.current.token !== token) owners.get(key)?.refresh(true);
      previous.current = { key, token };
    }, [key, token]);
    const refresh = useCallback(() => owners.get(key)?.refresh(), [key]);
    return { ...state, refresh };
  };
}
