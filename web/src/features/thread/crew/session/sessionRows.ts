import type { SessionAttempt } from "../../../../generated/SessionAttempt";
import type { SessionJob } from "../../../../generated/SessionJob";
import type { SessionPlanItem } from "../../../../generated/SessionPlanItem";
import type { SessionTask } from "../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../generated/SessionWorker";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import { hasRecordedEvidence } from "../../../crew";
import {
  sessionDurableProgressOf,
  sessionStatsOf,
  type SessionDurableProgress,
  type SessionStatsView,
} from "./progress/sessionProgress";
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
import {
  WORKER_GROUP_ORDER,
  sessionCheckpointOf,
  sessionPlanRecoveryOf,
  type SessionCheckpoint,
  type SessionPlanRecovery,
  type Tone,
  type WorkerGroup,
} from "./sessionTypes";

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
  /** Attempt/task id named for motion triggers; same value as task_id. */
  attemptId: string | null;
  attemptNumber: number | null;
  /** The worker's own last reported plan, in source order; empty when unavailable. */
  plan: readonly SessionPlanItem[];
  planRevision: number | null;
  planUpdatedAt: string | null;
  lastKnownAt: string | null;
  approvalId: string | null;
  questionId: string | null;
  failureEventId: string | null;
  verifiedResult: boolean | null;
  candidateRevision: string | null;
  /** The latest Chief checkpoint request/ack for this worker's attempt, when one is recorded. */
  checkpoint: SessionCheckpoint | null;
  /** F5: this worker's own plan restore state, when it asked for one for the current compaction. */
  planRecovery: SessionPlanRecovery | null;
  /** S10: the last persisted resume/hold audit snapshot; null when none is recorded. */
  progress: SessionDurableProgress | null;
  /** S4: worker-scoped usage/selection readings; null when the worker has no thread or none are reported. */
  stats: SessionStatsView | null;
}

