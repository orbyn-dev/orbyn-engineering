import type { SessionAttempt } from "../../../../generated/SessionAttempt";
import type { SessionJob } from "../../../../generated/SessionJob";
import type { SessionTask } from "../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../generated/SessionWorker";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import {
  elapsedSince,
  formatElapsedMs,
  permissionLabelOf,
  shortClock,
  toCount,
  workerGroupLabel,
  workerGroupOf,
  workerNameOf,
} from "./sessionFormat";
import { WORKER_GROUP_ORDER, type Tone, type WorkerGroup } from "./sessionTypes";

export interface WorkerRow {
  worker: SessionWorker;
  group: WorkerGroup;
  name: string;
  activity: string;
  elapsed: string | null;
  startedAt: string | null;
  taskTitle: string | null;
  lastActivityAt: string | null;
  mode: string | null;
  modeLabel: string | null;
  tokens: number | null;
  contextPercent: number | null;
}

function attemptForWorker(worker: SessionWorker, tasks: readonly SessionTask[]): { attempt: SessionAttempt; ordinal: number } | null {
  if (!worker.task_id) return null;
  const task = tasks.find((entry) => entry.id === worker.task_id);
  if (!task) return null;
  const candidates = task.attempts
    .map((attempt, index) => ({ attempt, ordinal: index + 1 }))
    .filter(({ attempt }) => attempt.bot_id === worker.bot_id || attempt.worker_thread_id === worker.worker_thread_id);
  const live = candidates.find(({ attempt }) => !attempt.superseded);
  return live ?? candidates[candidates.length - 1] ?? null;
}

export function buildWorkerRows(
  workers: readonly SessionWorker[],
  tasks: readonly SessionTask[],
  now: number,
): WorkerRow[] {
  const sorted = [...workers].sort((a, b) => {
    const byGroup = WORKER_GROUP_ORDER.indexOf(workerGroupOf(a.group)) - WORKER_GROUP_ORDER.indexOf(workerGroupOf(b.group));
    if (byGroup !== 0) return byGroup;
    const aTime = a.last_activity_at ? Date.parse(a.last_activity_at) : Number.NaN;
    const bTime = b.last_activity_at ? Date.parse(b.last_activity_at) : Number.NaN;
    if (!Number.isNaN(aTime) && !Number.isNaN(bTime) && aTime !== bTime) return bTime - aTime;
    if (!Number.isNaN(aTime) !== !Number.isNaN(bTime)) return Number.isNaN(aTime) ? 1 : -1;
    return workerNameOf(a).localeCompare(workerNameOf(b));
  });
  return sorted.map((worker) => {
    const group = workerGroupOf(worker.group);
    const task = worker.task_id ? tasks.find((entry) => entry.id === worker.task_id) ?? null : null;
    const attempt = attemptForWorker(worker, tasks);
    const startedAt = attempt?.attempt.started_at ?? null;
    // Elapsed starts at the attempt's start; when no attempt start is reported it stays unknown,
    // never guessed from the last activity timestamp.
    const elapsed = elapsedSince(startedAt, now);
    return {
      worker,
      group,
      name: workerNameOf(worker),
      activity: worker.status_label.trim() || workerGroupLabel(group),
      elapsed,
      startedAt,
      taskTitle: task?.title ?? null,
      lastActivityAt: worker.last_activity_at ?? null,
      mode: worker.mode ?? null,
      modeLabel: permissionLabelOf(worker.mode),
      tokens: toCount(worker.cumulative_tokens),
      contextPercent: typeof worker.context_percent === "number" && Number.isFinite(worker.context_percent)
        ? Math.min(100, Math.max(0, Math.round(worker.context_percent)))
        : null,
    };
  });
}

export interface VerificationCopy {
  /** The task-level reading, e.g. "Completed · Verification unknown". */
  label: string;
  tone: Tone;
  detail: string;
}

