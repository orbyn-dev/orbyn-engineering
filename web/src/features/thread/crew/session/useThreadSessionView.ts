import { useCallback, useEffect, useRef, useState } from "react";
import { ApiFailure, NETWORK_ERROR } from "../../../../api/client";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import { useConnectionKind } from "../../../../product/state/connection";
import { useSessionTaskFocus } from "./sessionNotices";
import { getThreadSession } from "./sessionViewApi";

export type SessionViewStatus = "loading" | "ready" | "offline" | "disconnected" | "unavailable";

export interface ThreadSessionViewState {
  /** The last readable view for this thread; null until one arrives. */
  view: ThreadSessionView | null;
  status: SessionViewStatus;
  error: string | null;
  /** When the shown view was last read successfully (ms). */
  lastUpdatedAt: number | null;
  /** True while the panel is refreshing with a view already on screen. */
  refreshing: boolean;
  refresh: () => void;
}

interface Stored {
  threadId: string;
  view: ThreadSessionView | null;
  status: SessionViewStatus;
  error: string | null;
  lastUpdatedAt: number | null;
}

const EMPTY: Stored = { threadId: "", view: null, status: "loading", error: null, lastUpdatedAt: null };

function isNetworkFailure(failure: unknown): boolean {
  return failure instanceof ApiFailure && failure.code === NETWORK_ERROR;
}

/** Reads and refreshes the thread-scoped session view; keeps the last-known view on failure. */
export function useThreadSessionView(threadId: string, refreshToken?: string | number): ThreadSessionViewState {
  const [stored, setStored] = useState<Stored>(() => ({ ...EMPTY, threadId }));
  const [refreshing, setRefreshing] = useState(false);
  const connection = useConnectionKind();
  const mounted = useRef(true);
  const abortRef = useRef<AbortController | null>(null);
  const threadRef = useRef(threadId);
  const inflightThreadRef = useRef<string | null>(null);
  threadRef.current = threadId;
  const connectionRef = useRef(connection);
  connectionRef.current = connection;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      abortRef.current?.abort();
      abortRef.current = null;
    };
  }, []);

  // A thread switch clears the old view before any new data is shown.
  useEffect(() => {
    setStored((previous) => (previous.threadId === threadId ? previous : { ...EMPTY, threadId }));
    setRefreshing(false);
  }, [threadId]);

  const refresh = useCallback(() => {
    const requestedThread = threadRef.current;
    if (!requestedThread) return;
    abortRef.current?.abort();
    const abort = new AbortController();
    abortRef.current = abort;
    inflightThreadRef.current = requestedThread;
    setRefreshing(true);
    void getThreadSession(requestedThread, abort.signal)
      .then((view) => {
        if (!mounted.current || abort.signal.aborted || threadRef.current !== requestedThread) return;
        if (view.thread_id !== requestedThread) return;
        setStored({ threadId: requestedThread, view, status: "ready", error: null, lastUpdatedAt: Date.now() });
      })
      .catch((failure: unknown) => {
        if (!mounted.current || abort.signal.aborted || threadRef.current !== requestedThread) return;
        if (failure instanceof DOMException && failure.name === "AbortError") return;
        const message = failure instanceof ApiFailure ? failure.message : "Couldn't read this session.";
        const kind = connectionRef.current;
        setStored((previous) => {
          const sameThread = previous.threadId === requestedThread;
          const view = sameThread ? previous.view : null;
          const lastUpdatedAt = sameThread ? previous.lastUpdatedAt : null;
          const network = isNetworkFailure(failure);
          if (network || kind !== null || view !== null) {
            const status: SessionViewStatus = kind === "offline" ? "offline" : "disconnected";
            return { threadId: requestedThread, view, status, error: message, lastUpdatedAt };
          }
          return { threadId: requestedThread, view: null, status: "unavailable", error: message, lastUpdatedAt: null };
        });
      })
      .finally(() => {
        if (!mounted.current || abort.signal.aborted || threadRef.current !== requestedThread) return;
        if (inflightThreadRef.current === requestedThread) setRefreshing(false);
      });
  }, []);

  // Read on mount / thread change and whenever the caller's refresh token moves.
  useEffect(() => {
    refresh();
  }, [threadId, refreshToken, refresh]);

  // Keep the view current while the panel is open and visible; no timer runs in a hidden tab.
  useEffect(() => {
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") refresh();
    }, 15_000);
    const onVisible = () => {
      if (document.visibilityState === "visible") refresh();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [threadId, refresh]);

  // When the service answers again after an outage, reconcile before offering anything else.
  useEffect(() => {
    if (connection !== null) return;
    setStored((previous) => {
      if (previous.threadId !== threadId) return previous;
      if (previous.status === "offline" || previous.status === "disconnected" || previous.status === "unavailable") {
        refresh();
      }
      return previous;
    });
  }, [connection, threadId, refresh]);

  const view = stored.view && stored.threadId === threadId ? stored.view : null;
  return {
    view,
    status: stored.threadId === threadId ? stored.status : "loading",
    error: stored.threadId === threadId ? stored.error : null,
    lastUpdatedAt: stored.threadId === threadId ? stored.lastUpdatedAt : null,
    refreshing,
    refresh,
  };
}

/** Refreshes on an incoming held-task focus request and opens the task once the view contains it. */
export function usePendingTaskFocus(
  threadId: string,
  view: ThreadSessionView | null,
  taskIds: ReadonlySet<string>,
  refreshing: boolean,
  refresh: () => void,
  openTask: (taskId: string) => void,
) {
  const pendingFocus = useSessionTaskFocus((s) => (s.target?.threadId === threadId ? s.target : null));
  const focusReqRef = useRef<{ seq: number; sawRefreshing: boolean } | null>(null);
  useEffect(() => {
    if (!pendingFocus) {
      focusReqRef.current = null;
      return;
    }
    if (focusReqRef.current?.seq !== pendingFocus.seq) {
      focusReqRef.current = { seq: pendingFocus.seq, sawRefreshing: false };
      refresh();
    }
    if (refreshing) focusReqRef.current.sawRefreshing = true;
    if (view && taskIds.has(pendingFocus.taskId)) {
      useSessionTaskFocus.getState().clear(threadId);
      openTask(pendingFocus.taskId);
    } else if (!refreshing && focusReqRef.current.sawRefreshing) {
      useSessionTaskFocus.getState().clear(threadId);
    }
  }, [pendingFocus, view, refreshing, refresh, threadId, taskIds, openTask]);
}
