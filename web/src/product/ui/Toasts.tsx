import { Check, Copy, Loader2, X } from "lucide-react";
import type { ReactNode } from "react";
import { useUi, type ToastKind } from "../state/ui";
import { Button } from "../../ui/controls";

function ToastIcon({ kind }: { kind?: ToastKind }) {
  switch (kind) {
    case "needs":
      return <span className="toast-dot" aria-hidden />;
    case "done":
      return <Check size={13} aria-hidden />;
    case "failed":
      return <X size={13} className="toast-failed" aria-hidden />;
    case "copied":
      return <Copy size={13} aria-hidden />;
    default:
      return null;
  }
}

const isHovered = (el: HTMLElement) => { try { return el.matches(":hover"); } catch { return false; } };

/** Brief confirmations. Persistent state stays in the view it belongs to. `lead`
 * renders first in the stack, for a caller's own prompt. */
export function Toasts({ lead }: { lead?: ReactNode }) {
  const toasts = useUi((state) => state.toasts);
  const { dismissToast, pauseToast, resumeToast } = useUi.getState();
  return (
    <div className="toasts" role="status" aria-live="polite">
      {lead}
      {toasts.map((toast) => {
        const failed = toast.kind === "failed";
        const onLeave = (el: HTMLElement) => { if (!el.contains(document.activeElement)) resumeToast(toast.id); };
        return (
          <div key={toast.id} className="toast" role={failed ? "alert" : undefined} aria-live={failed ? "assertive" : undefined}
            onPointerEnter={() => pauseToast(toast.id)} onMouseEnter={() => pauseToast(toast.id)}
            onPointerLeave={(e) => onLeave(e.currentTarget)} onMouseLeave={(e) => onLeave(e.currentTarget)}
            onFocus={() => pauseToast(toast.id)}
            onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget as Node | null) && !isHovered(e.currentTarget)) resumeToast(toast.id); }}>
            {toast.busy ? <Loader2 size={13} className="spin" aria-hidden /> : <ToastIcon kind={toast.kind} />}
            <span className="toast-text">{toast.text}</span>
            {toast.action ? (
              <Button small tone="quiet" className="toast-action" onClick={() => { toast.action?.run(); dismissToast(toast.id); }}>{toast.action.label}</Button>
            ) : null}
            <button type="button" className="toast-close" aria-label={`Dismiss ${toast.text}`} onClick={() => dismissToast(toast.id)}>×</button>
          </div>
        );
      })}
    </div>
  );
}
