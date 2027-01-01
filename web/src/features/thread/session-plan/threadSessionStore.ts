import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { ApiFailure, NETWORK_ERROR } from "../../../api/client";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import type { ThreadSessionView } from "../../../generated/ThreadSessionView";
import { AWAKE, registerRefresh } from "../../../lib/dataRefresh";
import { isAbortError } from "../../../lib/useAsync";
import { useConnectionKind, type ConnectionKind } from "../../../product/state/connection";
import { onSessionPlanChanged, readChatHint, readSessionPlan } from "../api";
import { getThreadSession } from "../crew/session/sessionViewApi";

export type SessionViewStatus = "loading" | "ready" | "offline" | "disconnected" | "unavailable";
export interface SessionSnapshot { view: ThreadSessionView | null; status: SessionViewStatus; error: string | null; lastUpdatedAt: number | null; refreshing: boolean; }
export interface PlanSnapshot { data: SessionPlanState | null; status: "loading" | "ready" | "error"; error: ApiFailure | null; }
interface Entry<S> { snapshot: S; subscribers: number; stale: boolean; generation: number; inFlight: Promise<void> | null; forceCoalescing?: boolean; cleanup?: () => void; controller?: AbortController; }

const SESSION_POLL_MS = 15_000;
const EMPTY_SESSION: SessionSnapshot = { view: null, status: "loading", error: null, lastUpdatedAt: null, refreshing: false };
const EMPTY_PLAN: PlanSnapshot = { data: null, status: "loading", error: null };
let activeFetch: typeof globalThis.fetch | undefined;
let currentConnectionKind: ConnectionKind | null = null;

function createCache<S>(empty: S) {
  const entries = new Map<string, Entry<S>>();
  const listeners = new Map<string, Set<() => void>>();
  const notify = (id: string) => { listeners.get(id)?.forEach((fn) => fn()); };
  const getOrCreate = (id: string): Entry<S> => {
    let entry = entries.get(id);
    if (!entry) { entry = { snapshot: empty, subscribers: 0, stale: true, generation: 0, inFlight: null }; entries.set(id, entry); }
    return entry;
  };
  const subscribe = (id: string, fn: () => void) => {
    if (!id) return () => undefined;
    let set = listeners.get(id);
    if (!set) { set = new Set(); listeners.set(id, set); }
    set.add(fn);
    return () => { set?.delete(fn); if (set?.size === 0) listeners.delete(id); };
  };
  const pruneInactive = () => { for (const [id, entry] of entries) if (entry.subscribers === 0) entries.delete(id); };
  const reset = () => { for (const entry of entries.values()) { entry.controller?.abort(); entry.cleanup?.(); } entries.clear(); listeners.clear(); };
  return { entries, empty, notify, getOrCreate, subscribe, pruneInactive, reset };
}

const sessionCache = createCache<SessionSnapshot>(EMPTY_SESSION);
const planCache = createCache<PlanSnapshot>(EMPTY_PLAN);

function ensureFetchEpoch() {
  if (typeof globalThis.fetch !== "function") return;
  if (activeFetch !== undefined && activeFetch !== globalThis.fetch) { sessionCache.pruneInactive(); planCache.pruneInactive(); }
  activeFetch = globalThis.fetch;
}

export function resetThreadSessionStoreForTests(): void {
  sessionCache.reset();
  planCache.reset();
  activeFetch = typeof globalThis.fetch === "function" ? globalThis.fetch : undefined;
}

export const getThreadSessionEntryCountsForTests = () => ({ session: sessionCache.entries.size, plan: planCache.entries.size });

function useCacheSnapshot<S>(cache: ReturnType<typeof createCache<S>>, threadId: string): S {
  ensureFetchEpoch();
  const subscribe = useCallback((fn: () => void) => cache.subscribe(threadId, fn), [cache, threadId]);
  const getSnapshot = useCallback(() => (threadId ? (cache.entries.get(threadId)?.snapshot ?? cache.empty) : cache.empty), [cache, threadId]);
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}

