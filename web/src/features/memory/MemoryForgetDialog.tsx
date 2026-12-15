import type { MemoryEntry } from "../../generated/MemoryEntry";
import { ConfirmDialog } from "../../ui/Dialog";

export function MemoryForgetDialog({
  entry,
  unavailable,
  onConfirm,
  onClose,
}: {
  entry: MemoryEntry;
  unavailable?: boolean;
  onConfirm(): Promise<void>;
  onClose(): void;
}) {
  return (
    <ConfirmDialog
      title="Forget this memory?"
      confirmLabel="Forget"
      tone="danger"
      confirmDisabled={unavailable}
      cancelFocus
      onConfirm={onConfirm}
      onClose={onClose}
    >
      {unavailable ? <p role="status">Reconnect to make changes.</p> : null}
      <p>
        “{entry.title}” is removed. Agents won’t find it again. You can undo for 10 seconds.
      </p>
    </ConfirmDialog>
  );
}
