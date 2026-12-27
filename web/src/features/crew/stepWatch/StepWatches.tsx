import { useLayoutEffect, useRef, useState } from "react";
import type { StepWatch } from "../../../generated/StepWatch";
import { Button } from "../../../ui/controls";
import type { WatchTarget } from "./api";
import { StepWatchCard } from "./StepWatchCard";
import { StepWatchSetup } from "./StepWatchSetup";
import { useStepWatches } from "./useStepWatches";

export function PullStepWatch({ target, watch, legacy, offline }: {
  target: WatchTarget; watch?: StepWatch; legacy: boolean; offline: boolean;
}) {
  const [editing, setEditing] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const returnFocusRef = useRef(false);

  useLayoutEffect(() => {
    if (editing || !returnFocusRef.current) return;
    returnFocusRef.current = false;
    const active = document.activeElement;
    if (active !== null && active !== document.body) return;
    triggerRef.current?.focus({ preventScroll: true });
  }, [editing, watch, legacy]);

  return <div className="pr-step-watch">
    {watch ? <StepWatchCard watch={watch} inThread /> :
      editing && !legacy ? <StepWatchSetup target={target} close={() => { returnFocusRef.current = true; setEditing(false); }} /> :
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
