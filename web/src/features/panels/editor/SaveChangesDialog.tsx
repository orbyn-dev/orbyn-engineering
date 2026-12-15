import { useEffect } from "react";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";

/**
 * editor-close-confirm: closing a file with unsaved changes asks once. Save is the default, the platform's modifier with Enter confirms it and Esc cancels.
 * With several unsaved files the caller asks again for each, naming the file.
 */
export function SaveChangesDialog({ path, saving, failed, onSave, onDiscard, onCancel }: { path: string; saving?: boolean; failed?: boolean; onSave(): void; onDiscard(): void; onCancel(): void }) {
  const name = path.split("/").at(-1) ?? path;
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!saving && event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
        event.preventDefault();
        onSave();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [onSave, saving]);
  return (
    <Dialog
      title={`Save changes to ${name}?`}
      onClose={onCancel}
      busy={saving}
      footer={
        <>
          <Button tone="quiet" disabled={saving} onClick={onCancel}>
            Cancel
          </Button>
          <Button tone="quiet" disabled={saving} onClick={onDiscard}>
            Don’t save
          </Button>
          <Button tone="primary" busy={saving} data-dialog-focus onClick={onSave}>
            Save
          </Button>
        </>
      }
    >
      {failed && <p role="alert">Couldn’t save this file. Cancel to review the problem in the editor.</p>}
      <p style={{ overflowWrap: "anywhere" }}>Your changes to {path} will be lost if you don’t save them.</p>
    </Dialog>
  );
}