/** Shared single-flight refresh for `/api/crew/threads/:id/session`. */
export function refreshThreadSession(threadId: string, options?: { force?: boolean }): Promise<void> {
  ensureFetchEpoch();
  if (!threadId) return Promise.resolve();
  const entry = sessionCache.getOrCreate(threadId);
  if (entry.inFlight) { if (!options?.force || entry.forceCoalescing) return entry.inFlight; entry.controller?.abort(); }
  if (options?.force) { entry.forceCoalescing = true; queueMicrotask(() => { entry.forceCoalescing = false; }); }
  const controller = new AbortController();
  entry.controller = controller;
  entry.snapshot = { ...entry.snapshot, refreshing: true };
  sessionCache.notify(threadId);

  const promise = getThreadSession(threadId, controller.signal)
    .then((view) => {
      if (controller.signal.aborted || sessionCache.entries.get(threadId) !== entry || view.thread_id !== threadId) return;
      entry.stale = false;
      entry.snapshot = { view, status: "ready", error: null, lastUpdatedAt: Date.now(), refreshing: false };
    })
    .catch((failure: unknown) => {
      if (controller.signal.aborted || sessionCache.entries.get(threadId) !== entry) return;
      if (failure instanceof DOMException && failure.name === "AbortError") return;
      const message = failure instanceof ApiFailure ? failure.message : "Couldn't read this session.";
      const network = failure instanceof ApiFailure && failure.code === NETWORK_ERROR;
      const kind = currentConnectionKind;
      const prev = entry.snapshot;
      const status: SessionViewStatus = network || kind !== null || prev.view !== null ? (kind === "offline" ? "offline" : "disconnected") : "unavailable";
      entry.snapshot = { view: prev.view, status, error: message, lastUpdatedAt: prev.view !== null ? prev.lastUpdatedAt : null, refreshing: false };
    })
    .finally(() => {
      if (entry.inFlight === promise) { entry.inFlight = null; entry.controller = undefined; if (entry.snapshot.refreshing) entry.snapshot = { ...entry.snapshot, refreshing: false }; }
      if (sessionCache.entries.get(threadId) === entry) sessionCache.notify(threadId);
    });
  entry.inFlight = promise;
  return promise;
}

function retainEntry<S>(cache: ReturnType<typeof createCache<S>>, threadId: string, empty: S, mount: (entry: Entry<S>) => () => void, resetExtra?: (entry: Entry<S>) => void) {
  ensureFetchEpoch();
  const entry = cache.getOrCreate(threadId);
  entry.subscribers += 1;
  if (entry.subscribers === 1) entry.cleanup = mount(entry);
  return () => {
    entry.subscribers = Math.max(0, entry.subscribers - 1);
    if (entry.subscribers === 0) {
      entry.cleanup?.();
      entry.cleanup = undefined;
      entry.controller?.abort();
      entry.inFlight = null;
      entry.stale = true;
      entry.snapshot = empty;
      resetExtra?.(entry);
      if (cache.entries.get(threadId) === entry) cache.entries.delete(threadId);
    }
  };
}

/** Subscribes to the shared per-thread Crew session view and ref-counted 15s poller. */
export function useSharedThreadSession(threadId: string, refreshToken?: string | number) {
  const connection = useConnectionKind();
  currentConnectionKind = connection;
  const snapshot = useCacheSnapshot(sessionCache, threadId);
  useEffect(() => (threadId ? retainEntry(sessionCache, threadId, EMPTY_SESSION, (entry) => {
    const onTick = () => { if (document.visibilityState === "visible") void refreshThreadSession(threadId, { force: true }); };
    const timer = setInterval(onTick, SESSION_POLL_MS);
    const stopRefresh = registerRefresh((what) => what === AWAKE || what === "crew" || what.startsWith("crew:"), () => void refreshThreadSession(threadId, { force: true }));
    if (entry.stale && !entry.inFlight) void refreshThreadSession(threadId);
    return () => { clearInterval(timer); stopRefresh(); };
  }) : undefined), [threadId]);
  const tokenRef = useRef({ threadId, token: refreshToken });
  useEffect(() => {
    const prev = tokenRef.current;
    tokenRef.current = { threadId, token: refreshToken };
    if (threadId && prev.threadId === threadId && prev.token !== refreshToken) void refreshThreadSession(threadId, { force: true });
  }, [threadId, refreshToken]);
  useEffect(() => {
    if (!threadId || connection !== null) return;
    const status = sessionCache.entries.get(threadId)?.snapshot.status;
    if (status === "offline" || status === "disconnected" || status === "unavailable") void refreshThreadSession(threadId, { force: true });
  }, [connection, threadId]);
  const refresh = useCallback(() => (threadId ? refreshThreadSession(threadId, { force: true }) : Promise.resolve()), [threadId]);
  return { ...snapshot, refresh };
}

