import { create } from "zustand";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { SessionNotice } from "../../../../generated/SessionNotice";
import type { SessionTask } from "../../../../generated/SessionTask";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import { shortClock, workerNameOf } from "./sessionFormat";
import { durableProgressSummary, sessionDurableProgressOf } from "./progress/sessionProgress";
import {
  attemptRowsOf,
  blockedByLabels,
  buildTaskRows,
  verificationCopyOf,
  type AttemptRow,
  type VerificationCopy,
} from "./sessionRows";
import { sessionCheckpointOf, type SessionPlanRecovery, type Tone } from "./sessionTypes";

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
    case "verification_pending": {
      const taskCompleted = !task || task.state === "completed";
      title = `${taskCompleted ? "Checklist complete · Verification pending" : "Verification pending"}${workerName ? ` · ${workerName}` : ""}${taskTitle ? ` · ${taskTitle}` : ""}`;
      body = `${reason} Dependent work stays held until the required check arrives; ${taskCompleted ? "the checklist alone is not Verified." : "the task is not Verified."}`;
      break;
    }
    case "verification_unknown": {
      const taskCompleted = !task || task.state === "completed";
      title = `${taskCompleted ? "Completed · Verification unknown" : "Verification unknown"}${taskTitle ? ` · ${taskTitle}` : ""}`;
      body = `${reason} No evidence arrived for the current candidate, so the task is not shown as Verified.`;
      break;
    }
    case "write_overlap":
      title = `Unexpected overlap${workerName ? ` · ${workerName}` : ""}`;
      body = `${reason} Only competing writes are reported. Intentional review and shared reads are not overlap; nothing was deleted or stopped by this notice.`;
      break;
    case "redistributable_work":
      title = `Remaining work can move${taskTitle ? ` · ${taskTitle}` : ""}`;
      body = `${reason} Moving active work would need a checkpoint, reconciled changes and release of the old claim first; the Chief decides within the approved plan.`;
      break;
    case "checkpoint_requested": {
      const checkpoint = sessionCheckpointOf(notice.checkpoint);
      const at = checkpoint ? shortClock(checkpoint.requested_at) : null;
      title = "Checkpoint requested" + (workerName ? " · " + workerName : "") + (taskTitle ? " · " + taskTitle : "");
      body = at
        ? "Checkpoint requested at " + at + " · No answer yet. Work continues and was not cancelled."
        : "Checkpoint requested; no answer yet. Work continues and was not cancelled.";
      break;
    }
    case "checkpoint_acknowledged": {
      const checkpoint = sessionCheckpointOf(notice.checkpoint);
      const at = checkpoint?.state === "acknowledged" ? shortClock(checkpoint.acknowledged_at) : null;
      title = "Checkpoint acknowledged" + (workerName ? " · " + workerName : "") + (taskTitle ? " · " + taskTitle : "");
      body = at ? "Checkpoint acknowledged at " + at + " · Work continues." : "Checkpoint acknowledged. Work continues.";
      break;
    }
    case "worker_plan_lost":
      title = "Plan lost after compaction" + (workerName ? " · " + workerName : "") + (taskTitle ? " · " + taskTitle : "");
      body = reason + (reason.includes("crew_restore_plan") ? "" : " Ask the worker to call crew_restore_plan once before dependent writes; only its own recorded pre-compaction plan can be restored.") + " Only a confirmed loss is reported; unavailable telemetry, an intentional edit and a just-compacted worker do not raise it. The Chief's checklist never replaces the worker's own plan.";
      break;
    case "worker_plan_restore_requested":
      title = "Plan restore requested" + (workerName ? " · " + workerName : "") + (taskTitle ? " · " + taskTitle : "");
      body = reason + (reason.includes("No other worker") ? "" : " No other worker's plan or the Chief's checklist is used.") + " The request is held until the worker's next run; no page action is needed.";
      break;
    case "worker_plan_restored":
      title = "Plan restored once" + (workerName ? " · " + workerName : "") + (taskTitle ? " · " + taskTitle : "");
      body = reason + (reason.includes("Nothing was invented") ? "" : " Nothing was invented.") + " Only the worker's own recorded pre-compaction plan is restored, once.";
      break;
    case "worker_plan_unavailable":
      title = "Plan restore unavailable" + (workerName ? " · " + workerName : "") + (taskTitle ? " · " + taskTitle : "");
      body = reason + (reason.includes("Chief's checklist") ? "" : " Nothing is invented and the Chief's checklist is not substituted.") + " No page action can restore a plan that was never recorded.";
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
  /** The current claim reading: owner, attempt task id and state; never inferred when no attempt exists. */
  claim: string;
  claimTaskId: string | null;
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
  const currentAttempt = [...attempts].reverse().find((attempt) => !attempt.superseded) ?? null;
  const claim = currentAttempt
    ? "Claimed by " + currentAttempt.botName + " · attempt " + currentAttempt.taskId + " · " + currentAttempt.stateLabel
    : attempts.length > 0
      ? "No current claim · last attempt " + attempts[attempts.length - 1]!.taskId + " (superseded)"
      : task.state === "pending"
        ? "No claim yet"
        : "No claim recorded";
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
    verification: verificationCopyOf(task.verification, task.state),
    brief,
    briefSource: taskBrief ? "task" : goalObjective ? "goal" : null,
    acceptance,
    checks: goal?.checks ?? [],
    acceptanceChecks: task.acceptance_checks ?? [],
    plannedRole: task.planned_role?.trim() || null,
    plannedOwner: task.planned_owner?.trim() || null,
    actualOwner: task.owner_bot_name?.trim() || null,
    claim,
    claimTaskId: currentAttempt?.taskId ?? null,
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
  /** W3 crash-loop held state: needs_person after repeated interruptions; resume is manual. */
  crashLoop: boolean;
  /** Last durable progress the attempt recorded, when one is present; never invented. */
  lastProgress: string | null;
}

