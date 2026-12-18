import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import { Button } from "../../../../ui/controls";
import { G4_STOP_COPY, PROJECTION_CHIP, policyView, stopLabelOf } from "./continuityCopy";

/**
 * Pass 642 `crew-cancelled`: a cancelled Crew run keeps its recorded work. The live human-stop label
 * needs a closed code or an in-session observation; otherwise show generic Stopped with the reload caveat.
 */
export function StoppedRunCard({
  policy,
  targetName = "Builder",
  liveHumanStop = false,
  stopCode = null,
  onReviewChanges,
  onViewChecks,
}: {
  policy?: CrewPolicyRead | null;
  targetName?: string;
  liveHumanStop?: boolean;
  stopCode?: "stopped_by_you" | "stopped" | null;
  onReviewChanges?: () => void;
  onViewChecks?: () => void;
}) {
  const pv = policyView(policy);
  const label = stopLabelOf(stopCode, { liveHumanStop });
  // A closed `stopped_by_you` code is distinguishable on reload and needs no live-only caveat.
  const closedHuman = stopCode === "stopped_by_you";
  const caveat = closedHuman
    ? null
    : label.liveHumanStop
      ? "live; after reload a bare Stopped is not distinguishable without a closed cause"
      : "after reload a bare Stopped is not distinguishable without a closed cause";
  const policyLine = pv.known
    ? pv.effective === "continuous" ? "Policy: Continuous · no turn limit" : pv.policyLine
    : "Policy: Unknown";
  return (
    <section
      className="cng-cancelled"
      role="status"
      aria-label="Stopped run · Changes kept"
      data-run-state="stopped-changes-kept"
      data-stop-caveat="true"
    >
      <div className="cng-cancelled-head">
        <strong>Stopped · Changes kept</strong>
      </div>
      <p>
        <b>Stop label:</b> {label.label}{caveat ? ` (${caveat})` : ""}. {G4_STOP_COPY} {targetName} stopped before verification. The local edits are still in your checkout. Nothing is marked verified.
      </p>
      <p>{policyLine} <small>({PROJECTION_CHIP})</small></p>
      <div className="cng-actions">
        {onReviewChanges ? <Button small tone="secondary" onClick={onReviewChanges}>Review changes</Button> : null}
        {onViewChecks ? <Button small tone="quiet" onClick={onViewChecks}>View checks</Button> : null}
      </div>
    </section>
  );
}
