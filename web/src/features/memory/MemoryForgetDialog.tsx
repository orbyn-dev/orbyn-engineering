import type { MemoryEntry } from "../../generated/MemoryEntry";
import { ConfirmDialog } from "../../ui/Dialog";

export function MemoryForgetDialog({
  entry,
  onConfirm,
  onClose,
}: {
  entry: MemoryEntry;
  onConfirm(): Promise<void>;
  onClose(): void;
}) {
  return (
    <ConfirmDialog
      title="Forget this memory?"
      confirmLabel="Forget"
      tone="danger"
      cancelFocus
      onConfirm={onConfirm}
      onClose={onClose}
    >
      <p>
        “{entry.title}” is removed. Agents won’t find it again. You can undo for 10 seconds.
      </p>
    </ConfirmDialog>
  );
}
