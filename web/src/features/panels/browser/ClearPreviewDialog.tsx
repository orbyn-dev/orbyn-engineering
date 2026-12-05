import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";

/** What a clear removes from the preview's browser profile. */
export type ClearKind = "cookies" | "cache";

const COPY: Record<ClearKind, { title: string; body: string; action: string }> = {
  cookies: {
    title: "Clear cookies for this preview?",
    body: "The page signs out and forgets what it stored in this browser profile. Other profiles and your own browser are not touched. The page reloads.",
    action: "Clear cookies",
  },
  cache: {
    title: "Clear cache for this preview?",
    body: "The page reloads without stored files from this browser profile. Other profiles and your own browser are not touched.",
    action: "Clear cache",
  },
};

/** The word a toast uses for what was cleared. */
export const clearedName = (kind: ClearKind) => (kind === "cookies" ? "Cookies" : "Cache");

/** The confirmation before a Preview's cookies or cache are cleared (`preview-more-clear-confirm`). Cancel sends nothing; the dialog holds while the clear runs. */
export function ClearPreviewDialog({ kind, busy, onCancel, onConfirm }: { kind: ClearKind; busy: boolean; onCancel(): void; onConfirm(): void }) {
  const copy = COPY[kind];
  return (
    <Dialog
      title={copy.title}
      busy={busy}
      onClose={onCancel}
      footer={
        <>
          <Button small onClick={onCancel} disabled={busy} data-dialog-focus>
            Cancel
          </Button>
          <Button small tone="primary" busy={busy} onClick={onConfirm}>
            {copy.action}
          </Button>
        </>
      }
    >
      <p>{copy.body}</p>
    </Dialog>
  );
}
