import { useEffect, useRef } from "react";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import { useSharedThreadSession, type SessionViewStatus } from "../../session-plan/threadSessionStore";
import { useSessionTaskFocus } from "./sessionNotices";

export type { SessionViewStatus };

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

/** Reads and refreshes the thread-scoped session view via the shared single-flight store. */
export function useThreadSessionView(threadId: string, refreshToken?: string | number): ThreadSessionViewState {
  return useSharedThreadSession(threadId, refreshToken);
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
