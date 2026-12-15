import { create } from "zustand";
import { useUi } from "../../../product/state/ui";

type ActivityTarget = { threadId: string; request: number } & (
  | { section: "events"; runId: string; seq?: number }
  | { section: "details"; runId?: never; seq?: never }
);

export const useActivityTarget = create<{ pending: ActivityTarget | null }>(() => ({ pending: null }));
let request = 0;

/** Open evidence on the displayed thread. The consuming panel clears the one-shot request. */
export function openActivityAt(threadId: string, runId: string, seq?: number): void {
  useActivityTarget.setState({ pending: { threadId, section: "events", runId, seq, request: ++request } });
  useUi.getState().openPanelTab("activity");
}

/** Select Details even if Activity is already open on another section. */
export function openActivityDetails(threadId: string): void {
  useActivityTarget.setState({ pending: { threadId, section: "details", request: ++request } });
  useUi.getState().openPanelTab("activity");
}
