import { useEffect, useRef } from "react";
import { NETWORK_ERROR } from "../../../../api/client";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import { connectionKind, useConnection, useConnectionKind } from "../../../../product/state/connection";
import { AWAKE, registerRefresh, topics } from "../../../../lib/dataRefresh";
import { createThreadRead } from "../../session/reads/threadRead";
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

const useSessionRead = createThreadRead<ThreadSessionView>(
  async (id, signal) => {
    const view = await getThreadSession(id, signal);
    if (view.thread_id !== id) throw new Error("Session belongs to a different thread");
    return view;
  },
  (id, invalidate, refresh) => {
    const stopEvents = registerRefresh(topics(AWAKE, `session:${id}`, `crew:session:${id}`, "crew:needs-you"), invalidate);
    const stopConnection = useConnection.subscribe((next, before) => {
      if (connectionKind(before) && !connectionKind(next)) invalidate();
    });
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") refresh();
    }, 15_000);
    return () => {
      window.clearInterval(timer);
      stopConnection();
      stopEvents();
    };
  },
);

/** Keep the last readable view during a background refresh or an outage. */
export function useThreadSessionView(threadId: string, refreshToken?: string | number): ThreadSessionViewState {
  const { data: view, error, lastUpdatedAt, refreshing, refresh } = useSessionRead(threadId, "", refreshToken);
  const connection = useConnectionKind();
  let status: SessionViewStatus = view ? "ready" : "loading";
  if (error) {
    if (connection === "offline") status = "offline";
    else if (view || connection || error.code === NETWORK_ERROR) status = "disconnected";
    else status = "unavailable";
  }
  return { view, status, error: error?.message ?? null, lastUpdatedAt, refreshing, refresh };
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
