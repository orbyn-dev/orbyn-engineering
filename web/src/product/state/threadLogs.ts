import { useEffect, useMemo, useRef } from "react";
import { create } from "zustand";
import type { ApiFailure } from "../../api/client";
import { followThread, type StreamStatus } from "../../api/sse";
import { resubscribeTopic } from "../../api/streamHub";
import type { WireThreadEvent } from "../../api/types";
import { applyEvents, emptyLog } from "../timeline/projection";
import type { ThreadLog } from "../timeline/types";
import { engineById, useWorkspace } from "./workspace";
import { useUi } from "./ui";
import { permissionToasts } from "./healthToasts";
import { consumeAppNote, reconnectAppNote } from "./mcp/notes";
import { applySteerEvents } from "./steerMarks";

export interface LocalPrompt {
  runId: string;
  text: string;
}

interface ThreadLogState {
  logs: Record<string, ThreadLog>;
  streams: Record<string, { status: StreamStatus; failure: ApiFailure | null }>;
  /** Prompts accepted by the server, until the log carries them itself. */
  prompts: Record<string, LocalPrompt[]>;
  /** Threads with an in-flight recovery send (`Resend` / `Retry`), shared across banner and timeline. */
  pendingResends: Record<string, symbol>;
  /** Bumped when the log says files may have changed. */
  diffVersion: Record<string, number>;
  /** Bumped when an engine refused a steer, so its text is back in the queue. */
  queueVersion: Record<string, number>;
  ingest(threadId: string, events: WireThreadEvent[]): void;
  setStream(threadId: string, status: StreamStatus, failure?: ApiFailure): void;
  addPrompt(threadId: string, prompt: LocalPrompt): void;
  /** Claims the in-flight recovery-send lock for `threadId`; returns a release callback or `null` if already pending. */
  beginResend(threadId: string): (() => void) | null;
  /** Marks the checkout changed, for work that leaves no event in the log. */
  touchDiff(threadId: string): void;
  /** Forgets the held log, for a service whose log is another one: the replay from 0 fills it again. */
  forget(threadId: string): void;
}

const refreshesThread = (event: WireThreadEvent) =>
  event.event.type === "RUN_STARTED" ||
  event.event.type === "RUN_FINISHED" ||
  event.event.type === "RUN_ERROR" ||
  (event.event.type === "CUSTOM" &&
    (event.event.name === "thread.updated" || event.event.name === "context.compacted")) ||
  (event.event.type === "ACTIVITY_SNAPSHOT" && event.event.activityType === "approval");

const touchesFiles = (event: WireThreadEvent) =>
  event.event.type === "RUN_FINISHED" ||
  event.event.type === "RUN_ERROR" ||
  (event.event.type === "ACTIVITY_SNAPSHOT" && event.event.activityType === "diff");

/** The engine refused a mid-turn message, so the service put it back in the queue. */
const refusedSteer = (event: WireThreadEvent) =>
  event.event.type === "CUSTOM" && event.event.name === "steer.failed";

/** Maximum number of inactive thread logs kept in memory; active/watched threads are never evicted. */
export const MAX_CACHED_THREADS = 12;

/** Active stream reference counts per thread (from `useThreadStream` and `warmThread`). */
const activeStreams = new Map<string, number>();

/** Insertion-ordered recency set (oldest first, most recently used last). */
const logRecency = new Set<string>();

function touchRecency(threadId: string): void {
  logRecency.delete(threadId);
  logRecency.add(threadId);
}

function isThreadActive(threadId: string): boolean {
  return (activeStreams.get(threadId) ?? 0) > 0;
}

function evictInactiveLogs(
  logs: Record<string, ThreadLog>,
  pinnedThreadId: string,
): Record<string, ThreadLog> {
  const keys = Object.keys(logs);
  if (keys.length <= MAX_CACHED_THREADS) return logs;
  let excess = keys.length - MAX_CACHED_THREADS;
  for (const id of logRecency) {
    if (excess <= 0) break;
    if (!(id in logs)) {
      logRecency.delete(id);
      continue;
    }
    if (id === pinnedThreadId || isThreadActive(id)) continue;
    delete logs[id];
    logRecency.delete(id);
    excess -= 1;
  }
  if (excess > 0) {
    for (const id of keys) {
      if (excess <= 0) break;
      if (!(id in logs) || id === pinnedThreadId || isThreadActive(id)) continue;
      delete logs[id];
      logRecency.delete(id);
      excess -= 1;
    }
  }
  return logs;
}

