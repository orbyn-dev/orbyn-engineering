import { NativeButton } from "../../../ui/native";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";

/** The delete confirm: what leaves the disk, where it lives, and the tab that shows it. */
export interface DeleteDialogState {
  name: string;
  /** The folder the confirm names in its Where row (the file's folder, or the folder itself). */
  where: string;
  /** The open tab's label, when the file is open; absent draws no Open in row. */
  openLabel: string | null;
  onConfirm(): Promise<void>;
  onClose(): void;
}

export function DeleteFileDialog({ state }: { state: DeleteDialogState }) {
  return (
    <ConfirmDialog
      title={`Delete ${state.name}?`}
      confirmLabel={`Delete ${state.name}`}
      tone="danger"
      cancelFocus
      onConfirm={state.onConfirm}
      onClose={state.onClose}
    >
      <p>It is removed from disk, not moved to the Trash. This can’t be undone.</p>
      <dl className="x2op-details">
        <div>
          <dt>Where</dt>
          <dd title={state.where}>{state.where}</dd>
        </div>
        {state.openLabel === null ? null : (
          <div>
            <dt>Open in</dt>
            <dd>{state.openLabel}</dd>
          </div>
        )}
      </dl>
    </ConfirmDialog>
  );
}

/** A folder that holds anything is not sent to the service at all: it says how much is in it instead. */
export interface CannotDeleteState {
  name: string;
  count: number;
  onClose(): void;
}

export function CannotDeleteFolderDialog({ state }: { state: CannotDeleteState }) {
  return (
    <Dialog
      title={`${state.name} can’t be deleted`}
      onClose={state.onClose}
      footer={
        <NativeButton variant="secondary" onClick={state.onClose} data-dialog-focus>
          OK
        </NativeButton>
      }
    >
      <p>It holds {state.count} items. Only empty folders can be deleted.</p>
    </Dialog>
  );
}
