import { useState } from "react";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { refreshNeedsYou } from "../needsyou/useNeedsYou";
import { stepWatchApi, type WatchTarget } from "./api";
import { refreshStepWatches } from "./useStepWatches";

export function StepWatchSetup({ target, close }: { target: WatchTarget; close(): void }) {
  const read = useAsync(`watch-plan:${target.thread_id}`, (signal) => stepWatchApi.plan(target.thread_id, signal));
  const [choice, setChoice] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const plan = read.data?.plan;
  const open = plan?.steps.filter((step) => !step.completed) ?? [];
  const selected = open.find((step) => step.id === choice);
  async function save() {
    if (busy || read.status !== "ready" || (choice && !selected)) return;
    setBusy(true);
    setError("");
    try {
      await stepWatchApi.start(target, { step: selected && plan ? {
        source_thread_id: target.thread_id, plan_id: plan.id, revision: read.data.revision, step_id: selected.id,
      } : null });
      refreshStepWatches();
      refreshNeedsYou();
      close();
    } catch (failure) {
      setBusy(false);
      setError(toFailure(failure).message);
    }
  }
  const retry = () => { setChoice(""); setError(""); void read.reload(); };
  return <div className="sw-box" role="group" aria-label={`Watch checks for PR #${target.number}`}>
    <strong>Watch this step</strong>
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
    {(read.error || error) && <div role="alert">{read.error?.message || error} <Button small onClick={retry}>Reload plan</Button></div>}
    <div className="sw-actions">
      <Button small tone="primary" busy={busy} disabled={busy || read.status !== "ready" || read.refreshing} onClick={() => void save()}>
        {selected ? "Watch this step" : "Watch checks"}
      </Button>
      <Button small disabled={busy} onClick={close}>Cancel</Button>
    </div>
  </div>;
}
