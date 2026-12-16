import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { SessionNotice } from "../../../../generated/SessionNotice";
import type { SessionTask } from "../../../../generated/SessionTask";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import { shortClock, workerNameOf } from "./sessionFormat";
import {
  attemptRowsOf,
  blockedByLabels,
  buildTaskRows,
  verificationCopyOf,
  type AttemptRow,
  type VerificationCopy,
} from "./sessionRows";
import { sessionCheckpointOf, type Tone } from "./sessionTypes";

export interface NoticeCopy {
  code: string;
  title: string;
  body: string;
  tone: Tone;
  taskId: string | null;
  botId: string | null;
  workerThreadId: string | null;
}

/** Coalesced monitoring notice copy. The backend reason is kept; nothing claims a cancellation or a sent checkpoint. */
export function noticeCopyOf(notice: SessionNotice, view: Pick<ThreadSessionView, "workers" | "shared_tasks">): NoticeCopy {
  const worker = view.workers.find((entry) =>
    (notice.worker_thread_id && entry.worker_thread_id === notice.worker_thread_id)
    || (notice.bot_id && entry.bot_id === notice.bot_id));
  const task = notice.task_id ? view.shared_tasks.find((entry) => entry.id === notice.task_id) : undefined;
  const workerName = worker ? workerNameOf(worker) : notice.bot_id ?? null;
  const taskTitle = task?.title ?? null;
  const tone: Tone = notice.tone === "error" ? "bad" : notice.tone === "warning" ? "wait" : "info";
  const reason = notice.reason.trim() || "The Chief monitoring rule reported this condition.";
  let title: string;
  let body: string;
  switch (notice.code) {
    case "repeat_calls":
      title = `Repeated identical calls${workerName ? ` · ${workerName}` : ""}`;
      body = `${reason} Repeated identical calls are activity without progress; nothing was cancelled or retried.`;
      break;
    case "stuck_quiet":
      title = `Quiet worker${workerName ? ` · ${workerName}` : ""}${taskTitle ? ` · ${taskTitle}` : ""}`;
      body = `${reason} This is a review point; work was not cancelled on elapsed time.`;
      break;
    case "possible_stall":
      title = `Stuck on one to-do${workerName ? ` · ${workerName}` : ""}${taskTitle ? ` · ${taskTitle}` : ""}`;
      body = `${reason} Ask for a checkpoint; never cancel work solely on elapsed time.`;
      break;
    case "verification_pending":
      title = `Checklist complete · Verification pending${workerName ? ` · ${workerName}` : ""}${taskTitle ? ` · ${taskTitle}` : ""}`;
      body = `${reason} Dependent work stays held until the required check arrives; the checklist alone is not Verified.`;
      break;
    case "verification_unknown":
      title = `Completed · Verification unknown${taskTitle ? ` · ${taskTitle}` : ""}`;
      body = `${reason} No evidence arrived for the current candidate, so the task is not shown as Verified.`;
      break;
    case "write_overlap":
      title = `Unexpected overlap${workerName ? ` · ${workerName}` : ""}`;
      body = `${reason} Only competing writes are reported. Intentional review and shared reads are not overlap; nothing was deleted or stopped by this notice.`;
      break;
    case "redistributable_work":
      title = `Remaining work can move${taskTitle ? ` · ${taskTitle}` : ""}`;
      body = `${reason} Moving active work would need a checkpoint, reconciled changes and release of the old claim first; the Chief decides within the approved plan.`;
      break;
    case "checkpoint_requested": {
      const checkpoint = sessionCheckpointOf((notice as SessionNotice & { checkpoint?: unknown }).checkpoint);
      const at = checkpoint ? shortClock(checkpoint.requested_at) : null;
      title = "Checkpoint requested" + (workerName ? " · " + workerName : "") + (taskTitle ? " · " + taskTitle : "");
      body = at
        ? "Checkpoint requested at " + at + " · No answer yet. Work continues and was not cancelled."
        : "Checkpoint requested; no answer yet. Work continues and was not cancelled.";
      break;
    }
    case "checkpoint_acknowledged": {
      const checkpoint = sessionCheckpointOf((notice as SessionNotice & { checkpoint?: unknown }).checkpoint);
      const at = checkpoint?.state === "acknowledged" ? shortClock(checkpoint.acknowledged_at) : null;
      title = "Checkpoint acknowledged" + (workerName ? " · " + workerName : "") + (taskTitle ? " · " + taskTitle : "");
      body = at ? "Checkpoint acknowledged at " + at + " · Work continues." : "Checkpoint acknowledged. Work continues.";
      break;
    }
    case "worker_plan_lost":
      title = `Plan lost after compaction${workerName ? ` · ${workerName}` : ""}${taskTitle ? ` · ${taskTitle}` : ""}`;
      body = `${reason} Only a confirmed loss is reported; unavailable telemetry, an intentional edit and a just-compacted worker do not raise it. The Chief's checklist never replaces the worker's own plan.`;
      break;
    default:
      title = notice.code ? notice.code.replace(/_/g, " ") : "Monitoring notice";
      body = reason;
  }
  return {
    code: notice.code,
    title,
    body,
    tone,
    taskId: notice.task_id ?? null,
    botId: notice.bot_id ?? null,
    workerThreadId: notice.worker_thread_id ?? null,
  };
}

