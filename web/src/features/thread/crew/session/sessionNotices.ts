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
import type { Tone } from "./sessionTypes";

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
  acceptance: string | null;
  checks: string[];
  plannedOwner: string | null;
  actualOwner: string | null;
  blockedBy: string[];
  attempts: AttemptRow[];
  gitCandidate: string | null;
  taskRevision: string | null;
}

/**
 * Everything the shared-task detail can truthfully say from the session view plus the goal plan.
 * Planned owner, per-step brief/scope and task revision are not part of the payload yet and stay null.
 */
export function taskDetailModel(task: SessionTask, tasks: readonly SessionTask[], goal: CrewGoal | null): TaskDetailModel {
  const row = buildTaskRows(tasks).find((entry) => entry.task.id === task.id);
  const attempts = attemptRowsOf(task);
  const current = [...attempts].reverse().find((attempt) => !attempt.superseded && attempt.writerHead)
    ?? [...attempts].reverse().find((attempt) => attempt.writerHead);
  return {
    task,
    title: task.title,
    stateLabel: row?.meta ?? task.state,
    stateTone: row?.tone ?? "muted",
    verification: verificationCopyOf(task.verification),
    brief: goal?.plan.objective?.trim() || null,
    acceptance: goal?.plan.acceptance?.trim() || null,
    checks: goal?.checks ?? [],
    // Not in the session view: never inferred from an attempt.
    plannedOwner: null,
    actualOwner: task.owner_bot_name?.trim() || null,
    blockedBy: blockedByLabels(task, tasks),
    attempts,
    gitCandidate: current?.writerHead?.slice(0, 7) ?? null,
    taskRevision: null,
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
      lastActivity: shortClock(worker.last_activity_at),
      botId: worker.bot_id,
      workerThreadId: worker.worker_thread_id ?? null,
    });
  }
  return rows;
}
