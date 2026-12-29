import { useEffect, useRef, useState } from "react";
import type { ApiFailure } from "../../../../api/client";
import { toFailure, useAsync, type AsyncState } from "../../../../lib/useAsync";
import { escapeApi } from "./api";
import type { EscapeLog } from "../../../../generated/EscapeLog";
import type { EscapeRow } from "../../../../generated/EscapeRow";
import type { EscapeState } from "../../../../generated/EscapeState";

export type EscapeReturnView = "log" | "possible";
export type EscapeReturnTarget = { id: string; index: number };
export interface EscapePageSnapshot { base: EscapeLog; rows: EscapeRow[]; total: number; nextOffset: number; exhausted: boolean }
interface EscapeReturnSnapshot extends EscapePageSnapshot {
  token: string;
  href: string;
  view: EscapeReturnView;
  project: string;
  state?: EscapeState;
  lastOpenedId: string;
  lastOpenedIndex: number;
}

const RETURN_STATE_KEY = "orbynEscapeReturn";
const returnSnapshots = new Map<string, EscapeReturnSnapshot>();

function currentReturnToken(): string | undefined {
  const state = window.history.state;
  const raw = state && typeof state === "object" ? (state as Record<string, unknown>)[RETURN_STATE_KEY] : undefined;
  return typeof raw === "string" ? raw : undefined;
}

function appendUniqueRows(existing: readonly EscapeRow[], incoming: readonly EscapeRow[]): { rows: EscapeRow[]; added: EscapeRow[] } {
  const seen = new Set(existing.map((one) => one.id));
  const added = incoming.filter((one) => !seen.has(one.id));
  return { rows: [...existing, ...added], added };
}

/** Stamps the active history entry and caches loaded pages so Back restores reading depth and row focus. */
export function rememberEscapeOpen(input: { view: EscapeReturnView; project: string; state?: EscapeState; lastOpenedId: string; snapshot: EscapePageSnapshot }) {
  const token =
    typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function"
      ? Array.from(crypto.getRandomValues(new Uint32Array(4))).join("-")
      : `${Date.now()}-${Math.random().toString(36).slice(2)}`;
  const lastOpenedIndex = Math.max(0, input.snapshot.rows.findIndex((one) => one.id === input.lastOpenedId));
  const currentState = window.history.state && typeof window.history.state === "object" ? (window.history.state as Record<string, unknown>) : {};
  try { window.history.replaceState({ ...currentState, [RETURN_STATE_KEY]: token }, "", window.location.href); } catch { /* ignore */ }
  if (returnSnapshots.size >= 16) {
    const oldest = returnSnapshots.keys().next().value;
    if (oldest !== undefined) returnSnapshots.delete(oldest);
  }
  returnSnapshots.set(token, {
    ...input.snapshot, token, href: window.location.hash, view: input.view, project: input.project,
    state: input.state, lastOpenedId: input.lastOpenedId, lastOpenedIndex,
  });
}

/** Returns the saved page snapshot only when history state, hash, view, project, and filter all match. */
export function readEscapeReturn(view: EscapeReturnView, project?: string, state?: EscapeState): EscapeReturnSnapshot | null {
  const token = currentReturnToken();
  const snapshot = token ? returnSnapshots.get(token) : undefined;
  if (!snapshot || snapshot.view !== view || snapshot.href !== window.location.hash) return null;
  if (project !== undefined && (snapshot.project !== project || snapshot.state !== state)) return null;
  return snapshot;
}

/** Clears any history-return bookmark on explicit project switch so stale rows or focus never carry over. */
export function clearEscapeReturn() {
  const token = currentReturnToken();
  if (!token) return;
  returnSnapshots.delete(token);
  const nextState = { ...(window.history.state as Record<string, unknown>) };
  delete nextState[RETURN_STATE_KEY];
  try { window.history.replaceState(Object.keys(nextState).length ? nextState : null, "", window.location.href); } catch { /* ignore */ }
}

/** One project's escape log, optionally of one state. A read, never a write; a retry reads again. */
export const useEscapeLog = (project: string, state?: EscapeState) =>
  useAsync(`crew-escapes:${project}:${state ?? "all"}`, (signal) => escapeApi.log(project, state, signal));

export interface LoadMoreResult {
  firstAddedId: string | null;
  failed: boolean;
  cancelled?: boolean;
}

