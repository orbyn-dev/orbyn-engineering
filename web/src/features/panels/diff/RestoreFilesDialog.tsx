import { api } from "../api";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { ConfirmDialog } from "../../../ui/Dialog";

export interface RestoreTurnIdentity {
  runId: string;
  /** Human-readable turn label such as "Turn 1". */
  turnLabel: string;
  /** Summary of the turn's changes captured when the dialog opened. */
  summary?: string;
}

/** Confirms, then puts the folder back to how it was before a turn. */
export function RestoreFilesDialog({
  threadId,
  runId,
  turnLabel,
  summary,
  notice,
  invalidatedReason,
  verifying,
  fallbackFocus,
  onClose,
}: {
  threadId: string;
  runId: string;
  turnLabel?: string;
  summary?: string;
  notice?: string | null;
  invalidatedReason?: string | null;
  verifying?: boolean;
  fallbackFocus?: () => HTMLElement | null;
  onClose(): void;
}) {
  const pushToast = useUi((state) => state.pushToast);
  const blocked = Boolean(invalidatedReason) || Boolean(verifying);
  return (
    <ConfirmDialog
      title="Restore files?"
      confirmLabel="Restore files"
      confirmDisabled={blocked}
      fallbackFocus={fallbackFocus}
      onClose={onClose}
      onConfirm={async () => {
        if (blocked) return;
        await api.restoreWorkspace(threadId, runId, "start");
        useThreadLogs.getState().touchDiff(threadId);
        pushToast("Files restored");
      }}
    >
      <p>
        The folder goes back to how it was before {turnLabel ? <strong>{turnLabel}</strong> : "this turn"}. What it holds now is saved first, so this can be undone from Git.
      </p>
      {turnLabel ? (
        <p className="field-hint">
          Target: {turnLabel}{summary ? ` · ${summary}` : ""}
        </p>
      ) : null}
      {invalidatedReason ? (
        <p className="field-error" role="alert">
          {invalidatedReason}
        </p>
      ) : verifying ? (
        <p className="field-hint" role="status">
          Verifying turn availability…
        </p>
      ) : notice ? (
        <p className="field-hint" role="status">
          {notice}
        </p>
      ) : null}
    </ConfirmDialog>
  );
}
