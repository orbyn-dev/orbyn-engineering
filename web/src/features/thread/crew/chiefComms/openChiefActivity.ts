import { useFocusView } from "../../../../product/shell/focusView";
import { useUi } from "../../../../product/state/ui";
import { openActivityWorkLog } from "../../../panels";

/** Opens the right-side Activity -> Work log panel for a Quiet Chief run, leaving Focus view if needed. */
export function openChiefActivity(threadId: string | null, runId?: string | null): void {
  if (threadId && useFocusView.getState().threadId === threadId) {
    useFocusView.getState().leave();
  }
  if (threadId) {
    openActivityWorkLog(threadId, runId);
  } else {
    useUi.getState().openPanelTab("activity");
  }
}
