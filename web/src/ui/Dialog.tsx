import { useId, useLayoutEffect, useRef, useState, type DialogHTMLAttributes, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import { toFailure } from "../lib/useAsync";
import { X } from "lucide-react";
import { Button, IconButton, type ButtonTone } from "./controls";
import { tabbables } from "./focusReturn";
import { viewportBounds } from "./usePopover";

type DialogProps = Omit<DialogHTMLAttributes<HTMLDialogElement>, "title" | "onClose"> & {
  title: ReactNode;
  /** Optional secondary line rendered inside the fixed header below the title so scrolling never clips it. */
  subtitle?: ReactNode;
  /** Explicit dialog element id, for a trigger's aria-controls. */
  id?: string;
  /** Ids of the visible explainer rows that describe this dialog. */
  describedBy?: string;
  onClose(): void;
  /** Blocks Escape and Close while a write is in flight. */
  busy?: boolean;
  /** Shows the header Close button even when footer actions are present. */
  showClose?: boolean;
  /** Extra classes on the dialog element, for a surface wider than a form. */
  className?: string;
  /** Allows backdrop click-to-close even when the dialog holds a search input or footer. */
  dismissOnBackdrop?: boolean;
  /** Optional fallback focus target when the original opener unmounted or is unusable on close. */
  fallbackFocus?: () => HTMLElement | null;
  children: ReactNode;
  footer?: ReactNode;
};

const TEXT_FIELD = 'textarea, [contenteditable=""], [contenteditable="true"], input:not([type="checkbox"], [type="radio"], [type="button"], [type="submit"], [type="reset"], [type="range"], [type="color"], [type="file"], [type="hidden"])';
const holdsTextField = (dialog: HTMLElement) => dialog.querySelector(TEXT_FIELD) !== null;

/** A connected, rendered element that can take focus back when its dialog closes. */
const usable = (element: HTMLElement | null): element is HTMLElement => {
  if (!element || !element.isConnected) return false;
  if (element === document.body || element === document.documentElement) return false;
  if (element.matches(":disabled")) return false;
  if (element.closest("[inert], [hidden]")) return false;
  const style = getComputedStyle(element);
  return style.display !== "none" && style.visibility !== "hidden";
};

/**
 * A native modal: the top layer owns focus containment and Escape. With no footer
 * there is nothing to dismiss it, so the header carries Close and a tap on the
 * backdrop closes it, unless it holds a text field. A dialog with footer actions has neither.
 */
export function Dialog({ title, subtitle, id, describedBy, onClose, busy, showClose, className, dismissOnBackdrop, fallbackFocus, children, footer, ...rest }: DialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const mounted = useRef(false);
  const openerRef = useRef<HTMLElement | null>(null);
  const fallbackFocusRef = useRef(fallbackFocus);
  fallbackFocusRef.current = fallbackFocus;
  const titleId = useId();
  const hasClose = showClose ?? !footer;

  useLayoutEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    mounted.current = true;
    const syncScale = () => {
      document.documentElement.style.setProperty("--ui-scale", String(viewportBounds().scale));
    };
    syncScale();
    if (!dialog.open) {
      openerRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      dialog.showModal();
      // One deterministic initial focus: an explicit target, an autofocus field, else the first tabbable
      // (the header Close on a footerless dialog, the first field on a form).
      const preferred = dialog.querySelector<HTMLElement>("[data-dialog-focus], [autofocus]");
      if (preferred) preferred.focus();
      else tabbables(dialog)[0]?.focus();
    }
    window.addEventListener("resize", syncScale);
    window.visualViewport?.addEventListener("resize", syncScale);
    return () => {
      window.removeEventListener("resize", syncScale);
      window.visualViewport?.removeEventListener("resize", syncScale);
      mounted.current = false;
      // StrictMode tears down and re-runs layout effects synchronously on the same <dialog>;
      // closing immediately would blur the auto-focused first field and fire premature validation.
      queueMicrotask(() => {
        if (mounted.current) return;
        if (dialog.open) dialog.close();
        const active = document.activeElement;
        if (active && active !== document.body && active !== document.documentElement && active !== dialog && !dialog.contains(active)) return;
        const opener = openerRef.current;
        const fallback = usable(opener) ? null : (fallbackFocusRef.current?.() ?? null);
        const target = usable(opener) ? opener : usable(fallback) ? fallback : document.querySelector<HTMLElement>("[data-page-title]");
        target?.focus();
      });
    };
  }, []);

  const keepFocusInside = (event: ReactKeyboardEvent<HTMLDialogElement>) => {
    if (event.key !== "Tab") return;
    const dialog = ref.current;
    if (!dialog) return;
    // A nested modal owns its own Tab cycle; its events bubble through the page, not through this dialog.
    const owner = event.target instanceof Element ? event.target.closest("dialog[open]") : null;
    if (owner && owner !== dialog) return;
    const items = tabbables(dialog);
    if (items.length === 0) {
      event.preventDefault();
      return;
    }
    const first = items[0]!;
    const last = items[items.length - 1]!;
    const active = document.activeElement;
    // Wrap directly at the ends instead of letting the native modal step onto document/body for one stop.
    if (event.shiftKey) {
      if (active === first || !dialog.contains(active)) {
        event.preventDefault();
        last.focus();
      }
    } else if (active === last || !dialog.contains(active)) {
      event.preventDefault();
      first.focus();
    }
  };

  return (
    <dialog
      ref={ref}
      id={id}
      {...rest}
      className={["dialog", className ?? ""].filter(Boolean).join(" ")}
      aria-labelledby={rest["aria-label"] ? undefined : titleId}
      aria-describedby={describedBy}
      aria-busy={busy || undefined}
      onKeyDown={keepFocusInside}
      onCancel={(event) => {
        // React bubbles a nested modal's native cancel to its parent dialog.
        if (event.target !== event.currentTarget) return;
        event.preventDefault();
        if (!busy) onClose();
      }}
      onClick={(event) => {
        // Only the backdrop reports the dialog itself as the target.
        // A footerless dialog holding a text field keeps what was typed: only Escape or Close ends it, unless dismissOnBackdrop opts in.
        const allowBackdrop = dismissOnBackdrop ?? (!footer && !holdsTextField(event.currentTarget));
        if (allowBackdrop && !busy && event.target === event.currentTarget) onClose();
      }}
    >
      <header className="dialog-head">
        {subtitle ? (
          <div className="dialog-head-copy">
            <h2 id={titleId}>{title}</h2>
            <div className="dialog-subtitle">{subtitle}</div>
          </div>
        ) : (
          <h2 id={titleId}>{title}</h2>
        )}
        {hasClose ? (
          <IconButton label="Close" onClick={onClose} disabled={busy}>
            <X size={16} aria-hidden />
          </IconButton>
        ) : null}
      </header>
      <div className="dialog-body">{children}</div>
      {footer ? <footer className="dialog-foot">{footer}</footer> : null}
    </dialog>
  );
}

