import { useCallback, useEffect } from "react";
import { create } from "zustand";
import type { ApiFailure } from "../../../api/client";
import { toFailure } from "../../../lib/useAsync";
import { issuesApi, useApiVersion } from "../api";
import type { IssueTarget, IssueWatch } from "../contract";
import { refKey } from "./model";

interface Entry {
  watches: IssueWatch[];
  readFrom: number;
  error: ApiFailure | null;
}

interface WatchesStore {
  byThread: Record<string, Entry>;
}

const EMPTY: IssueWatch[] = [];
const useWatches = create<WatchesStore>(() => ({ byThread: {} }));
const inflight = new Map<string, Promise<void>>();
const reads = new Map<string, number>();

export function resetIssueWatches(): void {
  inflight.clear();
  reads.clear();
  useWatches.setState({ byThread: {} });
}

export function loadIssueWatches(threadId: string, version: number, force = false): Promise<void> {
  const key = `${version}:${threadId}`;
  if (!force) {
    const existing = inflight.get(key);
    if (existing) return existing;
  }
  const id = (reads.get(key) ?? 0) + 1;
  reads.set(key, id);
  const done = issuesApi().listIssueWatches(threadId).then(
    (watches) => {
      if (reads.get(key) !== id) return;
      useWatches.setState((state) => ({
        byThread: { ...state.byThread, [threadId]: { watches, readFrom: version, error: null } },
      }));
    },
    (failure: unknown) => {
      if (reads.get(key) !== id) throw failure;
      const apiFailure = toFailure(failure);
      useWatches.setState((state) => {
        const previous = state.byThread[threadId];
        return {
          byThread: {
            ...state.byThread,
            [threadId]: {
              watches: previous?.readFrom === version ? previous.watches : EMPTY,
              readFrom: version,
              error: apiFailure,
            },
          },
        };
      });
      throw failure;
    },
  ).finally(() => {
    if (inflight.get(key) === done) inflight.delete(key);
  });
  inflight.set(key, done);
  return done;
}

/** A thread's active issue watches, with optimistic watch/unwatch toggle. */
export function useThreadIssueWatches(threadId: string): {
  watches: IssueWatch[];
  error: ApiFailure | null;
  isWatching(issue: IssueTarget): boolean;
  setWatching(issue: IssueTarget, next: boolean): Promise<void>;
  reload(): Promise<void>;
} {
  const version = useApiVersion();
  const entry = useWatches((state) => state.byThread[threadId]);
  useEffect(() => {
    if (!entry || entry.readFrom !== version) void loadIssueWatches(threadId, version).catch(() => undefined);
  }, [threadId, version, entry]);

  const watches = entry?.readFrom === version ? entry.watches : EMPTY;
  const error = entry?.readFrom === version ? entry.error : null;
  const isWatching = useCallback(
    (issue: IssueTarget) => {
      const target = refKey(issue);
      return watches.some((watch) => refKey(watch) === target);
    },
    [watches],
  );

  const setWatching = useCallback(
    async (issue: IssueTarget, next: boolean) => {
      const target = refKey(issue);
      let previousWatch: IssueWatch | undefined;
      useWatches.setState((state) => {
        const prev = state.byThread[threadId];
        const current = prev?.readFrom === version ? prev.watches : [];
        previousWatch = current.find((watch) => refKey(watch) === target);
        const updated = next
          ? previousWatch
            ? current
            : [
                ...current,
                {
                  thread_id: threadId,
                  tracker: issue.tracker,
                  scope: issue.scope,
                  key: issue.key,
                  last_state: null,
                  last_comment_count: 0,
                  last_checked_at: null,
                  failures: 0,
                  comment_wakes: 0,
                  created_at: new Date().toISOString(),
                },
              ]
          : current.filter((watch) => refKey(watch) !== target);
        return {
          byThread: { ...state.byThread, [threadId]: { watches: updated, readFrom: version, error: null } },
        };
      });
      try {
        if (next) await issuesApi().watchIssue(threadId, issue);
        else await issuesApi().unwatchIssue(threadId, issue);
      } catch (failure) {
        useWatches.setState((state) => {
          const latest = state.byThread[threadId];
          if (latest && latest.readFrom !== version) return state;
          const base = latest ? latest.watches : [];
          const rolled = next
            ? previousWatch
              ? base
              : base.filter((watch) => refKey(watch) !== target)
            : previousWatch && !base.some((watch) => refKey(watch) === target)
              ? [...base, previousWatch]
              : base;
          return {
            byThread: { ...state.byThread, [threadId]: { watches: rolled, readFrom: version, error: latest?.error ?? null } },
          };
        });
        throw failure;
      }
    },
    [threadId, version],
  );

  const reload = useCallback(() => loadIssueWatches(threadId, version, true), [threadId, version]);
  return { watches, error, isWatching, setWatching, reload };
}
