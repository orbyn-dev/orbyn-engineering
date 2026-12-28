import { useEffect, useId, useRef, useState } from "react";
import type { CrewGoal } from "../../../generated/CrewGoal";
import { Segmented } from "../../../ui/Segmented";
import {
  PARALLEL_UNIT_LABELS,
  attemptBars,
  classifyParallelState,
  goalLabels,
  goalRecovery,
  goalRows,
  goalTime,
  goalWindow,
  hasRecordedEvidence,
  rowTimelineSummary,
  type GoalRow,
} from "./goalRows";

function attemptText(row: GoalRow) {
  const attempt = row.latest;
  if (!attempt) return row.waitingFor.length ? "Waiting for " + row.waitingFor.map((step) => step.title).join(", ") : "No attempt yet";
  return attempt.wait_reason || attempt.reason;
}

function rowParallelState(row: GoalRow) {
  return classifyParallelState({
    kind: row.step.kind,
    state: row.latest?.state ?? (row.waitingFor.length > 0 ? "waiting" : "queued"),
    waitingOnCount: row.waitingFor.length,
    evidence: row.latest?.evidence,
    superseded: Boolean(row.latest?.superseded_at),
  });
}

export function GoalDetails({ row, stepTitles }: { row: GoalRow; stepTitles: ReadonlyMap<string, string> }) {
  const unitState = rowParallelState(row);
  const unitLabel = PARALLEL_UNIT_LABELS[unitState];
  const dependsTitles = row.step.depends_on.map((dep) => stepTitles.get(dep) ?? dep);
  const recovery = goalRecovery(row.attempts);
  return (
    <>
      <div className="cg-detail-head">
        <strong>{row.step.title}{row.state !== "unknown" && ` · ${goalLabels[row.state] ?? row.state}`}</strong>
        <span className="cg-state-pill" data-parallel-state={unitState}>{unitLabel}</span>
      </div>
      {dependsTitles.length > 0 && (
        <p className="cg-detail-dep">
          <strong>Depends on</strong> · {dependsTitles.join(", ")}
        </p>
      )}
      {row.attempts.length === 0 && <p>{attemptText(row)}</p>}
      {row.attempts.length > 0 && row.waitingFor.length > 0 && (
        <p>Needs {row.waitingFor.map((step) => step.title).join(", ")}</p>
      )}
      {recovery === "restart" && (
        <p className="cg-recovery-note" data-restart-recovery="true">
          Restart recovery · Attempt {row.attempts.length} passed.
        </p>
      )}
      {recovery === "retry" && (
        <p className="cg-recovery-note" data-retry-recovery="true">
          Recovered after retry · Attempt {row.attempts.length} passed.
        </p>
      )}
      {row.attempts.map((attempt, index) => {
        const attemptParallel = classifyParallelState({
          kind: row.step.kind,
          state: attempt.state,
          evidence: attempt.evidence,
          superseded: Boolean(attempt.superseded_at),
        });
        const evidenceRecorded = hasRecordedEvidence(attempt.evidence);
        return (
          <div className="cg-attempt" key={attempt.task_id}>
            <div className="cg-attempt-head">
              <b>Attempt {index + 1} · {attempt.bot_name}{attempt.state !== "unknown" && ` · ${goalLabels[attempt.state] ?? attempt.state}`}</b>
              <span className="cg-state-pill" data-parallel-state={attemptParallel}>
                {PARALLEL_UNIT_LABELS[attemptParallel]}
              </span>
            </div>
            {(attempt.provider || attempt.model || attempt.effort) && (
              <small>{[attempt.provider, attempt.model, attempt.effort && attempt.effort + " effort"].filter(Boolean).join(" · ")}</small>
            )}
            {attempt.wait_reason && <strong>{attempt.wait_reason}</strong>}
            <span>{attempt.reason}</span>
            <small>
              Queued <time dateTime={attempt.queued_at}>{goalTime(attempt.queued_at)}</time>
              {attempt.started_at && <> · Started <time dateTime={attempt.started_at}>{goalTime(attempt.started_at)}</time></>}
              {attempt.ended_at && <> · Ended <time dateTime={attempt.ended_at}>{goalTime(attempt.ended_at)}</time></>}
            </small>
            {attempt.state === "interrupted" && (
              <span className="cg-recovery-note">Interrupted · recorded changes and receipts are preserved for reconciliation.</span>
            )}
            {attempt.superseded_at && (
              <span>Outdated after a later change.{attempt === row.latest && " A fresh result is needed."}</span>
            )}
            {evidenceRecorded ? (
              <pre>{attempt.evidence}</pre>
            ) : attempt.state === "succeeded" && !attempt.superseded_at ? (
              <small className="cg-unknown-evidence" data-evidence-state="unknown">
                Unknown evidence · No verified result recorded for this attempt.
              </small>
            ) : null}
          </div>
        );
      })}
    </>
  );
}

