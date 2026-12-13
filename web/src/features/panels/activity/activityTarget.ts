import { create } from "zustand";
import { useUi } from "../../../product/state/ui";

interface ActivityTarget {
  threadId: string;
  runId: string;
  seq?: number;
  request: number;
}

export const useActivityTarget = create<{ pending: ActivityTarget | null }>(() => ({ pending: null }));
let request = 0;

/** Open evidence on the displayed thread. The consuming panel clears the one-shot request. */
export function openActivityAt(threadId: string, runId: string, seq?: number): void {
  useActivityTarget.setState({ pending: { threadId, runId, seq, request: ++request } });
  useUi.getState().openPanelTab("activity");
}
