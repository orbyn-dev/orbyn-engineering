import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { refreshNeedsYou } from "../needsyou/useNeedsYou";
import { stepWatchApi, type WatchTarget } from "./api";
import { refreshStepWatches } from "./useStepWatches";

export type StepWatchSetupCloseReason = "cancel" | "saved";

function focusNowhereOrInside(container: HTMLElement | null): boolean {
  const active = document.activeElement;
  return (
    active === null ||
    active === document.body ||
    active === document.documentElement ||
    (container !== null && (active === container || container.contains(active)))
  );
}

export function StepWatchSetup({ target, close }: {
  target: WatchTarget;
  close(reason?: StepWatchSetupCloseReason, restoreFocus?: boolean): void;
}) {
  const read = useAsync(`watch-plan:${target.thread_id}`, (signal) => stepWatchApi.plan(target.thread_id, signal));
  const [choice, setChoice] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const boxRef = useRef<HTMLDivElement>(null);
  const reloadBtnRef = useRef<HTMLButtonElement>(null);
  const movedInitialFocusRef = useRef(false);
  const recoverFocusRef = useRef(false);
  const focusWatchCleanupRef = useRef<(() => void) | null>(null);

  useEffect(() => () => { focusWatchCleanupRef.current?.(); }, []);

  useLayoutEffect(() => {
    if (movedInitialFocusRef.current) return;
    const box = boxRef.current;
    if (!box) return;
    const active = document.activeElement;
    if (active !== null && active !== document.body && active !== box) {
      if (!recoverFocusRef.current || !box.contains(active)) {
        movedInitialFocusRef.current = true;
        recoverFocusRef.current = false;
        return;
      }
    }
    if ((read.error || error) && !read.refreshing && !busy) {
      const retryBtn = reloadBtnRef.current ?? box.querySelector<HTMLElement>("button:not(:disabled)");
      if (retryBtn) {
        movedInitialFocusRef.current = true;
        recoverFocusRef.current = false;
        retryBtn.focus({ preventScroll: true });
        return;
      }
    }
    if (read.status === "ready" && !read.refreshing && !busy) {
      const firstField = box.querySelector<HTMLElement>(
        'button:not(:disabled), select:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])',
      );
      if (firstField) {
        movedInitialFocusRef.current = true;
        recoverFocusRef.current = false;
        firstField.focus({ preventScroll: true });
        return;
      }
    }
    if (active === null || active === document.body) {
      box.focus({ preventScroll: true });
    }
  }, [read.status, read.error, read.refreshing, error, busy]);
  const plan = read.data?.plan;
  const open = plan?.steps.filter((step) => !step.completed) ?? [];
  const selected = open.find((step) => step.id === choice);
  async function save() {
    if (busy || read.status !== "ready" || (choice && !selected)) return;
    const box = boxRef.current;
    const activeAtStart = document.activeElement;
    const startedWithFocus =
      box !== null && activeAtStart !== null && (activeAtStart === box || box.contains(activeAtStart));
    let movedAway = false;
    const onFocusIn = (event: FocusEvent) => {
      const node = event.target;
      if (node instanceof Node && box && !box.contains(node)) movedAway = true;
    };
    focusWatchCleanupRef.current?.();
    if (startedWithFocus) {
      document.addEventListener("focusin", onFocusIn, true);
      focusWatchCleanupRef.current = () => {
        document.removeEventListener("focusin", onFocusIn, true);
        focusWatchCleanupRef.current = null;
      };
    }
    setBusy(true);
    setError("");
    try {
      await stepWatchApi.start(target, { step: selected && plan ? {
        source_thread_id: target.thread_id, plan_id: plan.id, revision: read.data.revision, step_id: selected.id,
      } : null });
      const stillHere = startedWithFocus && !movedAway && focusNowhereOrInside(boxRef.current);
      focusWatchCleanupRef.current?.();
      refreshStepWatches();
      refreshNeedsYou();
      close("saved", stillHere);
    } catch (failure) {
      const stillHere = startedWithFocus && !movedAway && focusNowhereOrInside(boxRef.current);
      focusWatchCleanupRef.current?.();
      setBusy(false);
      if (stillHere) {
        movedInitialFocusRef.current = false;
        recoverFocusRef.current = true;
      }
      setError(toFailure(failure).message);
    }
  }
  const retry = () => {
    movedInitialFocusRef.current = false;
    recoverFocusRef.current = true;
    setChoice("");
    setError("");
    void read.reload();
  };
  return <div ref={boxRef} tabIndex={-1} className="sw-box" role="group" aria-label={`Watch checks for PR #${target.number}`}>
    <strong>Set up watch</strong>
    <span>Read-only. No agent starts. Checks pause when this device sleeps or Orbyn quits.</span>
    {read.status === "loading" && <span role="status">Reading session plan…</span>}
    {read.status === "ready" && <>
      <label>Plan step
        <NativeSelect
          ariaLabel="Plan step"
          options={[
            { value: "", label: "Checks only" },
            ...open.map((step) => ({ value: step.id, label: step.title })),
          ]}
          value={choice}
          onChange={setChoice}
          disabled={busy || read.refreshing}
        />
      </label>
      {plan && <span>{plan.title} · Revision {read.data.revision}</span>}
    </>}
    {(read.error || error) && <div role="alert">{read.error?.message || error} <Button ref={reloadBtnRef} small onClick={retry}>Reload plan</Button></div>}
    <div className="sw-actions">
      <Button small tone="primary" busy={busy} disabled={busy || read.status !== "ready" || read.refreshing} onClick={() => void save()}>
        {selected ? "Watch this step" : "Watch checks"}
      </Button>
      <Button small disabled={busy} onClick={() => close("cancel", focusNowhereOrInside(boxRef.current))}>Cancel</Button>
    </div>
  </div>;
}