export const useThreadLogs = create<ThreadLogState>((set, get) => ({
  logs: {},
  streams: {},
  prompts: {},
  pendingResends: {},
  diffVersion: {},
  queueVersion: {},
  ingest(threadId, events) {
    touchRecency(threadId);
    const log = get().logs[threadId] ?? emptyLog;
    const workspace = useWorkspace.getState();
    const thread = workspace.threads[threadId];
    const engineName = thread ? engineById(workspace.engines.data, thread.engine)?.name ?? null : null;
    const next = applyEvents(threadId, log, events, engineName);
    if (next === log) return;
    const previousSeq = log.lastSeq;
    const fresh = events.filter((event) => event.seq > previousSeq);
    set((state) => ({
      logs: evictInactiveLogs({ ...state.logs, [threadId]: next }, threadId),
      diffVersion: fresh.some(touchesFiles)
        ? { ...state.diffVersion, [threadId]: (state.diffVersion[threadId] ?? 0) + 1 }
        : state.diffVersion,
      // A first replay needs nothing: the queue the screen already read holds the requeued text.
      queueVersion:
        previousSeq > 0 && fresh.some(refusedSteer)
          ? { ...state.queueVersion, [threadId]: (state.queueVersion[threadId] ?? 0) + 1 }
          : state.queueVersion,
    }));
    for (const { event } of fresh) {
      if (event.type === "CUSTOM" && event.name === "mcp_app.context") consumeAppNote(threadId, event.value);
    }
    applySteerEvents(threadId, fresh);
    // Only news that arrives while the thread is open is announced, not a first replay.
    if (previousSeq > 0) for (const text of permissionToasts(fresh)) useUi.getState().pushToast(text);
    if (fresh.some(refreshesThread)) {
      const workspace = useWorkspace.getState();
      void workspace.refreshThread(threadId);
      void workspace.refreshApprovals();
    }
  },
  setStream(threadId, status, failure) {
    set((state) => ({
      streams: { ...state.streams, [threadId]: { status, failure: failure ?? null } },
    }));
  },
  forget(threadId) {
    logRecency.delete(threadId);
    set((state) => {
      const logs = { ...state.logs };
      delete logs[threadId];
      return { logs };
    });
  },
  touchDiff(threadId) {
    set((state) => ({ diffVersion: { ...state.diffVersion, [threadId]: (state.diffVersion[threadId] ?? 0) + 1 } }));
  },
  addPrompt(threadId, prompt) {
    set((state) => ({
      prompts: {
        ...state.prompts,
        [threadId]: [...(state.prompts[threadId] ?? []), prompt],
      },
    }));
  },
  beginResend(threadId) {
    if (get().pendingResends[threadId]) return null;
    const token = Symbol();
    set((state) => ({
      pendingResends: { ...state.pendingResends, [threadId]: token },
    }));
    return () => {
      if (get().pendingResends[threadId] !== token) return;
      set((state) => {
        const pendingResends = { ...state.pendingResends };
        delete pendingResends[threadId];
        return { pendingResends };
      });
    };
  },
}));

/** Follows one thread's log into the store: the held log resumes by seq. */
function followLog(threadId: string): () => void {
  touchRecency(threadId);
  activeStreams.set(threadId, (activeStreams.get(threadId) ?? 0) + 1);
  const reconcile = async () => {
    reconnectAppNote(threadId);
    const workspace = useWorkspace.getState();
    await Promise.all([
      workspace.refreshThread(threadId),
      workspace.refreshApprovals(),
    ]);
  };
  const stop = followThread(threadId, {
    lastSeq: () => useThreadLogs.getState().logs[threadId]?.lastSeq ?? 0,
    onEvents: (events) => useThreadLogs.getState().ingest(threadId, events),
    onResync: () => {
      useThreadLogs.getState().forget(threadId);
      void reconcile();
    },
    onReconnect: reconcile,
    onStatus: (status, failure) => useThreadLogs.getState().setStream(threadId, status, failure),
  });
  let closed = false;
  return () => {
    if (closed) return;
    closed = true;
    const count = activeStreams.get(threadId) ?? 0;
    if (count <= 1) activeStreams.delete(threadId);
    else activeStreams.set(threadId, count - 1);
    stop();
  };
}