export function CrewGoalRows({
  goal,
  stale = false,
  view: controlledView,
  onViewChange,
  hideViewSwitch = false,
  selectedStepId,
  onSelectStep,
}: {
  goal: CrewGoal;
  stale?: boolean;
  view?: "stages" | "timeline";
  onViewChange?: (next: "stages" | "timeline") => void;
  hideViewSwitch?: boolean;
  selectedStepId?: string | null;
  onSelectStep?: (stepId: string) => void;
}) {
  const [internalView, setInternalView] = useState<"stages" | "timeline">("stages");
  const [internalSelected, setInternalSelected] = useState<string>();
  const view = controlledView ?? internalView;
  const setView = onViewChange ?? setInternalView;
  const selected = selectedStepId ?? internalSelected;
  const setSelected = (stepId: string | undefined) => {
    setInternalSelected(stepId);
    if (stepId) onSelectStep?.(stepId);
  };
  const [now, setNow] = useState(Date.now);
  const list = useRef<HTMLDivElement>(null);
  const detail = useRef<HTMLDivElement>(null);
  const id = useId();
  const rows = goalRows(goal, stale);
  const stepTitles = new Map(goal.plan.steps.map((step) => [step.id, step.title]));
  const active = rows.find((row) => row.step.id === selected) ?? rows[0];
  const timeline = view === "timeline";
  const live = !stale && (goal.state === "active" || goal.state === "paused") &&
    rows.some((row) => ["queued", "running", "recovering"].includes(row.state));
  useEffect(() => {
    if (!timeline || !live) return;
    setNow(Date.now());
    const tick = window.setInterval(() => {
      if (typeof document !== "undefined" && (document.hidden || list.current?.closest("[hidden]") || document.querySelector(".main-view[hidden]"))) return;
      setNow(Date.now());
    }, 5000);
    return () => window.clearInterval(tick);
  }, [live, timeline]);
  if (!active) return <p>Waiting for the lead’s plan.</p>;
  const range = goalWindow(goal, live ? now : Date.parse(goal.updated_at));
  const focusRow = () => list.current?.querySelector<HTMLButtonElement>('[aria-pressed="true"]')?.focus();
  return (
    <>
      {!hideViewSwitch && (
        <div className="cg-options">
          <Segmented<"stages" | "timeline">
            label="Parallel runs view"
            options={[{ value: "stages", label: "Stages" }, { value: "timeline", label: "Timeline" }]}
            value={view}
            onChange={setView}
          />
          <small>{timeline ? "Local time · Dashed bars show time in queue." : "Select a task for decisions and evidence."}</small>
        </div>
      )}
      <div className="cg-grid">
        <div className="cg-row cg-axis" aria-hidden="true">
          <span>Task and owner</span>
          {timeline ? (
            <span className="cg-times">
              {range ? <><span>{goalTime(new Date(range.start).toISOString())}</span><span>{goalTime(new Date(range.end).toISOString())}</span></> : "No intervals recorded"}
            </span>
          ) : <span className="cg-reason">Lead decision or prerequisite</span>}
          <span>Status</span>
        </div>
        <div ref={list} role="group" aria-label="Parallel run tasks">
          {rows.map((row, index) => {
            const { step, latest, attempts } = row;
            const unitState = rowParallelState(row);
            const unitLabel = PARALLEL_UNIT_LABELS[unitState];
            const segments = range ? attempts.flatMap((attempt) => attemptBars(attempt, range)) : [];
            const durationSummary = timeline && latest ? rowTimelineSummary(attempts, range?.end ?? null, live) : "";
            const durationId = durationSummary ? `${id}-dur-${index}` : undefined;
            return (
              <button
                className="cg-row"
                type="button"
                key={step.id}
                aria-pressed={active === row}
                aria-expanded={active === row}
                aria-controls={id}
                aria-describedby={durationId}
                data-worker-state={unitState}
                onClick={() => {
                  setSelected(step.id);
                  detail.current?.focus();
                }}
                onKeyDown={(event) => {
                  if (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Home" || event.key === "End") {
                    event.preventDefault();
                    const next =
                      event.key === "Home"
                        ? 0
                        : event.key === "End"
                          ? rows.length - 1
                          : (index + (event.key === "ArrowDown" ? 1 : -1) + rows.length) % rows.length;
                    setSelected(rows[next]?.step.id);
                    list.current?.querySelectorAll("button")[next]?.focus();
                  }
                }}
              >
                <span><strong>{step.title}</strong><small>{goalLabels[step.kind] ?? step.kind}{latest ? " · " + latest.bot_name : ""}</small></span>
                {timeline && latest ? (
                  <span className="cg-timeline-cell">
                    {segments.length > 0 && (
                      <span className="cg-track" aria-hidden="true">
                        {segments.map(({ state: segment, left, width }, n) => (
                          <i key={n} data-state={segment} style={{ left: left + "%", width: width + "%" }} />
                        ))}
                      </span>
                    )}
                    <span id={durationId} className="cg-duration" aria-hidden="true">{durationSummary}</span>
                  </span>
                ) : <span className="cg-reason">{attemptText(row)}</span>}
                <span className="cg-state-pill cg-row-state" data-parallel-state={unitState} data-state={row.state}>
                  {unitLabel}
                </span>
              </button>
            );
          })}
        </div>
      </div>
      <div id={id} ref={detail} className="cg-detail" role="region" aria-label="Task evidence" tabIndex={-1}
        onKeyDown={(event) => { if (event.key === "Escape") { event.stopPropagation(); focusRow(); } }}>
        <GoalDetails row={active} stepTitles={stepTitles} />
        <button className="cg-back" type="button" onClick={focusRow}>Back to task ↑</button>
      </div>
    </>
  );
}