/**
 * Workers whose attempt was interrupted or failed, or W3's held needs-person state: the truthful
 * recovery surface. Last-known state only; nothing here implies an automatic resume.
 */
export function recoveryRowsOf(view: Pick<ThreadSessionView, "workers" | "shared_tasks">): RecoveryRow[] {
  const rows: RecoveryRow[] = [];
  for (const worker of view.workers) {
    const label = worker.status_label.toLowerCase();
    const task = worker.task_id
      ? view.shared_tasks.find((entry) => entry.id === worker.task_id || entry.attempts.some((attempt) => attempt.task_id === worker.task_id || attempt.task_id === worker.attempt_id))
      : undefined;
    const crashLoop = task?.state === "needs_person" || label.includes("needs person") || label.includes("automatic resume paused");
    if (worker.group !== "attention" || !(crashLoop || label.includes("interrupted") || label.includes("failed"))) continue;
    const attempt = [...(task?.attempts ?? [])].reverse().find((entry) => !entry.superseded && (entry.task_id === worker.task_id || entry.task_id === worker.attempt_id))
      ?? [...(task?.attempts ?? [])].reverse().find((entry) => !entry.superseded)
      ?? null;
    // S10: prefer the persisted resume/hold snapshot; keep attempt evidence as the legacy fallback.
    const progress = durableProgressSummary(sessionDurableProgressOf(worker.progress))
      ?? durableProgressSummary(sessionDurableProgressOf(task?.progress))
      ?? (attempt?.evidence?.trim() ? attempt.evidence.trim() : null);
    rows.push({
      name: workerNameOf(worker),
      status: crashLoop ? "Needs person · automatic resume paused" : worker.status_label || "Needs attention",
      taskTitle: task?.title ?? null,
      lastActivity: shortClock(worker.last_known_at ?? worker.last_activity_at),
      botId: worker.bot_id,
      workerThreadId: worker.worker_thread_id ?? null,
      crashLoop,
      lastProgress: progress,
    });
  }
  return rows;
}


