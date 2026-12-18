import { ConfirmDialog } from "../../../../ui/Dialog";
import {
  STOP_TASK_CONFIRM_BODY,
  STOP_TASK_CONFIRM_TITLE,
  STOP_TASK_KEEP_COPY,
  STOP_TASK_STOP_COPY,
  STOP_TASK_SUB_COPY,
} from "./continuityCopy";

export interface StopRequest {
  /** Human-facing task/bot label for the error line and tests; the title stays "Stop this task?". */
  name?: string;
  /** Runs only after the person confirms Stop task. Errors surface inside the dialog. */
  run: () => Promise<unknown> | unknown;
}

/**
 * Pass 642 stop confirmation (Continuous only). Uses the app's existing native ConfirmDialog so
 * Keep working is the focused default, Escape/Cancel returns without stopping, and Stop task is danger.
 */
export function StopTaskDialog({ request, onClose }: { request: StopRequest | null; onClose: () => void }) {
  if (!request) return null;
  return (
    <ConfirmDialog
      title={STOP_TASK_CONFIRM_TITLE}
      cancelLabel={STOP_TASK_KEEP_COPY}
      confirmLabel={STOP_TASK_STOP_COPY}
      cancelTone="primary"
      tone="danger"
      cancelFocus
      className="cng-stop-dialog"
      onClose={onClose}
      onConfirm={async () => {
        await request.run();
      }}
    >
      <p>{STOP_TASK_CONFIRM_BODY}</p>
      <p className="cng-stop-sub">{STOP_TASK_SUB_COPY}</p>
    </ConfirmDialog>
  );
}
