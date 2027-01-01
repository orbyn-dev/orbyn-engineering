import { useCallback, useEffect, useLayoutEffect, useRef, useState, type Dispatch, type RefObject, type SetStateAction } from "react";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import { useSharedThreadSession, type SessionViewStatus } from "../../session-plan/threadSessionStore";
import { useSessionTaskFocus } from "./sessionNotices";
import type { SectionKey } from "./sessionTypes";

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
  refresh: () => Promise<void> | void;
}

/** Reads and refreshes the thread-scoped session view via the shared single-flight store. */
export function useThreadSessionView(threadId: string, refreshToken?: string | number): ThreadSessionViewState {
  return useSharedThreadSession(threadId, refreshToken);
}

/** Expands and focuses a requested shared task once mounted, preserving deliberate focus moves. */
export function useRevealTaskFocus(
  panelRef: RefObject<HTMLElement | null>,
  threadId: string,
  expandedTaskId: string | null,
  expandedSections: ReadonlySet<SectionKey>,
  view: ThreadSessionView | null,
  setExpandedTaskId: Dispatch<SetStateAction<string | null>>,
  setExpandedSections: Dispatch<SetStateAction<ReadonlySet<SectionKey>>>,
) {
  const pendingRef = useRef<{ taskId: string; originActive: HTMLElement | null } | null>(null);
  const [tick, setTick] = useState(0);
  useEffect(() => { pendingRef.current = null; }, [threadId]);
  const revealTask = useCallback((taskId: string, trigger?: HTMLElement | null) => {
    const originActive = trigger ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null);
    pendingRef.current = { taskId, originActive };
    setExpandedTaskId(taskId);
    setExpandedSections((previous) => (previous.has("tasks") ? previous : new Set(previous).add("tasks")));
    setTick((n) => n + 1);
  }, [setExpandedSections, setExpandedTaskId]);
  useLayoutEffect(() => {
    const req = pendingRef.current;
    if (!req || expandedTaskId !== req.taskId) return;
    const panel = panelRef.current;
    const target = panel?.querySelector<HTMLElement>('[data-task-id="' + CSS.escape(req.taskId) + '"]');
    const button = target?.querySelector<HTMLButtonElement>("button.crew-sp-row");
    if (!target || !button) return;
    pendingRef.current = null;
    if (typeof target.scrollIntoView === "function") target.scrollIntoView({ block: "center" });
    const active = document.activeElement;
    const sheetHeading = panel?.closest(".context")?.querySelector<HTMLElement>(":scope > h1[tabindex]");
    const canFocus = !active || active === document.body || active === document.documentElement
      || active === req.originActive || (sheetHeading != null && active === sheetHeading);
    if (canFocus) button.focus({ preventScroll: true });
  }, [expandedTaskId, expandedSections, panelRef, tick, view]);
  return revealTask;
}

/** Refreshes on an incoming held-task focus request and opens the task once the view contains it. */
export function usePendingTaskFocus(
  threadId: string,
  view: ThreadSessionView | null,
  taskIds: ReadonlySet<string>,
  refreshing: boolean,
  refresh: () => void,
  openTask: (taskId: string, trigger?: HTMLElement | null) => void,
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
      openTask(pendingFocus.taskId, pendingFocus.trigger ?? null);
    } else if (!refreshing && focusReqRef.current.sawRefreshing) {
      useSessionTaskFocus.getState().clear(threadId);
    }
  }, [pendingFocus, view, refreshing, refresh, threadId, taskIds, openTask]);
}