// ---------------------------------------------------------------- F5 plan restore copy

/** Short worker-row / notice reading of the worker's own plan restore state. */
export function planRecoveryRowLine(recovery: SessionPlanRecovery): string {
  const at = shortClock(recovery.state === "restored" ? recovery.restored_at ?? null : recovery.requested_at ?? null);
  if (recovery.state === "awaiting") {
    return "Plan restore requested" + (at ? " at " + at : "") + " · applied once at the start of the next run";
  }
  if (recovery.state === "unavailable") return "Plan restore unavailable · no pre-compaction plan recorded";
  const items = recovery.item_count ?? null;
  const unfinished = recovery.unfinished ?? null;
  return "Plan restored" + (at ? " at " + at : "") + (items !== null ? " · " + items + " item" + (items === 1 ? "" : "s") : "") + (unfinished !== null ? " · " + unfinished + " unfinished" : "");
}

export function planRecoveryDetailLines(recovery: SessionPlanRecovery): string[] {
  const at = shortClock(recovery.state === "restored" ? recovery.restored_at ?? null : recovery.requested_at ?? null);
  if (recovery.state === "awaiting") {
    return [
      "Plan restore requested" + (at ? " at " + at : "") + " · applied once at the start of the next run; this worker's current plan stays as recorded until then.",
      "Only this worker's own recorded pre-compaction plan can be restored; no other worker's plan or the Chief's checklist is used.",
    ];
  }
  if (recovery.state === "unavailable") {
    return ["Plan restore unavailable · no pre-compaction plan snapshot is recorded. Nothing is invented and the Chief's checklist is not substituted."];
  }
  const items = recovery.item_count ?? null;
  const unfinished = recovery.unfinished ?? null;
  return [
    "Plan restored" + (at ? " at " + at : "") + (items !== null ? " · " + items + " item" + (items === 1 ? "" : "s") : "") + (unfinished !== null ? " (" + unfinished + " unfinished)" : "") + " from the worker's own last recorded pre-compaction plan, once.",
    recovery.note || "Restored from the worker's own last recorded pre-compaction plan, once. Recorded data only: no plan is invented and the Chief's checklist is never substituted.",
  ];
}


export function heldTaskOf(view: Pick<ThreadSessionView, "shared_tasks"> | null | undefined): SessionTask | null {
  return view?.shared_tasks.find((task) => task.state === "needs_person") ?? null;
}

let nextTaskFocusSeq = 1;

interface SessionTaskFocusState {
  target: { threadId: string; taskId: string; seq: number; trigger?: HTMLElement | null } | null;
  focus(threadId: string, taskId: string, trigger?: HTMLElement | null): void;
  clear(threadId?: string): void;
}

/** Pending shared-task focus request when opening the thread's Session panel from outside. */
export const useSessionTaskFocus = create<SessionTaskFocusState>((set) => ({
  target: null,
  focus: (threadId, taskId, trigger = null) => set({ target: { threadId, taskId, seq: nextTaskFocusSeq++, trigger } }),
  clear: (threadId) =>
    set((state) => (!threadId || state.target?.threadId === threadId ? { target: null } : state)),
}));

/**
 * True when the thread's session view shows a task or worker held needs_person (W3 crash-loop).
 * The queued prompt's generic resume must not bypass that held task; when the task resumes the
 * state clears and the prompt behaves as before.
 */
export function threadHeldByTask(view: Pick<ThreadSessionView, "shared_tasks" | "workers"> | null | undefined): boolean {
  if (!view) return false;
  return Boolean(heldTaskOf(view))
    || view.workers.some((worker) => worker.group === "attention" && /needs person|needs_person|automatic resume paused/i.test(worker.status_label));
}