/** One project's escape log with offset paging for older entries, preserving project and optional state filter. */
export function useEscapeLogPages(project: string, state?: EscapeState, returnView?: EscapeReturnView) {
  const read = useEscapeLog(project, state);
  const base = read.status === "ready" ? read.data : null;
  const initialRestore = returnView ? readEscapeReturn(returnView, project, state) : null;
  const [restore, setRestore] = useState<EscapeReturnSnapshot | null>(initialRestore);
  const restoreRef = useRef<EscapeReturnSnapshot | null>(initialRestore);
  const [returnTarget, setReturnTarget] = useState<EscapeReturnTarget | null>(
    initialRestore ? { id: initialRestore.lastOpenedId, index: initialRestore.lastOpenedIndex } : null,
  );
  const [paged, setPaged] = useState<{ base: EscapeLog; rows: EscapeRow[]; total: number; nextOffset: number; exhausted: boolean } | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);
  const [moreError, setMoreError] = useState<ApiFailure | null>(null);
  const abortRef = useRef<AbortController | null>(null);
  const replayedRef = useRef(false);
  const scopeKey = `${project}:${state ?? "all"}:${returnView ?? ""}`;
  const scopeRef = useRef(scopeKey);

  useEffect(() => {
    if (scopeRef.current === scopeKey) return;
    scopeRef.current = scopeKey;
    replayedRef.current = false;
    const next = returnView ? readEscapeReturn(returnView, project, state) : null;
    restoreRef.current = next;
    setRestore(next);
    setReturnTarget(next ? { id: next.lastOpenedId, index: next.lastOpenedIndex } : null);
  }, [scopeKey, project, state, returnView]);

  useEffect(() => {
    abortRef.current?.abort();
    abortRef.current = null;
    setLoadingMore(false);
    setMoreError(null);
    const clear = (dropRestore: boolean) => {
      if (dropRestore) {
        restoreRef.current = null;
        setRestore(null);
      }
      setPaged(null);
    };
    if (read.status === "error") {
      replayedRef.current = true;
      return clear(true);
    }
    if (!base) return clear(false);
    const snap = restoreRef.current;
    if (!snap || replayedRef.current) return clear(true);
    replayedRef.current = true;
    const targetCount = snap.rows.length;
    if (targetCount <= base.rows.length || base.rows.length === 0 || base.rows.length >= base.total) return clear(true);
    const controller = new AbortController();
    abortRef.current = controller;
    void (async () => {
      let accumulated = [...base.rows];
      let offset = base.rows.length;
      let latestTotal = base.total;
      let exhausted = false;
      try {
        while (accumulated.length < targetCount && offset < latestTotal && offset > 0) {
          const page = await escapeApi.log(project, state, controller.signal, { offset });
          if (controller.signal.aborted) return;
          latestTotal = page.total;
          if (page.rows.length === 0) { exhausted = true; break; }
          accumulated = appendUniqueRows(accumulated, page.rows).rows;
          offset += page.rows.length;
        }
        if (controller.signal.aborted) return;
        restoreRef.current = null;
        setPaged({ base, rows: accumulated, total: latestTotal, nextOffset: offset, exhausted });
        setRestore(null);
      } catch (error: unknown) {
        if (controller.signal.aborted) return;
        restoreRef.current = null;
        setPaged({ base, rows: accumulated, total: latestTotal, nextOffset: offset, exhausted: false });
        setMoreError(toFailure(error));
        setRestore(null);
      }
    })();
    return () => { abortRef.current?.abort(); };
  }, [project, state, base, read.status]);

  const active = base && paged?.base === base ? paged : null;
  const restoring = restore !== null && active === null && read.status !== "error";
  const effectiveRead: AsyncState<EscapeLog> & Pick<typeof read, "reload" | "reloadNow" | "refreshQuietly" | "setData"> =
    restoring && restore ? { ...read, status: "ready", data: restore.base, error: null, refreshing: true } : read;
  const source = restoring && restore ? restore : active;
  const rows = source ? source.rows : (base?.rows ?? []);
  const total = source ? source.total : (base?.total ?? 0);
  const nextOffset = source ? source.nextOffset : (base?.rows.length ?? 0);
  const exhausted = source ? source.exhausted : false;
  const hasMore = Boolean((restoring && restore ? restore.base : base) && !exhausted && rows.length < total && nextOffset < total && nextOffset > 0);
  const replaying = Boolean(restoring && base);

  const loadMore = async (): Promise<LoadMoreResult> => {
    if (!base || loadingMore || replaying || !hasMore) return { firstAddedId: null, failed: false, cancelled: true };
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    setLoadingMore(true);
    setMoreError(null);
    const offset = nextOffset;
    try {
      const page = await escapeApi.log(project, state, controller.signal, { offset });
      if (controller.signal.aborted) return { firstAddedId: null, failed: false, cancelled: true };
      const { rows: nextRows, added } = appendUniqueRows(rows, page.rows);
      setPaged({ base, rows: nextRows, total: page.total, nextOffset: offset + page.rows.length, exhausted: page.rows.length === 0 });
      setLoadingMore(false);
      return { firstAddedId: added[0]?.id ?? null, failed: false };
    } catch (error: unknown) {
      if (controller.signal.aborted) return { firstAddedId: null, failed: false, cancelled: true };
      setMoreError(toFailure(error));
      setLoadingMore(false);
      return { firstAddedId: null, failed: true };
    }
  };

  const snapshotState = (): EscapePageSnapshot | null =>
    effectiveRead.status === "ready" ? { base: effectiveRead.data, rows, total, nextOffset, exhausted } : null;

  return { read: effectiveRead, rows, total, hasMore, loadingMore: loadingMore || replaying, moreError, loadMore, returnTarget, settling: restoring, snapshotState };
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
