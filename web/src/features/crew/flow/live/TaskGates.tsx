import type { FlowGateProvenanceRow } from "../../../../generated/FlowGateProvenanceRow";
import type { FlowTaskGates } from "../../../../generated/FlowTaskGates";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
import { Ic, type FlowIconName } from "../icons";
import { decidedBy, gateBlocks, gateDecisionWord, gateStageWord, shortCommit, when } from "./model";
import { useRefresh, useTaskGates } from "./useFlow";
// The gates frame's own card rules: the shared design's card classes and the Flow frame CSS the sample draws them with.
import "../../shared/design.css";
import "../flow.css";
import "./flow-live.css";

/** The design's mark for who decided a gate: the machine, a confirmed finding or the person. */
const DECIDER_ICON: Record<string, FlowIconName> = {
  code: "cpu",
  finding: "bug",
  confirmed_finding: "bug",
  person: "user",
};

/**
 * The gates view of one Flow task (Crew Designs, frame `flow-gates`): one card per gate provenance row served by
 * `GET /api/crew/flow/tasks/{id}/gates`, titled by its stage and outcome, showing the rule name, decider (`code`,
 * `finding`, or `person`), 7-char commit short SHA, reviewer lane when present, decision time, and H1-gated reason
 * (shown only once `finished == true`). Read only: nothing is written.
 */
export function TaskGates({ id, name, onBack }: { id: string; name?: string; onBack(): void }) {
  const read = useTaskGates(id);
  useRefresh(read.refreshQuietly, read.status !== "ready" || Boolean(read.data?.finished));
  const missing = read.error?.status === 404;
  return (
    <section className="fv-body fv-zoom" aria-label="Gates">
      <div className="fv-crumb">
        <Button small onClick={onBack}>Task</Button>
        <h2 tabIndex={-1} data-page-title>Gates</h2>
        {name ? <span className="fv-muted">{name}</span> : null}
      </div>
      {read.status === "loading" ? <Loading label="Reading the task’s gates" rows={3} /> : null}
      {read.status === "error" && !read.data ? (
        missing ? (
          <>
            <Empty title="This service has no gates read" />
            <p className="fv-muted">Gate decisions are not available for this task.</p>
          </>
        ) : (
          <ErrorState title="Can’t read this task’s gates" failure={read.error} onRetry={() => void read.reload()} />
        )
      ) : null}
      {read.data ? <GatesBody read={read.data} /> : null}
    </section>
  );
}

/** The frame's cards, one per gate the read serves. A reason is drawn only when `read.finished` is true. */
function GatesBody({ read }: { read: FlowTaskGates }) {
  return (
    <>
      {read.truncated ? <p className="fv-note" role="note">A list of this task was cut at its cap; the newest are shown.</p> : null}
      {read.gates.length === 0 ? (
        <p className="fv-muted">No gate decisions yet.</p>
      ) : (
        <div className="fv-gates-cards">
          {read.gates.map((gate, at) => (
            <GateCard key={`${gate.stage}:${gate.at}:${at}`} gate={gate} finished={read.finished} />
          ))}
        </div>
      )}
    </>
  );
}

/** One served gate provenance card: mark, stage and outcome, rule, decider, 7-char commit, lane, reason, and time. */
function GateCard({ gate, finished }: { gate: FlowGateProvenanceRow; finished: boolean }) {
  return (
    <div className={gateBlocks(gate.outcome) ? "cx-fbx cx-red" : "cx-fbx"}>
      <div className="fv-gate-head">
        <span className="cx-fgt cx-done"><Ic n={DECIDER_ICON[gate.decider] ?? "gate"} sm /></span>
        <h6>{gateStageWord(gate.stage)} → {gateDecisionWord(gate.outcome)}</h6>
      </div>
      {finished && gate.reason ? <p className="fv-gate-reason">{gate.reason}</p> : null}
      <div className="cx-fkv">
        <span>Rule</span>
        <b>{gate.rule}</b>
        <span>Decided by</span>
        <b>{decidedBy(gate)}</b>
        {gate.commit ? (
          <>
            <span>Commit</span>
            <code className="fv-path">{shortCommit(gate.commit)}</code>
          </>
        ) : null}
        {gate.lane ? (
          <>
            <span>Lane</span>
            <b>{gate.lane}</b>
          </>
        ) : null}
        <span>At</span>
        <b>{when(gate.at)}</b>
      </div>
    </div>
  );
}
