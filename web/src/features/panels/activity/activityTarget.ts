import { create } from "zustand";
import { useUi } from "../../../product/state/ui";

export type ActivityTarget = { threadId: string; request: number } & (
  | { section: "events"; runId: string; seq?: number }
  | { section: "details"; runId?: never; seq?: never }
  | { section: "worklog"; runId?: string; seq?: never }
);

export interface WorkLogTarget {
  threadId: string;
  runId: string | null;
  request: number;
}

export const useActivityTarget = create<{
  pending: ActivityTarget | null;
  workLogTarget: WorkLogTarget | null;
}>(() => ({ pending: null, workLogTarget: null }));
let request = 0;

/** Open evidence on the displayed thread. The consuming panel clears the one-shot request. */
export function openActivityAt(threadId: string, runId: string, seq?: number): void {
  useActivityTarget.setState({ pending: { threadId, section: "events", runId, seq, request: ++request }, workLogTarget: null });
  useUi.getState().openPanelTab("activity");
}

/** Select Details even if Activity is already open on another section. */
export function openActivityDetails(threadId: string): void {
  useActivityTarget.setState({ pending: { threadId, section: "details", request: ++request }, workLogTarget: null });
  useUi.getState().openPanelTab("activity");
}

/** Select Chief's Work log inside Activity, optionally focusing a specific run. */
export function openActivityWorkLog(threadId: string, runId?: string | null): void {
  const next = ++request;
  useActivityTarget.setState({
    pending: { threadId, section: "worklog", ...(runId ? { runId } : {}), request: next },
    workLogTarget: { threadId, runId: runId ?? null, request: next },
  });
  useUi.getState().openPanelTab("activity");
}

/** Reads the latest one-shot work-log run target for `threadId`. */
export function useWorkLogTarget(threadId: string): WorkLogTarget | null {
  return useActivityTarget((state) =>
    state.workLogTarget?.threadId === threadId ? state.workLogTarget : null,
  );
}

/** Clears a consumed work-log target if it is still the active one. */
export function clearWorkLogTarget(target: WorkLogTarget): void {
  if (useActivityTarget.getState().workLogTarget === target) {
    useActivityTarget.setState({ workLogTarget: null });
  }
}
