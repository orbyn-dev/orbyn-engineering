import { useEffect, useRef, useState } from "react";
import type { ApiFailure } from "../../../../api/client";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { escapeApi } from "./api";
import type { EscapeLog } from "../../../../generated/EscapeLog";
import type { EscapeRow } from "../../../../generated/EscapeRow";
import type { EscapeState } from "../../../../generated/EscapeState";

/** One project's escape log, optionally of one state. A read, never a write; a retry reads again. */
export const useEscapeLog = (project: string, state?: EscapeState) =>
  useAsync(`crew-escapes:${project}:${state ?? "all"}`, (signal) => escapeApi.log(project, state, signal));

export interface LoadMoreResult {
  firstAddedId: string | null;
  failed: boolean;
  cancelled?: boolean;
}

/** One project's escape log with offset paging for older entries, preserving project and optional state filter. */
export function useEscapeLogPages(project: string, state?: EscapeState) {
  const read = useEscapeLog(project, state);
  const base = read.status === "ready" ? read.data : null;
  const [paged, setPaged] = useState<{ base: EscapeLog; rows: EscapeRow[]; total: number; nextOffset: number; exhausted: boolean } | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  const [moreError, setMoreError] = useState<ApiFailure | null>(null);
  const abortRef = useRef<AbortController | null>(null);

  useEffect(() => {
    abortRef.current?.abort();
    abortRef.current = null;
    setLoadingMore(false);
    setMoreError(null);
    setPaged(null);
    return () => {
      abortRef.current?.abort();
    };
  }, [project, state, base]);

  const active = base && paged?.base === base ? paged : null;
  const rows = active ? active.rows : (base?.rows ?? []);
  const total = active ? active.total : (base?.total ?? 0);
  const nextOffset = active ? active.nextOffset : (base?.rows.length ?? 0);
  const exhausted = active?.exhausted ?? false;
  const hasMore = Boolean(base && !exhausted && rows.length < total && nextOffset < total && nextOffset > 0);

  const loadMore = async (): Promise<LoadMoreResult> => {
    if (!base || loadingMore || !hasMore) return { firstAddedId: null, failed: false, cancelled: true };
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    setLoadingMore(true);
    setMoreError(null);
    const offset = nextOffset;
    try {
      const page = await escapeApi.log(project, state, controller.signal, { offset });
      if (controller.signal.aborted) return { firstAddedId: null, failed: false, cancelled: true };
      const seen = new Set(rows.map((one) => one.id));
      const added = page.rows.filter((one) => !seen.has(one.id));
      setPaged({
        base,
        rows: [...rows, ...added],
        total: page.total,
        nextOffset: offset + page.rows.length,
        exhausted: page.rows.length === 0,
      });
      setLoadingMore(false);
      return { firstAddedId: added[0]?.id ?? null, failed: false };
    } catch (error: unknown) {
      if (controller.signal.aborted) return { firstAddedId: null, failed: false, cancelled: true };
      setMoreError(toFailure(error));
      setLoadingMore(false);
      return { firstAddedId: null, failed: true };
    }
  };

  return { read, rows, total, hasMore, loadingMore, moreError, loadMore };
}

/** What Crew's scan found and nobody has decided. */
export const usePossible = (project: string) => useAsync(`crew-escapes-possible:${project}`, (signal) => escapeApi.possible(project, signal));

/** One project's escape report for one window. The key holds both, so a new window drops the old figures and never shows them against it. */
export const useEscapeReport = (project: string, days: number) => useAsync(`crew-escapes-report:${project}:${days}`, (signal) => escapeApi.report(project, days, signal));

/** One escape and its trail. */
export const useEscapeDetail = (id: string) => useAsync(`crew-escape:${id}`, (signal) => escapeApi.detail(id, signal));

/** The constants the log reads, as stored on this device. No project: one document for the whole device. */
export const useEscapeThresholds = () => useAsync(`crew-escapes-thresholds`, (signal) => escapeApi.thresholds(signal));

/** One area's per-engine counts, for the Route card. A read, never a write; a retry reads again. */
export const useAreaCounts = (project: string, area: string) =>
  useAsync(`crew-escape-counts:${project}:${area}`, (signal) => escapeApi.counts(project, area, signal));
