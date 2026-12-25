import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ApiFailure } from "../../../../api/client";
import type { FlowTaskRow } from "../../../../generated/FlowTaskRow";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { flowApi, type TaskQuery } from "./api";

/** How often the open list and task read again while the window is shown (reads only). */
export const FLOW_REFRESH_MS = 30_000;

export const useFlowCrews = () => useAsync("flow-crews", (signal) => flowApi.crews(signal));

export const useFlowTask = (id: string, enabled = true) => useAsync(`flow-task:${id}`, (signal) => flowApi.task(id, signal), { enabled });

/** One work task's Run page read. A 404 means this service has no run read; the page keeps its Flow-based records. */
export const useRunPage = (id: string, enabled = true) => useAsync(`flow-run:${id}`, (signal) => flowApi.run(id, signal), { enabled });

/** One task's checks, the artifacts they named and the change they read. A 404 means this service has no artifacts read. */
export const useTaskArtifacts = (id: string, enabled = true) => useAsync(`flow-artifacts:${id}`, (signal) => flowApi.artifacts(id, signal), { enabled });

/** Reads again on a timer while the window is shown. Nothing is written. */
export function useRefresh(reload: () => Promise<void>, paused: boolean) {
  useEffect(() => {
    if (paused) return;
    const timer = setInterval(() => {
      if (document.visibilityState !== "hidden") void reload();
    }, FLOW_REFRESH_MS);
    return () => clearInterval(timer);
  }, [reload, paused]);
}

const keyOf = (query: Omit<TaskQuery, "offset">) => `${query.crew}|${query.filter}|${query.q}|${query.engine ?? ""}`;

/**
 * One crew's tasks for a filter, a search and an engine: the first page, and the pages "Show more" added. The extra pages
 * belong to the query they were read for and are dropped when it changes or when the first page is read again.
 */
export function useFlowTasks(query: Omit<TaskQuery, "offset">) {
  const key = keyOf(query);
  const first = useAsync(`flow-tasks:${key}`, (signal) => flowApi.tasks({ ...query, offset: 0 }, signal));
  const [more, setMore] = useState<{ key: string; of: unknown; rows: FlowTaskRow[]; next: number | null } | null>(null);
  const [busyFor, setBusyFor] = useState<{ key: string; of: unknown } | null>(null);
  // A second click while a page is on its way sends nothing: state is read after the next render, a ref at once.
  const inFlight = useRef<{ key: string; of: unknown; controller: AbortController } | null>(null);
  const [failureFor, setFailureFor] = useState<{ key: string; of: unknown; error: ApiFailure } | null>(null);
  const page = first.data;
  const mine = more && more.key === key && more.of === page ? more : null;
  const busy = busyFor !== null && busyFor.key === key && busyFor.of === page;
  const failure = failureFor && failureFor.key === key && failureFor.of === page ? failureFor.error : null;
  const next = mine ? mine.next : (page?.next_offset ?? null);
  const rows = useMemo(
    () => [...(page?.tasks ?? []), ...(mine?.rows ?? [])],
    [page?.tasks, mine?.rows],
  );

  useEffect(() => {
    const active = inFlight.current;
    if (active && (active.key !== key || active.of !== page)) {
      active.controller.abort();
      inFlight.current = null;
    }
    setBusyFor((current) => (current && (current.key !== key || current.of !== page) ? null : current));
  }, [key, page]);

  useEffect(() => () => {
    inFlight.current?.controller.abort();
    inFlight.current = null;
  }, []);

  const showMore = useCallback(async () => {
    if (!page || next === null) return;
    if (inFlight.current && inFlight.current.key === key && inFlight.current.of === page) return;
    inFlight.current?.controller.abort();
    const controller = new AbortController();
    const token = { key, of: page, controller };
    inFlight.current = token;
    setBusyFor({ key, of: page });
    setFailureFor(null);
    try {
      const read = await flowApi.tasks({ ...query, offset: next }, controller.signal);
      if (inFlight.current !== token || controller.signal.aborted) return;
      setMore((now) => ({ key, of: page, rows: [...(now && now.key === key && now.of === page ? now.rows : []), ...read.tasks], next: read.next_offset ?? null }));
    } catch (error) {
      if (inFlight.current !== token || controller.signal.aborted) return;
      setFailureFor({ key, of: page, error: toFailure(error) });
    } finally {
      if (inFlight.current === token) {
        inFlight.current = null;
        setBusyFor((current) => (current && current.key === key && current.of === page ? null : current));
      }
    }
    // `query` is rebuilt every render; its parts are in `key`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [page, next, key]);

  return { first, rows, next, showMore, busy, failure };
}
