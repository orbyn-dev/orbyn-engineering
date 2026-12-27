import { CircleAlert } from "lucide-react";
import { useEffect, useRef } from "react";
import { askBeforeFollowOn } from "../../product/engines/unmanaged";
import { Button } from "../../ui/controls";

/**
 * The inline card above the composer when a run start is refused because the saved mode needs approvals the engine never asks.
 * The words are the frame's, not the service's: the service's sentence is display data and is not drawn. Run this thread without
 * approvals is the one write (a one-turn override, never remembered); Choose another engine writes nothing.
 */
export function ModeRefusedCard({ engineId, engineName, modeName, busy, onRun, onChoose }: { engineId: string; engineName: string; modeName: string; busy: boolean; onRun(): void; onChoose(button: HTMLElement): void }) {
  const primaryRef = useRef<HTMLButtonElement>(null);
  const wasBusy = useRef(busy);
  const sentence = askBeforeFollowOn(engineId, engineName, "so it can’t run where approvals are required.", "It can’t run where approvals are required.");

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
    <div className="ct-notice" role="group" aria-label={`${engineName} can’t start in ${modeName} mode`}>
      <CircleAlert size={16} aria-hidden />
      <div className="ct-notice-body">
        <strong>{engineName} can’t start in {modeName} mode</strong>
        <span>{sentence}</span>
        <span className="ct-quiet">Applies to this thread only.</span>
        <span className="ct-notice-actions">
          <Button ref={primaryRef} small tone="primary" busy={busy} onClick={onRun}>Run this thread without approvals</Button>
          <Button small tone="quiet" disabled={busy} onClick={(event) => onChoose(event.currentTarget)}>Choose another engine</Button>
        </span>
      </div>
    </div>
  );
}
