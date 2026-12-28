import { Info } from "lucide-react";
import { useEffect, useRef } from "react";
import { unmanagedNoticeText } from "../../product/engines/unmanaged";
import { Button } from "../../ui/controls";

/**
 * The inline card above the composer, drawn before an engine that never asks runs for the first time. Continue is the one
 * write (the notice's acknowledgement); Choose another engine is not a cancel and writes nothing. Drawing it stores nothing.
 */
export function NoticeCard({ engineId, engineName, busy, onContinue, onChoose }: { engineId: string; engineName: string; busy: boolean; onContinue(): void; onChoose(button: HTMLElement): void }) {
  const primaryRef = useRef<HTMLButtonElement>(null);
  const wasBusy = useRef(busy);

  useEffect(() => {
    const primary = primaryRef.current;
    if (!primary || primary.disabled) return;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement || primary.closest("form")?.contains(active)) {
      primary.focus({ preventScroll: true });
    }
  }, []);

  useEffect(() => {
    const finished = wasBusy.current && !busy;
    wasBusy.current = busy;
    if (!finished) return;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement) {
      const primary = primaryRef.current;
      if (primary && !primary.disabled) primary.focus({ preventScroll: true });
    }
  }, [busy]);

  return (
    <div className="ct-notice" role="group" aria-label={`Before the first ${engineName} run`}>
      <Info size={16} aria-hidden />
      <div className="ct-notice-body">
        <span>{unmanagedNoticeText(engineId, engineName)}</span>
        <span className="ct-notice-actions">
          <Button ref={primaryRef} small tone="primary" busy={busy} onClick={onContinue}>Continue</Button>
          <Button small tone="quiet" disabled={busy} onClick={(event) => onChoose(event.currentTarget)}>Choose another engine</Button>
        </span>
      </div>
    </div>
  );
}
