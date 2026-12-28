import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { StepWatch } from "../../../generated/StepWatch";
import { Button } from "../../../ui/controls";
import type { WatchTarget } from "./api";
import { StepWatchCard } from "./StepWatchCard";
import { StepWatchSetup, type StepWatchSetupCloseReason } from "./StepWatchSetup";
import { useStepWatches } from "./useStepWatches";

const FOCUSABLE = 'button:not(:disabled), a[href], input:not(:disabled), select:not(:disabled), [tabindex]:not([tabindex="-1"])';

function focusNowhereOrIn(container: HTMLElement | null): boolean {
  const active = document.activeElement;
  return (
    active === null ||
    active === document.body ||
    active === document.documentElement ||
    (container !== null && (active === container || container.contains(active)))
  );
}

export function PullStepWatch({ target, watch, legacy, offline }: {
  target: WatchTarget; watch?: StepWatch; legacy: boolean; offline: boolean;
}) {
  const [editing, setEditing] = useState(false);
  const containerRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const pendingFocusRef = useRef<"cancel" | "created" | "stopped" | null>(null);
  const outsideWatchCleanupRef = useRef<(() => void) | null>(null);

  const clearPendingFocus = useCallback(() => {
    pendingFocusRef.current = null;
    outsideWatchCleanupRef.current?.();
  }, []);

  const armPendingFocus = useCallback((mode: "cancel" | "created" | "stopped") => {
    pendingFocusRef.current = mode;
    outsideWatchCleanupRef.current?.();
    if (mode === "cancel") return;
    const onFocusIn = (event: FocusEvent) => {
      const node = event.target;
      const box = containerRef.current;
      if (node instanceof Node && box && !box.contains(node)) {
        clearPendingFocus();
      }
    };
    document.addEventListener("focusin", onFocusIn, true);
    outsideWatchCleanupRef.current = () => {
      document.removeEventListener("focusin", onFocusIn, true);
      outsideWatchCleanupRef.current = null;
    };
  }, [clearPendingFocus]);

  useEffect(() => () => { outsideWatchCleanupRef.current?.(); }, []);

  useLayoutEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending || editing) return;
    const container = containerRef.current;
    if (!focusNowhereOrIn(container)) {
      clearPendingFocus();
      return;
    }
    if (pending === "cancel") {
      clearPendingFocus();
      if (triggerRef.current && !triggerRef.current.disabled) {
        triggerRef.current.focus({ preventScroll: true });
      }
      return;
    }
    if (pending === "created") {
      if (watch) {
        clearPendingFocus();
        const next =
          container?.querySelector<HTMLElement>(`.sw-actions ${FOCUSABLE}`) ??
          container?.querySelector<HTMLElement>(FOCUSABLE) ??
          null;
        next?.focus({ preventScroll: true });
      } else if (triggerRef.current && !triggerRef.current.disabled) {
        triggerRef.current.focus({ preventScroll: true });
      }
      return;
    }
    if (pending === "stopped" && !watch) {
      clearPendingFocus();
      if (triggerRef.current && !triggerRef.current.disabled) {
        triggerRef.current.focus({ preventScroll: true });
      } else {
        const row = container?.closest<HTMLElement>(".pr-row");
        row?.querySelector<HTMLElement>(FOCUSABLE)?.focus({ preventScroll: true });
      }
    }
  }, [editing, watch, legacy, offline, clearPendingFocus]);

  const handleSetupClose = (reason?: StepWatchSetupCloseReason, restoreFocus = true) => {
    if (reason === "saved") {
      if (restoreFocus) armPendingFocus("created");
      else clearPendingFocus();
    } else if (restoreFocus) {
      armPendingFocus("cancel");
    } else {
      clearPendingFocus();
    }
    setEditing(false);
  };

  return <div ref={containerRef} className="pr-step-watch">
    {watch ? <StepWatchCard watch={watch} inThread onStopSuccess={() => armPendingFocus("stopped")} /> :
      editing && !legacy ? <StepWatchSetup target={target} close={handleSetupClose} /> :
        <>
          <Button ref={triggerRef} small tone="quiet" disabled={legacy || offline} onClick={() => setEditing(true)}>Watch this step</Button>
          {legacy && <span className="muted">Turn off Watch before watching checks only.</span>}
        </>}
  </div>;
}

export function StepWatchHistory({ project }: { project: string }) {
  const read = useStepWatches(project);
  const cards = read.data?.filter((watch) => watch.project_id === project) ?? [];
  if (!read.error && !cards.length) return null;
  return <section className="sw-history" aria-label="Watched checks">
    <strong>Watched checks</strong>
    {read.error && <div role="alert">Couldn’t refresh watched checks. <Button small onClick={read.reload}>Retry</Button></div>}
    {cards.map((watch) => <StepWatchCard key={watch.id} watch={watch} />)}
  </section>;
}