/** The five verification readings W5 exposes, plus the legacy defensive default. */
export function verificationCopyOf(reading: string): VerificationCopy {
  switch (reading) {
    case "verified":
      return { label: "Verified", tone: "good", detail: "Required checks passed for the current candidate." };
    case "pending":
      return { label: "Checklist complete · Verification pending", tone: "wait", detail: "A required check has not arrived for the current candidate." };
    case "stale":
      return { label: "Verification stale", tone: "wait", detail: "A prior pass was superseded; evidence for the current candidate is missing." };
    case "failed":
      return { label: "Verification failed", tone: "bad", detail: "The latest required check failed." };
    case "unknown":
      return { label: "Completed · Verification unknown", tone: "muted", detail: "The task is complete, with no recorded evidence for the current candidate." };
    case "not_required":
      return { label: "Not required", tone: "muted", detail: "This task has no required check or review." };
    default:
      return { label: "Unknown", tone: "muted", detail: "The session view reported no verification reading." };
  }
}

export interface TaskRow {
  task: SessionTask;
  title: string;
  meta: string;
  tone: Tone;
  detail: string;
  blockedBy: string[];
  completed: boolean;
}

/** Human names for the unmet prerequisites: the blocker's owner when known, else its title or id. */
export function blockedByLabels(task: SessionTask, tasks: readonly SessionTask[]): string[] {
  const labels: string[] = [];
  for (const id of task.blocked_by) {
    const target = tasks.find((entry) => entry.id === id);
    const label = target?.owner_bot_name?.trim() || target?.title || id;
    if (!labels.includes(label)) labels.push(label);
  }
  return labels;
}

export function buildTaskRows(tasks: readonly SessionTask[]): TaskRow[] {
  // Source order, as the goal plan lists them. Never regrouped by another list.
  return tasks.map((task) => {
    const blockedBy = blockedByLabels(task, tasks);
    const owner = task.owner_bot_name?.trim() || null;
    const latestAttempt = [...task.attempts].reverse().find((attempt) => !attempt.superseded) ?? task.attempts[task.attempts.length - 1] ?? null;
    const verification = verificationCopyOf(task.verification);
    switch (task.state) {
      case "completed": {
        const meta = task.verification === "verified"
          ? "Verified"
          : task.verification === "not_required"
            ? "Complete"
            : task.verification === "unknown"
              ? "Verification unknown"
              : task.verification === "failed"
                ? "Verification failed"
                : task.verification === "stale"
                  ? "Verification stale"
                  : "Verification pending";
        const ended = shortClock(latestAttempt?.ended_at);
        return {
          task,
          title: task.title,
          meta,
          tone: verification.tone,
          detail: `Complete${owner ? ` · ${owner}` : ""}${ended ? ` · ${ended}` : ""}`,
          blockedBy,
          completed: true,
        };
      }
      case "in_progress":
        return { task, title: task.title, meta: "In progress", tone: "info", detail: `In progress${owner ? ` · ${owner}` : ""}`, blockedBy, completed: false };
      case "blocked":
        return {
          task,
          title: task.title,
          meta: "Blocked",
          tone: "muted",
          detail: blockedBy.length > 0 ? `Blocked by ${blockedBy.join(" and ")}` : "Blocked by an unmet prerequisite",
          blockedBy,
          completed: false,
        };
      case "pending":
        return {
          task,
          title: task.title,
          meta: "Ready",
          tone: "wait",
          detail: "Ready until dispatch confirmed",
          blockedBy,
          completed: false,
        };
      default:
        return {
          task,
          title: task.title,
          meta: task.state ? task.state[0]!.toUpperCase() + task.state.slice(1) : "Unknown",
          tone: "muted",
          detail: "State not reported by the session view",
          blockedBy,
          completed: false,
        };
    }
  });
}

export interface JobRow {
  job: SessionJob;
  title: string;
  meta: string;
  tone: Tone;
  detail: string;
  duration: string | null;
  stateLabel: string;
  sourceLabel: string;
}

function jobStateCopy(state: string): { label: string; tone: Tone } {
  switch (state) {
    case "running":
      return { label: "Running", tone: "info" };
    case "finished":
      return { label: "Complete", tone: "good" };
    case "failed":
      return { label: "Failed", tone: "bad" };
    case "stopped":
      return { label: "Stopped", tone: "muted" };
    default:
      return { label: state ? state[0]!.toUpperCase() + state.slice(1) : "Unknown", tone: "muted" };
  }
}

