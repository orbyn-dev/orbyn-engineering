import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { toFailure } from "../../lib/useAsync";
import type { ButtonTone } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { NativeButton, type NativeButtonVariant } from "../../ui/native";

const VARIANT: Record<ButtonTone, NativeButtonVariant> = {
  primary: "primary",
  secondary: "secondary",
  quiet: "ghost",
  danger: "danger",
};

/**
 * A dialog for one write. One click on the confirm button is one write: the ref refuses a second click before the first
 * renders, `busy` blocks Escape, Cancel and the button while it runs, and a failure keeps the dialog open and says why.
 * Nothing runs on open, and nothing runs unless the person presses the confirm button.
 */
export function ActionDialog({ title, confirmLabel, cancelLabel = "Cancel", tone = "primary", disabled, cancelFocus, confirmHidden, className, fallbackFocus, onFailure, onConfirm, onClose, children }: {
  title: ReactNode;
  confirmLabel: string;
  cancelLabel?: string;
  tone?: ButtonTone;
  disabled?: boolean;
  cancelFocus?: boolean;
  /** The write is not this page's to make (a `Person` route with no person key): the dialog says why and offers only the way out. */
  confirmHidden?: boolean;
  className?: string;
  fallbackFocus?: () => HTMLElement | null;
  /** Returns `true` when the caller shows the failure beside a specific field instead of the dialog's footer error line. */
  onFailure?(failure: unknown): boolean;
  onConfirm(): Promise<void>;
  onClose(): void;
  children: ReactNode;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const running = useRef(false);
  const cancelRef = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    if (cancelFocus) cancelRef.current?.focus();
  }, [cancelFocus]);
  const confirm = async () => {
    if (running.current || disabled) return;
    running.current = true;
    setBusy(true);
    setError(null);
    try {
      await onConfirm();
      onClose();
    } catch (failure) {
      if (!onFailure?.(failure)) setError(toFailure(failure).message);
      running.current = false;
      setBusy(false);
    }
  };
  return (
    <Dialog
      title={title}
      busy={busy}
      onClose={onClose}
      fallbackFocus={fallbackFocus}
      className={["repos-dialog", className ?? ""].filter(Boolean).join(" ")}
      footer={<>
        <NativeButton ref={cancelRef} onClick={onClose} disabled={busy} data-dialog-focus={cancelFocus || undefined}>{cancelLabel}</NativeButton>
        {confirmHidden ? null : <NativeButton variant={VARIANT[tone]} busy={busy} disabled={disabled} onClick={() => void confirm()}>{confirmLabel}</NativeButton>}
      </>}
    >
      {children}
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}