/** Shared single-flight read/invalidation for `/api/threads/:id/session-plan`. */
export function reloadSharedSessionPlan(threadId: string, force = false): Promise<void> {
  ensureFetchEpoch();
  if (!threadId) return Promise.resolve();
  const entry = planCache.getOrCreate(threadId);
  if (entry.inFlight) { if (!force || entry.forceCoalescing) return entry.inFlight; entry.controller?.abort(); }
  if (force) { entry.forceCoalescing = true; queueMicrotask(() => { entry.forceCoalescing = false; }); }
  const gen = ++entry.generation;
  const controller = new AbortController();
  entry.controller = controller;
  const read = !force
    ? readChatHint(`session-plan:${threadId}`, () => readSessionPlan(threadId, controller.signal, { share: true }), (v) => v.plan === null, () => ({ revision: 0, plan: null }), controller.signal, false)
    : readSessionPlan(threadId, controller.signal, { share: false });
  const promise = read
    .then((data) => { if (!controller.signal.aborted && planCache.entries.get(threadId) === entry && entry.generation === gen) { entry.stale = false; entry.snapshot = { data, status: "ready", error: null }; } })
    .catch((error: unknown) => {
      if (controller.signal.aborted || isAbortError(error) || planCache.entries.get(threadId) !== entry || entry.generation !== gen) return;
      entry.snapshot = { data: null, status: "error", error: error instanceof ApiFailure ? error : new ApiFailure("unknown", "Plan unavailable", 0) };
    })
    .finally(() => { if (entry.inFlight === promise) { entry.inFlight = null; entry.controller = undefined; } if (planCache.entries.get(threadId) === entry) planCache.notify(threadId); });
  entry.inFlight = promise;
  return promise;
}

/** Subscribes to the shared per-thread session-plan snapshot with event/SSE invalidation. */
export function useSharedSessionPlan(threadId: string, options?: { enabled?: boolean; scopeKey?: string | null }): PlanSnapshot {
  const activeId = (options?.enabled ?? true) ? threadId : "";
  const scopeKey = options?.scopeKey;
  const snapshot = useCacheSnapshot(planCache, activeId);
  useEffect(() => (activeId ? retainEntry(planCache, activeId, EMPTY_PLAN, (entry) => {
    const stopPlan = onSessionPlanChanged((id) => { if (id === activeId) void reloadSharedSessionPlan(activeId, true); });
    const stopRefresh = registerRefresh((what) => what === AWAKE || what === `session-plan:${activeId}`, () => void reloadSharedSessionPlan(activeId, true));
    if (entry.stale && !entry.inFlight) void reloadSharedSessionPlan(activeId, false);
    return () => { stopPlan(); stopRefresh(); };
  }, (entry) => { entry.generation += 1; }) : undefined), [activeId]);
  const prevRef = useRef({ threadId: activeId, scopeKey });
  const [pendingScope, setPendingScope] = useState<string | null>(null);
  const moved = Boolean(activeId && scopeKey != null && prevRef.current.threadId === activeId && prevRef.current.scopeKey != null && prevRef.current.scopeKey !== scopeKey);
  useEffect(() => {
    const prev = prevRef.current;
    prevRef.current = { threadId: activeId, scopeKey };
    if (activeId && scopeKey != null && prev.threadId === activeId && prev.scopeKey != null && prev.scopeKey !== scopeKey) {
      const marker = `${activeId}:${scopeKey}`;
      setPendingScope(marker);
      void reloadSharedSessionPlan(activeId, true).finally(() => setPendingScope((c) => (c === marker ? null : c)));
    } else if (!activeId) setPendingScope(null);
  }, [activeId, scopeKey]);
  return moved || (scopeKey != null && pendingScope === `${activeId}:${scopeKey}`) ? EMPTY_PLAN : snapshot;
}