/** Where a job was reported from: attached only by its reporting thread ID, never by matching text. */
export function jobSourceLabel(job: SessionJob, workers: readonly SessionWorker[], tasks: readonly SessionTask[]): string {
  if (!job.worker_thread_id) return "thread level";
  const worker = workers.find((entry) => entry.worker_thread_id === job.worker_thread_id);
  const botName = worker?.bot_name?.trim() || "Worker";
  for (const task of tasks) {
    const index = task.attempts.findIndex((attempt) => attempt.worker_thread_id === job.worker_thread_id);
    if (index >= 0) return `${botName} attempt ${index + 1}`;
  }
  return worker ? botName : "worker thread";
}

export function buildJobRows(jobs: readonly SessionJob[], workers: readonly SessionWorker[], tasks: readonly SessionTask[], now = Date.now()): JobRow[] {
  return jobs.map((job) => {
    const state = jobStateCopy(job.state);
    const seconds = toCount(job.elapsed_secs);
    const duration = seconds !== null
      ? formatElapsedMs(seconds * 1000)
      : elapsedSince(job.ended_at ?? null, now);
    const sourceLabel = jobSourceLabel(job, workers, tasks);
    return {
      job,
      title: job.title.trim() || job.task_id,
      meta: duration ?? state.label,
      tone: state.tone,
      detail: `${state.label}${duration ? ` · ${duration}` : ""} · ${sourceLabel}`,
      duration,
      stateLabel: state.label,
      sourceLabel,
    };
  });
}

export interface EnvironmentRow {
  label: string;
  value: string;
  missing?: boolean;
}

/** Environment facts the session view actually carries; unreported host/runtime fields stay Unknown. */
export function environmentRows(env: ThreadSessionView["environment"]): EnvironmentRow[] {
  const rows: EnvironmentRow[] = [
    { label: "Project", value: env.trusted ? env.project_name : `${env.project_name} · not trusted` },
    { label: "Checkout", value: env.branch ? `${env.project_name} · ${env.branch}` : "Unknown", missing: !env.branch },
  ];
  if (env.worktree) rows.push({ label: "Worktree", value: env.worktree });
  if (env.baseline_head) rows.push({ label: "Baseline", value: env.baseline_head.slice(0, 7) });
  rows.push({ label: "Goal", value: env.goal_state ?? "No goal", missing: !env.goal_state });
  rows.push({ label: "Execution host", value: "Unknown", missing: true });
  rows.push({ label: "Runtime", value: "Unknown", missing: true });
  return rows;
}

export interface AttemptRow {
  taskId: string;
  botName: string;
  stateLabel: string;
  tone: Tone;
  started: string | null;
  ended: string | null;
  evidence: string | null;
  superseded: boolean;
  writerHead: string | null;
  workerThreadId: string | null;
}

function attemptStateCopy(state: string): { label: string; tone: Tone } {
  switch (state) {
    case "succeeded":
      return { label: "Succeeded", tone: "good" };
    case "running":
      return { label: "Running", tone: "info" };
    case "queued":
      return { label: "Queued", tone: "wait" };
    case "failed":
      return { label: "Failed", tone: "bad" };
    case "interrupted":
      return { label: "Interrupted", tone: "wait" };
    case "cancelled":
      return { label: "Stopped", tone: "muted" };
    default:
      return { label: state || "Unknown", tone: "muted" };
  }
}

export function attemptRowsOf(task: SessionTask): AttemptRow[] {
  return task.attempts.map((attempt) => {
    const state = attemptStateCopy(attempt.state);
    return {
      taskId: attempt.task_id,
      botName: attempt.bot_name,
      stateLabel: state.label,
      tone: state.tone,
      started: shortClock(attempt.started_at),
      ended: shortClock(attempt.ended_at),
      evidence: attempt.evidence?.trim() || null,
      superseded: attempt.superseded,
      writerHead: attempt.writer_head?.trim() || null,
      workerThreadId: attempt.worker_thread_id ?? null,
    };
  });
}

export function formatterList(values: readonly string[]): string {
  if (values.length <= 1) return values[0] ?? "";
  return `${values.slice(0, -1).join(", ")} and ${values[values.length - 1]}`;
}