interface ConfirmProps {
  title: ReactNode;
  children: ReactNode;
  confirmLabel: string;
  /** Cancel/dismiss label; defaults to Cancel. */
  cancelLabel?: string;
  cancelTone?: ButtonTone;
  tone?: ButtonTone;
  confirmDisabled?: boolean;
  /** `onConfirm` decides when to close, as a multi-step confirm does. */
  keepOpen?: boolean;
  /** Cancel takes focus, for a confirm that should not be one keystroke from done. */
  cancelFocus?: boolean;
  /** Extra classes on the dialog element, for a surface wider than a form. */
  className?: string;
  /** Optional fallback focus target when the original opener unmounted or is unusable on close. */
  fallbackFocus?: () => HTMLElement | null;
  onConfirm(): Promise<void>;
  onClose(): void;
}

export function ConfirmDialog({
  title,
  children,
  confirmLabel,
  cancelLabel = "Cancel",
  cancelTone = "secondary",
  tone = "primary",
  confirmDisabled,
  keepOpen,
  cancelFocus,
  className,
  fallbackFocus,
  onConfirm,
  onClose,
}: ConfirmProps) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const confirm = async () => {
    setBusy(true);
    setError(null);
    try {
      await onConfirm();
      if (!keepOpen) onClose();
      else setBusy(false);
    } catch (failure) {
      setError(toFailure(failure).message);
      setBusy(false);
    }
  };
  return (
    <Dialog
      title={title}
      onClose={onClose}
      busy={busy}
      className={className}
      fallbackFocus={fallbackFocus}
      footer={
        <>
          <Button tone={cancelTone} onClick={onClose} disabled={busy} data-dialog-focus={cancelFocus || undefined}>
            {cancelLabel}
          </Button>
          <Button tone={tone} busy={busy} disabled={confirmDisabled} onClick={() => void confirm()}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      {children}
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
    </Dialog>
  );
}
