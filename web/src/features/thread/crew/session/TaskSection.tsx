import { useRef } from "react";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { SessionDeliverable } from "../../../../generated/SessionDeliverable";
import type { SessionTask } from "../../../../generated/SessionTask";
import { PARALLEL_UNIT_LABELS, classifyParallelState } from "../../../crew";
import { TaskDeliverables } from "../deliverables/TaskDeliverables";
import { taskDetailModel } from "./sessionNotices";
import { durableProgressCopy, sessionDurableProgressOf } from "./progress/sessionProgress";
import type { TaskRow } from "./sessionRows";

const TONE_DOT: Record<string, string> = {
  good: "good",
  wait: "wait",
  info: "info",
  bad: "bad",
  muted: "muted",
};

function taskParallelState(task: SessionTask) {
  const latest = [...task.attempts].reverse().find((a) => !a.superseded) ?? task.attempts[task.attempts.length - 1];
  return classifyParallelState({
    state: task.state,
    waitingOnCount: task.blocked_by.length,
    evidence: latest?.evidence,
    superseded: Boolean(latest?.superseded),
    verification: task.verification,
  });
}

/** Shared-task rows in source order; expanding one shows its brief, ownership, attempts and verification reading. */
export function TaskSection({
  rows,
  tasks,
  goal,
  goalAcceptance,
  expandedTaskId,
  onToggleTask,
  onOpenBot,
  threadId,
  deliverables,
  onRefresh,
}: {
  rows: readonly TaskRow[];
  tasks: readonly SessionTask[];
  goal: CrewGoal | null;
  goalAcceptance?: string | null;
  expandedTaskId: string | null;
  onToggleTask: (taskId: string | null) => void;
  onOpenBot: (botId: string) => void;
  threadId: string;
  deliverables?: readonly SessionDeliverable[] | null;
  onRefresh: () => void;
}) {
  const listRef = useRef<HTMLDivElement>(null);
  return (
    <div ref={listRef} className="crew-sp-rows" role="list" aria-label="Shared tasks">
      {rows.map((row, index) => {
        const open = expandedTaskId === row.task.id;
        const unitState = taskParallelState(row.task);
        return (
          <div key={row.task.id} role="listitem" className="crew-sp-task" data-task-id={row.task.id} data-worker-state={unitState}>
            <button
              type="button"
              className={"crew-sp-row" + (open ? " focus" : "")}
              aria-expanded={open}
              aria-label={row.title + " · " + row.detail + " · " + row.meta}
              onClick={() => onToggleTask(open ? null : row.task.id)}
              onKeyDown={(event) => {
                if (event.key === "Escape" && open) {
                  event.preventDefault();
                  event.stopPropagation();
                  onToggleTask(null);
                  return;
                }
                if (event.key !== "ArrowDown" && event.key !== "ArrowUp" && event.key !== "Home" && event.key !== "End") return;
                const buttons = listRef.current?.querySelectorAll<HTMLButtonElement>("button.crew-sp-row");
                if (!buttons || buttons.length === 0) return;
                event.preventDefault();
                const next =
                  event.key === "Home"
                    ? 0
                    : event.key === "End"
                      ? buttons.length - 1
                      : (index + (event.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length;
                buttons[next]?.focus();
              }}
            >
              <span className={"crew-sp-dot " + (TONE_DOT[row.tone] ?? "muted")} aria-hidden="true" />
              <span className="crew-sp-main">
                <b>{row.title}</b>
                <small>{row.detail}</small>
              </span>
              <span className="crew-sp-meta">
                <span className={"crew-sp-pill " + (TONE_DOT[row.tone] ?? "muted")} data-parallel-state={unitState}>{row.meta}</span>
              </span>
            </button>
            {open ? (
              <TaskDetail
                task={row.task}
                tasks={tasks}
                goal={goal}
                goalAcceptance={goalAcceptance}
                onOpenBot={onOpenBot}
                threadId={threadId}
                deliverables={deliverables}
                onRefresh={onRefresh}
                onCollapse={() => {
                  onToggleTask(null);
                  listRef.current?.querySelectorAll<HTMLButtonElement>("button.crew-sp-row")[index]?.focus();
                }}
              />
            ) : null}
          </div>
        );
      })}
    </div>
  );
}

function TaskDetail({
  task,
  tasks,
  goal,
  goalAcceptance,
  onOpenBot,
  threadId,
  deliverables,
  onRefresh,
  onCollapse,
}: {
  task: SessionTask;
  tasks: readonly SessionTask[];
  goal: CrewGoal | null;
  goalAcceptance?: string | null;
  onOpenBot: (botId: string) => void;
  threadId: string;
  deliverables?: readonly SessionDeliverable[] | null;
  onRefresh: () => void;
  onCollapse: () => void;
}) {
  const detail = taskDetailModel(task, tasks, goal, goalAcceptance);
  const reading = detail.verification;
  const unitState = taskParallelState(task);
  const unitLabel = PARALLEL_UNIT_LABELS[unitState];
  const missingVerifiedEvidence = task.verification === "verified" && unitState !== "verified";
  const progress = sessionDurableProgressOf(task.progress);
  const progressCopy = progress ? durableProgressCopy(progress) : null;
  return (
    <div
      className="crew-sp-task-detail"
      aria-label={"Shared task " + detail.title}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          onCollapse();
        }
      }}
    >
      <div className="crew-sp-task-meta">
        <span
          className={"crew-sp-pill " + TONE_DOT[detail.stateTone]}
          data-parallel-state={unitLabel === detail.stateLabel ? unitState : undefined}
        >
          {detail.stateLabel}
        </span>
        {unitLabel !== detail.stateLabel && (
          <span className="crew-sp-pstate" data-parallel-state={unitState}>{unitLabel}</span>
        )}
        {!missingVerifiedEvidence && reading.label !== detail.stateLabel && reading.label !== unitLabel && (
          <span className={"crew-sp-pill " + TONE_DOT[reading.tone]}>{reading.label}</span>
        )}
        {detail.gitCandidate ? <span className="crew-sp-chip">Git candidate {detail.gitCandidate}</span> : null}
      </div>
      {missingVerifiedEvidence ? (
        <p className="crew-sp-note" role="note">
          {task.state === "completed"
            ? "The task is complete, with no recorded evidence for the current candidate."
            : "Verification is not established while this task is incomplete."}
        </p>
      ) : task.verification !== "verified" && task.verification !== "not_required" ? (
        <p className="crew-sp-note" role="note">{reading.detail}</p>
      ) : null}
      {progressCopy ? (
        <p className="crew-sp-note crew-sp-task-progress" data-task-progress={progressCopy.state} data-task-progress-at={progress?.at}>
          {progressCopy.line}
        </p>
      ) : null}
      <TaskDeliverables threadId={threadId} task={task} deliverables={deliverables} onRefresh={onRefresh} />
      <dl className="crew-sp-task-grid">
        <div>
          <dt>Planned owner</dt>
          <dd>{detail.plannedOwner ?? "Unavailable"}</dd>
        </div>
        {detail.plannedRole ? (
          <div>
            <dt>Planned role</dt>
            <dd>{detail.plannedRole}</dd>
          </div>
        ) : null}
        <div>
          <dt>Actual owner</dt>
          <dd>{detail.actualOwner ?? "No owner recorded"}</dd>
        </div>
        <div>
          <dt>Claim</dt>
          <dd>{detail.claim}</dd>
        </div>
        <div>
          <dt>Write scope</dt>
          <dd>{detail.writeScope.length > 0 ? detail.writeScope.join(", ") : "Not recorded"}</dd>
        </div>
        <div>
          <dt>Blocked by</dt>
          <dd>{detail.blockedBy.length > 0 ? detail.blockedBy.join(", ") : "Nothing"}</dd>
        </div>
        <div>
          <dt>Task revision</dt>
          <dd>{detail.taskRevision ?? "Unavailable"}</dd>
        </div>
        <div>
          <dt>Git candidate</dt>
          <dd>{detail.gitCandidate ?? "Unavailable"}</dd>
        </div>
        {task.brief ? (
          <div>
            <dt>Brief source</dt>
            <dd>Latest attempt brief</dd>
          </div>
        ) : null}
      </dl>
      <div className="crew-sp-task-block">
        <b>Brief</b>
        {detail.brief ? (
          <>
            <p>{detail.brief}</p>
            <small className="crew-sp-muted">
              {detail.briefSource === "task" ? "Latest attempt brief." : "Goal objective; no per-task brief was recorded."}
            </small>
          </>
        ) : (
          <p className="crew-sp-muted">Unavailable · no task brief or goal objective was recorded.</p>
        )}
      </div>
      <div className="crew-sp-task-block">
        <b>Acceptance and checks</b>
        {detail.acceptance ? <p><span className="crew-sp-muted">Goal acceptance: </span>{detail.acceptance}</p> : <p className="crew-sp-muted">Goal acceptance unavailable.</p>}
        {detail.acceptanceChecks.length > 0 ? (
          <ul className="crew-sp-list">
            {detail.acceptanceChecks.map((check) => <li key={check}>{check}</li>)}
          </ul>
        ) : (
          <p className="crew-sp-muted">No configured acceptance checks for this step.</p>
        )}
        {detail.checks.length > 0 ? (
          <p><span className="crew-sp-muted">Project checks recorded on the goal: </span>{detail.checks.join(", ")}</p>
        ) : null}
      </div>
      <div className="crew-sp-task-block">
        <b>Attempts and evidence</b>
        {detail.attempts.length === 0 ? (
          <p className="crew-sp-muted">No attempt recorded.</p>
        ) : (
          <ul className="crew-sp-attempts">
            {detail.attempts.map((attempt, index) => (
              <li key={attempt.taskId + ":" + index}>
                <span className={"crew-sp-pill " + TONE_DOT[attempt.tone]}>{attempt.stateLabel}</span>
                <span className="crew-sp-attempt-name">{attempt.botName}{attempt.superseded ? " · superseded" : ""} · attempt {attempt.taskId}</span>
                <small>
                  {attempt.started ? "Started " + attempt.started : "Start Unknown"} · {attempt.ended ? "ended " + attempt.ended : "end Unknown"}
                  {attempt.writerHead ? " · candidate " + attempt.writerHead.slice(0, 7) : ""}
                </small>
                <small>{attempt.evidence ? "Evidence: " + attempt.evidence : "No evidence recorded"}</small>
              </li>
            ))}
          </ul>
        )}
        <p className="crew-sp-muted">
          A test command in a brief is an instruction until an actual result arrives. Worker outcome, task outcome and verification stay separate.
        </p>
      </div>
      {task.owner_bot_id ? (
        <div className="crew-sp-task-actions">
          <button type="button" className="btn btn-secondary btn-small" onClick={() => onOpenBot(task.owner_bot_id ?? "")}>
            Open conversation
          </button>
        </div>
      ) : null}
    </div>
  );
}