/**
 * Keeps the visible thread following its log. The held log resumes by seq.
 * When the server already reports the thread idle (`activeRunId === null`) while the held
 * log still has an unfinished run span (`endedAt === null`), request one catch-up replay
 * from `lastSeq` so trailing tool results and `RUN_FINISHED` arrive promptly.
 */
export function useThreadStream(threadId: string, activeRunId?: string | null): void {
  useEffect(() => {
    const pending = takeWarmThread(threadId);
    if (pending && useThreadLogs.getState().streams[threadId]?.status !== "failed") return pending;
    pending?.();
    return followLog(threadId);
  }, [threadId]);
  const stream = useThreadLogs((state) => state.streams[threadId]?.status);
  const runs = useThreadLogs((state) => state.logs[threadId]?.runs);
  const openRuns = useMemo(() => {
    if (activeRunId !== null || stream !== "live" || !runs) return null;
    const ids = Object.entries(runs).filter(([, span]) => span.endedAt === null).map(([id]) => id);
    return ids.length ? JSON.stringify(ids.sort()) : "";
  }, [activeRunId, stream, runs]);
  const nudged = useRef<{ threadId: string; key: string } | null>(null);
  useEffect(() => {
    if (openRuns === null || nudged.current?.threadId !== threadId) nudged.current = null;
    if (!openRuns) {
      if (nudged.current) nudged.current.key = "";
      return;
    }
    if (nudged.current?.key === openRuns) return;
    const replay = () => {
      nudged.current = { threadId, key: openRuns };
      resubscribeTopic(`thread:${threadId}`);
    };
    if (!nudged.current) {
      replay();
      return;
    }
    // Each subscribe restarts delivery. A historical run can open and close across
    // adjacent chunks. Only retry if the new set of unfinished runs persists.
    const timer = setTimeout(replay, 200);
    return () => clearTimeout(timer);
  }, [threadId, openRuns]);
}

/** How long a read started ahead of a click waits for the thread to open before it lets go. */
const WARM_MS = 10_000;
/** Threads read ahead at once; a pointer sweeping down the list must not open a stream per row. */
const WARM_CAP = 3;
const warming = new Map<string, { stop(): void; timer: ReturnType<typeof setTimeout> }>();

/** Transfer ownership of a pending read and its cleanup to the mounted view. */
function takeWarmThread(threadId: string) {
  const held = warming.get(threadId);
  if (!held) return;
  clearTimeout(held.timer);
  warming.delete(threadId);
  return held.stop;
}

function cool(threadId: string) {
  takeWarmThread(threadId)?.();
}

/**
 * Starts reading a thread's log before it opens, from the pointer or focus arriving on its sidebar row, so
 * the first switch finds the rows held instead of waiting for the subscribe and the replay. The thread's own
 * view takes over the pending read when it opens; a read nobody opens is let go after WARM_MS. A thread whose log
 * is already held has nothing to fetch ahead: its view resumes by seq.
 */
export function warmThread(threadId: string): void {
  if (isThreadActive(threadId) || (useThreadLogs.getState().logs[threadId]?.lastSeq ?? 0) > 0) return;
  if (warming.size >= WARM_CAP) {
    const oldest = warming.keys().next().value;
    if (oldest !== undefined) cool(oldest);
  }
  warming.set(threadId, {
    stop: followLog(threadId),
    timer: setTimeout(() => cool(threadId), WARM_MS),
  });
}

/** For tests: let go of every read started ahead. */
export function coolAllThreads(): void {
  for (const id of [...warming.keys()]) cool(id);
}