export interface TaskDetailModel {
  task: SessionTask;
  title: string;
  stateLabel: string;
  stateTone: Tone;
  verification: VerificationCopy;
  brief: string | null;
  /** Where the brief text came from: the task's own latest brief, or the goal objective fallback. */
  briefSource: "task" | "goal" | null;
  /** Goal-level acceptance text, when the goal reports one. */
  acceptance: string | null;
  /** Project-level configured checks recorded on the goal. */
  checks: string[];
  /** Configured project checks a check step runs (empty for other kinds or unconfigured). */
  acceptanceChecks: string[];
  plannedRole: string | null;
  plannedOwner: string | null;
  actualOwner: string | null;
  writeScope: string[];
  blockedBy: string[];
  attempts: AttemptRow[];
  gitCandidate: string | null;
  candidateRevision: string | null;
  taskRevision: string | null;
}

/**
 * Everything the shared-task detail can truthfully say from the session view plus the goal plan.
 * A missing planned owner, brief, write scope, acceptance check or revision stays unavailable and is
 * never inferred from an attempt.
 */
export function taskDetailModel(
  task: SessionTask,
  tasks: readonly SessionTask[],
  goal: CrewGoal | null,
  goalAcceptance?: string | null,
): TaskDetailModel {
  const row = buildTaskRows(tasks).find((entry) => entry.task.id === task.id);
  const attempts = attemptRowsOf(task);
  const current = [...attempts].reverse().find((attempt) => !attempt.superseded && attempt.writerHead)
    ?? [...attempts].reverse().find((attempt) => attempt.writerHead);
  const taskBrief = task.brief?.trim() || null;
  const goalObjective = goal?.plan.objective?.trim() || null;
  const brief = taskBrief ?? goalObjective;
  const candidateRevision = task.candidate_revision?.trim() || current?.writerHead || null;
  const acceptance = goalAcceptance?.trim() || goal?.plan.acceptance?.trim() || null;
  return {
    task,
    title: task.title,
    stateLabel: row?.meta ?? task.state,
    stateTone: row?.tone ?? "muted",
    verification: verificationCopyOf(task.verification),
    brief,
    briefSource: taskBrief ? "task" : goalObjective ? "goal" : null,
    acceptance,
    checks: goal?.checks ?? [],
    acceptanceChecks: task.acceptance_checks ?? [],
    plannedRole: task.planned_role?.trim() || null,
    plannedOwner: task.planned_owner?.trim() || null,
    actualOwner: task.owner_bot_name?.trim() || null,
    writeScope: task.write_scope ?? [],
    blockedBy: blockedByLabels(task, tasks),
    attempts,
    gitCandidate: candidateRevision ? candidateRevision.slice(0, 7) : null,
    candidateRevision,
    taskRevision: task.task_revision?.trim() || null,
  };
}

export interface RecoveryRow {
  name: string;
  status: string;
  taskTitle: string | null;
  lastActivity: string | null;
  botId: string | null;
  workerThreadId: string | null;
}

/** Workers whose attempt was interrupted or failed: the truthful recovery surface until a durable-progress read model exists. */
export function recoveryRowsOf(view: Pick<ThreadSessionView, "workers" | "shared_tasks">): RecoveryRow[] {
  const rows: RecoveryRow[] = [];
  for (const worker of view.workers) {
    const label = worker.status_label.toLowerCase();
    if (worker.group !== "attention" || !(label.includes("interrupted") || label.includes("failed"))) continue;
    const task = worker.task_id ? view.shared_tasks.find((entry) => entry.id === worker.task_id) : undefined;
    rows.push({
      name: workerNameOf(worker),
      status: worker.status_label || "Needs attention",
      taskTitle: task?.title ?? null,
      lastActivity: shortClock(worker.last_known_at ?? worker.last_activity_at),
      botId: worker.bot_id,
      workerThreadId: worker.worker_thread_id ?? null,
    });
  }
  return rows;
}
