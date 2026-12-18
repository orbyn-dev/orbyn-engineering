import { useEffect, useId, useRef, useState } from "react";
import type { CrewGoal } from "../../../generated/CrewGoal";
import { Segmented } from "../../../ui/Segmented";
import { attemptBars, goalLabels, goalRows, goalTime, goalWindow, type GoalRow } from "./goalRows";

function attemptText(row: GoalRow) {
  const attempt = row.latest;
  if (!attempt) return row.waitingFor.length ? "Waiting for " + row.waitingFor.map((step) => step.title).join(", ") : "No attempt yet";
  return attempt.wait_reason || attempt.reason;
}

function GoalDetails({ row }: { row: GoalRow }) {
  return (
    <>
      <strong>{row.step.title} · {goalLabels[row.state] ?? row.state}</strong>
      {row.attempts.length === 0 && <p>{attemptText(row)}</p>}
      {row.attempts.length > 0 && row.waitingFor.length > 0 && (
        <p>Needs {row.waitingFor.map((step) => step.title).join(", ")}</p>
      )}
      {row.attempts.map((attempt, index) => (
        <div className="cg-attempt" key={attempt.task_id}>
          <b>Attempt {index + 1} · {attempt.bot_name} · {goalLabels[attempt.state] ?? attempt.state}</b>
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
          {attempt.superseded_at && <span>Outdated after a later change. A fresh result is needed.</span>}
          {attempt.evidence && <pre>{attempt.evidence}</pre>}
        </div>
      ))}
    </>
  );
}

export function CrewGoalRows({ goal }: { goal: CrewGoal }) {
  const [view, setView] = useState<"stages" | "timeline">("stages");
  const [selected, setSelected] = useState<string>();
  const [now, setNow] = useState(Date.now);
  const list = useRef<HTMLDivElement>(null);
  const detail = useRef<HTMLDivElement>(null);
  const id = useId();
  const rows = goalRows(goal);
  const active = rows.find((row) => row.step.id === selected) ?? rows[0];
  const timeline = view === "timeline";
  const live = goal.attempts.some((attempt) => ["queued", "running"].includes(attempt.state));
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
  const range = goalWindow(goal, now);
  const focusRow = () => list.current?.querySelector<HTMLButtonElement>('[aria-pressed="true"]')?.focus();
  return (
    <>
      <div className="cg-options">
        <Segmented<"stages" | "timeline">
          label="Parallel runs view"
          options={[{ value: "stages", label: "Stages" }, { value: "timeline", label: "Timeline" }]}
          value={view}
          onChange={setView}
        />
        <small>{timeline ? "Local time · Dashed bars show time in queue." : "Select a task for decisions and evidence."}</small>
      </div>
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
        <div ref={list}>
          {rows.map((row, index) => {
            const { step, latest, attempts, state } = row;
            const segments = range ? attempts.flatMap((attempt) => attemptBars(attempt, range)) : [];
            return (
              <button
                className="cg-row" type="button" key={step.id} aria-pressed={active === row} aria-controls={id}
                onClick={() => {
                  setSelected(step.id);
                  detail.current?.focus();
                }}
                onKeyDown={(event) => {
                  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
                  event.preventDefault();
                  const next = (index + (event.key === "ArrowDown" ? 1 : -1) + rows.length) % rows.length;
                  setSelected(rows[next]?.step.id);
                  list.current?.querySelectorAll("button")[next]?.focus();
                }}
              >
                <span><strong>{step.title}</strong><small>{goalLabels[step.kind] ?? step.kind}{latest ? " · " + latest.bot_name : ""}</small></span>
                {timeline && segments.length ? (
                  <span className="cg-track" aria-hidden="true">
                    {segments.map(({ state: segment, left, width }, n) => (
                      <i key={n} data-state={segment} style={{ left: left + "%", width: width + "%" }} />
                    ))}
                  </span>
                ) : <span className="cg-reason">{timeline && latest ? "Timing unavailable" : attemptText(row)}</span>}
                <span className="cg-state" data-state={state}>{goalLabels[state] ?? state}</span>
              </button>
            );
          })}
        </div>
      </div>
      <div id={id} ref={detail} className="cg-detail" role="region" aria-label="Task evidence" tabIndex={-1}
        onKeyDown={(event) => { if (event.key === "Escape") { event.stopPropagation(); focusRow(); } }}>
        <GoalDetails row={active} />
        <button className="cg-back" type="button" onClick={focusRow}>Back to task ↑</button>
      </div>
    </>
  );
}