function attemptForWorker(worker: SessionWorker, tasks: readonly SessionTask[]): { attempt: SessionAttempt; ordinal: number } | null {
  if (!worker.task_id) return null;
  const task = tasks.find((entry) => entry.id === worker.task_id);
  if (!task) return null;
  const candidates = task.attempts
    .map((attempt, index) => ({ attempt, ordinal: index + 1 }))
    .filter(
      ({ attempt }) =>
        attempt.bot_id === worker.bot_id ||
        Boolean(worker.worker_thread_id && attempt.worker_thread_id === worker.worker_thread_id),
    );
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
    const aStamp = a.last_known_at ?? a.last_activity_at;
    const bStamp = b.last_known_at ?? b.last_activity_at;
    const aTime = aStamp ? Date.parse(aStamp) : Number.NaN;
    const bTime = bStamp ? Date.parse(bStamp) : Number.NaN;
    if (!Number.isNaN(aTime) && !Number.isNaN(bTime) && aTime !== bTime) return bTime - aTime;
    if (!Number.isNaN(aTime) !== !Number.isNaN(bTime)) return Number.isNaN(aTime) ? 1 : -1;
    return workerNameOf(a).localeCompare(workerNameOf(b));
  });
  return sorted.map((worker) => {
    const group = workerGroupOf(worker.group);
    const task = worker.task_id
      ? tasks.find((entry) => entry.id === worker.task_id || entry.attempts.some((attempt) => attempt.task_id === worker.task_id || attempt.task_id === worker.attempt_id)) ?? null
      : null;
    const attempt = attemptForWorker(worker, tasks);
    const startedAt = attempt?.attempt.started_at ?? null;
    // Elapsed is the session view's own elapsed seconds when reported; otherwise it starts at the
    // attempt's start and stays unknown without one, never guessed from the last activity timestamp.
    const elapsedSecs = toCount(worker.elapsed_secs);
    const elapsed = elapsedSecs !== null ? formatElapsedMs(elapsedSecs * 1000) : elapsedSince(startedAt, now);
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
      attemptId: worker.attempt_id?.trim() || worker.task_id?.trim() || null,
      attemptNumber: worker.attempt_number ?? attempt?.ordinal ?? null,
      plan: worker.plan ?? [],
      planRevision: worker.plan_revision ?? null,
      planUpdatedAt: worker.plan_updated_at ?? null,
      lastKnownAt: worker.last_known_at ?? null,
      approvalId: worker.approval_id?.trim() || null,
      questionId: worker.question_id?.trim() || null,
      failureEventId: worker.failure_event_id?.trim() || null,
      verifiedResult: worker.verified_result ?? null,
      candidateRevision: worker.candidate_revision?.trim() || null,
      checkpoint: sessionCheckpointOf(worker.checkpoint) ?? sessionCheckpointOf(attempt?.attempt.checkpoint),
      planRecovery: sessionPlanRecoveryOf(worker),
      progress: sessionDurableProgressOf(worker.progress),
      stats: sessionStatsOf(worker.stats),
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
export function verificationCopyOf(reading: string, taskState?: string): VerificationCopy {
  const completed = taskState === undefined || taskState === "completed";
  switch (reading) {
    case "verified":
      return completed
        ? { label: "Verified", tone: "good", detail: "Required checks passed for the current candidate." }
        : { label: "Verification pending", tone: "wait", detail: "Task is not complete; verification waits until completion." };
    case "pending":
      return completed
        ? { label: "Checklist complete · Verification pending", tone: "wait", detail: "A required check has not arrived for the current candidate." }
        : { label: "Verification pending", tone: "wait", detail: "A required check has not arrived for the current candidate." };
    case "stale":
      return { label: "Verification stale", tone: "wait", detail: "A prior pass was superseded; evidence for the current candidate is missing." };
    case "failed":
      return { label: "Verification failed", tone: "bad", detail: "The latest required check failed." };
    case "unknown":
      return completed
        ? { label: "Completed · Verification unknown", tone: "muted", detail: "The task is complete, with no recorded evidence for the current candidate." }
        : { label: "Verification unknown", tone: "muted", detail: "No verification evidence is recorded for the current candidate." };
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
    const verification = verificationCopyOf(task.verification, task.state);
    switch (task.state) {
      case "completed": {
        const verifiedWithEvidence =
          task.verification === "verified" &&
          Boolean(latestAttempt && !latestAttempt.superseded && hasRecordedEvidence(latestAttempt.evidence));
        const meta = verifiedWithEvidence
          ? "Verified"
          : task.verification === "verified"
            ? "Unknown evidence"
            : task.verification === "not_required"
              ? "Complete"
              : task.verification === "unknown"
                ? "Verification unknown"
                : task.verification === "failed"
                  ? "Verification failed"
                  : task.verification === "stale"
                    ? "Verification stale"
                    : "Verification pending";
        const tone = task.verification === "verified" && !verifiedWithEvidence ? "muted" : verification.tone;
        const ended = shortClock(latestAttempt?.ended_at);
        return {
          task,
          title: task.title,
          meta,
          tone,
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
      case "needs_person":
        return {
          task,
          title: task.title,
          meta: "Needs person",
          tone: "wait",
          detail: "Automatic resume paused" + (owner ? " · " + owner : "") + " · Resume is manual",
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
  exitCode: number | null;
  failureReason: string | null;
  /** null when the service did not report whether output was recorded (older payload). */
  outputAvailable: boolean | null;
  outputTail: string | null;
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

function jobDuration(job: SessionJob, now: number): string | null {
  const seconds = toCount(job.elapsed_secs);
  if (seconds !== null) return formatElapsedMs(seconds * 1000);
  if (job.state === "running") return elapsedSince(job.started_at, now);
  if (job.ended_at && job.started_at) {
    const started = Date.parse(job.started_at);
    const ended = Date.parse(job.ended_at);
    if (!Number.isNaN(started) && !Number.isNaN(ended) && ended >= started) {
      return formatElapsedMs(ended - started);
    }
  }
  return null;
}

export function buildJobRows(jobs: readonly SessionJob[], workers: readonly SessionWorker[], tasks: readonly SessionTask[], now = Date.now()): JobRow[] {
  return jobs.map((job) => {
    const state = jobStateCopy(job.state);
    const duration = jobDuration(job, now);
    const sourceLabel = jobSourceLabel(job, workers, tasks);
    const exitCode = toCount(job.exit_code);
    const failureReason = job.failure_reason?.trim() || null;
    const outputAvailable = job.output_available ?? null;
    const outputTail = job.output_tail?.trim() || null;
    const parts = [state.label];
    if (exitCode !== null) parts.push("exit " + exitCode);
    if (duration) parts.push(duration);
    if (failureReason) parts.push(failureReason);
    parts.push(sourceLabel);
    return {
      job,
      title: job.title.trim() || job.task_id,
      meta: job.state === "running" ? (duration ?? state.label) : state.label,
      tone: state.tone,
      detail: parts.join(" · "),
      duration,
      stateLabel: state.label,
      sourceLabel,
      exitCode,
      failureReason,
      outputAvailable,
      outputTail,
    };
  });
}

export interface EnvironmentRow {
  label: string;
  value: string;
  missing?: boolean;
}

const HOST_OS_LABEL: Record<string, string> = { macos: "this Mac", windows: "this Windows PC", linux: "this Linux machine" };
const RUNTIME_TIER_LABEL: Record<string, string> = { native: "native", acp: "ACP", agui: "AGUI", terminal: "terminal" };
const PROFILE_KIND_LABEL: Record<string, string> = { native: "Native engine profile", acp: "Orbyn-owned ACP profile" };

/** "Local service · this Mac", or the raw host with its OS family when it is another value. */
export function executionHostLabel(env: Pick<ThreadSessionView["environment"], "execution_host" | "execution_host_os">): { value: string; missing: boolean } {
  const host = env.execution_host?.trim();
  if (!host) return { value: "Unknown", missing: true };
  const base = host === "local_service" ? "Local service" : host;
  const os = env.execution_host_os?.trim();
  const osLabel = os ? (HOST_OS_LABEL[os] ?? os) : null;
  return { value: osLabel ? base + " · " + osLabel : base, missing: false };
}

/** The runtime identity the service last knew for the thread's engine. */
export function runtimeLabel(env: Pick<ThreadSessionView["environment"], "runtime_engine" | "runtime_name" | "runtime_version" | "runtime_tier" | "runtime_installed">): { value: string; missing: boolean } {
  const name = env.runtime_name?.trim() || env.runtime_engine?.trim();
  if (!name) return { value: "Unknown", missing: true };
  const parts = [name];
  if (env.runtime_version?.trim()) parts.push(env.runtime_version.trim());
  if (env.runtime_tier?.trim()) parts.push(RUNTIME_TIER_LABEL[env.runtime_tier.trim()] ?? env.runtime_tier.trim());
  if (env.runtime_installed === false) parts.push("not installed");
  return { value: parts.join(" · "), missing: false };
}

export function profileLabel(env: Pick<ThreadSessionView["environment"], "profile_kind">): { value: string; missing: boolean } {
  const kind = env.profile_kind?.trim();
  if (!kind) return { value: "Unknown", missing: true };
  return { value: PROFILE_KIND_LABEL[kind] ?? kind, missing: false };
}

/** Environment facts the session view carries; unreported host, runtime or profile facts stay Unknown. */
export function environmentRows(env: ThreadSessionView["environment"]): EnvironmentRow[] {
  const rows: EnvironmentRow[] = [
    { label: "Project", value: env.trusted ? env.project_name : `${env.project_name} · not trusted` },
    { label: "Checkout", value: env.branch ? `${env.project_name} · ${env.branch}` : "Unknown", missing: !env.branch },
  ];
  if (env.worktree) rows.push({ label: "Worktree", value: env.worktree });
  if (env.baseline_head) rows.push({ label: "Baseline", value: env.baseline_head.slice(0, 7) });
  rows.push({ label: "Goal", value: env.goal_state ?? "No goal", missing: !env.goal_state });
  const host = executionHostLabel(env);
  rows.push({ label: "Execution host", value: host.value, ...(host.missing ? { missing: true } : {}) });
  const runtime = runtimeLabel(env);
  rows.push({ label: "Runtime", value: runtime.value, ...(runtime.missing ? { missing: true } : {}) });
  const profile = profileLabel(env);
  rows.push({ label: "Profile", value: profile.value, ...(profile.missing ? { missing: true } : {}) });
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
