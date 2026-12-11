import type { BackgroundRun } from "../../../generated/BackgroundRun";
import type { BackgroundStopReason } from "../../../generated/BackgroundStopReason";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { FlowCrewRow } from "../../../generated/FlowCrewRow";
import type { FlowTaskRow } from "../../../generated/FlowTaskRow";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import {
  isBotFailed,
  isBotWaitingApproval,
  type BotRole as CanonicalBotRole,
  type BotState,
} from "../bot-faces";
import { when } from "../flow/live/model";
import { toCanonicalBotRole, type HomeBotRole as BotRole } from "./botRole";
import {
  PLAIN_STATUS,
  botStateForPlainStatus,
  formatScrubbedError,
  friendlyBotName,
  friendlyTaskTitle,
  type PlainStatusKey,
} from "./crewFormat";

export type ActivityFilter = "all" | "reviewer";
export type ActivityOutcome = "running" | "passed" | "blocked" | "attention";

export interface BuildActivityOptions {
  flowTasksByCrew?: Record<string, readonly FlowTaskRow[]>;
  threadBots?: Record<string, readonly DelegatedBotSummary[]>;
  threadTitles?: Record<string, string>;
}

export interface ActivityItem {
  id: string;
  taskId: string | null;
  threadId: string | null;
  role: BotRole;
  botRole: CanonicalBotRole;
  roleLabel: string;
  botName: string;
  title: string;
  meta: string;
  plainStatus: PlainStatusKey;
  statusLabel: string;
  botState: BotState;
  active: boolean;
  outcome: ActivityOutcome;
  errorMessage: string | null;
}

const STOP_REASON_COPY: Record<BackgroundStopReason, string> = {
  budget: "Stopped at run budget.",
  repeated_failure: "Stopped after repeated failures.",
  engine_error: "Reviewer engine stopped with an error.",
  disabled: "Turned off.",
};

const NOT_STARTED_COPY: Record<string, string> = {
  disk_low: "Not started: not enough free disk space.",
  no_engine: "Not started: no Reviewer engine configured.",
  folder_untrusted: "Not started: project folder is not trusted.",
};

const OUTCOME_FOR_STATUS: Record<PlainStatusKey, ActivityOutcome> = {
  working: "running",
  waiting: "attention",
  done: "passed",
  failed: "blocked",
};

const HOME_ROLE_FROM_CREW_BOT: Partial<Record<CrewBotRole, BotRole>> = {
  reviewer: "review",
  researcher: "research",
  architect: "chief",
  designer: "design",
  tester: "qa",
  custom: "custom",
};

const CANONICAL_FROM_CREW_BOT: Partial<Record<CrewBotRole, CanonicalBotRole>> = {
  architect: "chief_of_staff",
  tester: "qa",
};

const BOT_SESSION_STATUS: Record<DelegatedBotSummary["state"], PlainStatusKey> = {
  executing: "working",
  acquiring: "working",
  compacting: "working",
  queued: "working",
  paused: "waiting",
  retired: "done",
  dormant: "done",
};

const SETTLED_BOT_LABEL_RE = /^(?:done|failed|error|stopped)\b/i;

function runErrorMessage(run: BackgroundRun): string | null {
  const scrubbed = run.review_reason?.trim();
  if (scrubbed) return scrubbed;
  if (run.stop_reason) return STOP_REASON_COPY[run.stop_reason];
  if (run.reason_code && Object.hasOwn(NOT_STARTED_COPY, run.reason_code)) return NOT_STARTED_COPY[run.reason_code]!;
  return run.state === "stopped" ? "Reviewer run failed to complete." : null;
}

function roleForFlowTask(task: FlowTaskRow): BotRole {
  const kind = task.kind.toLowerCase();
  if (kind.includes("review")) return "review";
  if (kind.includes("research")) return "research";
  if (kind.includes("chief") || kind.includes("plan")) return "chief";
  const hasReviewSignal = task.cells.some(
    (c) => (c.stage === "code" || c.stage === "security" || c.stage === "finding") && (c.state === "running" || c.state === "failed" || c.state === "needs_you"),
  );
  return hasReviewSignal ? "review" : "build";
}

function statusForFlowTask(task: FlowTaskRow): PlainStatusKey {
  if (task.state === "failed" || task.state === "stopped" || task.could_not_start) return "failed";
  if (task.state === "needs_person" || task.cells.some((c) => c.state === "needs_you" || c.state === "review_waiting")) return "waiting";
  return task.state === "passed" || task.state === "cancelled" ? "done" : "working";
}

export function buildActivityItems(
  flowCrews: readonly FlowCrewRow[] | null | undefined,
  bgRead: BackgroundRead | null | undefined,
  opts?: BuildActivityOptions,
): ActivityItem[] {
  const items: ActivityItem[] = [];
  const taskThreadMap = new Map<string, string>();
  const seenTaskIds = new Set<string>();

  for (const [threadId, bots] of Object.entries(opts?.threadBots ?? {})) {
    for (const bot of bots) {
      if (bot.active_task_id) taskThreadMap.set(bot.active_task_id, threadId);
    }
  }

  for (const crew of flowCrews ?? []) {
    const crewTasks = opts?.flowTasksByCrew?.[crew.id];
    if (crewTasks && crewTasks.length > 0) {
      for (const task of crewTasks) {
        if (seenTaskIds.has(task.id)) continue;
        seenTaskIds.add(task.id);
        const plainStatus = statusForFlowTask(task);
        const role = roleForFlowTask(task);
        const botRole = toCanonicalBotRole(role);
        const botName = friendlyBotName(task.owner, botRole);
        const active = !["passed", "stopped", "cancelled"].includes(task.state);
        const errorMessage = task.stop_detail === "worker_stopped_twice"
          ? "Worker stopped again after resuming once."
          : task.could_not_start
            ? "Task could not start on the configured engine."
            : null;
        items.push({
          id: `task:${task.id}`,
          taskId: task.id,
          threadId: taskThreadMap.get(task.id) ?? null,
          role,
          botRole,
          roleLabel: botName,
          botName,
          title: friendlyTaskTitle(task.name, "Team task"),
          meta: [task.engine, task.round > 1 ? `Round ${task.round}` : null, when(task.updated_at)].filter(Boolean).join(" · "),
          plainStatus,
          statusLabel: PLAIN_STATUS[plainStatus].label,
          botState: botStateForPlainStatus(plainStatus),
          active,
          outcome: OUTCOME_FOR_STATUS[plainStatus],
          errorMessage,
        });
      }
      continue;
    }

    const active = crew.tasks > crew.finished;
    const plainStatus: PlainStatusKey = active ? "working" : "done";
    const role: BotRole = active ? "build" : "review";
    const botRole = toCanonicalBotRole(role);
    const botName = friendlyBotName(null, botRole);
    items.push({
      id: `flow:${crew.id}`,
      taskId: null,
      threadId: null,
      role,
      botRole,
      roleLabel: botName,
      botName,
      title: friendlyTaskTitle(crew.label, active ? "Active team run" : "Completed team run"),
      meta: `${crew.tasks} ${crew.tasks === 1 ? "task" : "tasks"} · ${crew.finished} finished · ${when(crew.updated_at)}`,
      plainStatus,
      statusLabel: PLAIN_STATUS[plainStatus].label,
      botState: botStateForPlainStatus(plainStatus),
      active,
      outcome: active ? "running" : "passed",
      errorMessage: null,
    });
  }

  if (bgRead) {
    const crewMap = new Map(bgRead.crews.map((crew) => [crew.id, crew]));
    for (const [crewId, runs] of Object.entries(bgRead.runs)) {
      const crew = crewMap.get(crewId);
      for (const run of runs) {
        const running = run.state === "running";
        const waiting = run.state === "needs_review";
        const stopped = run.state === "stopped";
        const plainStatus: PlainStatusKey = running ? "working" : waiting ? "waiting" : stopped ? "failed" : "done";
        const role: BotRole = running ? "build" : "review";
        const botRole = toCanonicalBotRole(role);
        const botName = friendlyBotName(null, botRole);
        const errorMessage = stopped || run.stop_reason === "engine_error" ? formatScrubbedError(runErrorMessage(run)) : null;
        const outcome: ActivityOutcome = running
          ? "running"
          : waiting
            ? "attention"
            : run.stop_reason === "engine_error" || run.reason_code === "no_engine"
              ? "attention"
              : "blocked";
        items.push({
          id: `bg:${run.id}`,
          taskId: run.task_id ?? null,
          threadId: null,
          role,
          botRole,
          roleLabel: botName,
          botName,
          title: friendlyTaskTitle(crew?.name ?? run.id, "Background review"),
          meta: `${run.turns_spent} turns · ${run.minutes_spent} min · ${when(run.started_at)}`,
          plainStatus,
          statusLabel: PLAIN_STATUS[plainStatus].label,
          botState: botStateForPlainStatus(plainStatus),
          active: running,
          outcome,
          errorMessage,
        });
      }
    }
  }

  for (const [threadId, bots] of Object.entries(opts?.threadBots ?? {})) {
    const threadTitle = opts?.threadTitles?.[threadId];
    for (const bot of bots) {
      if (bot.active_task_id && seenTaskIds.has(bot.active_task_id)) continue;
      const hasSettledSignal =
        Boolean(bot.last_summary?.trim())
        || Boolean(bot.last_error?.trim())
        || SETTLED_BOT_LABEL_RE.test(bot.status_label.trim());
      if (bot.state === "dormant" && !bot.active_task_id && bot.queue_depth === 0 && !hasSettledSignal) {
        continue;
      }
      const plainStatus: PlainStatusKey = isBotWaitingApproval(bot)
        ? "waiting"
        : isBotFailed(bot)
          ? "failed"
          : BOT_SESSION_STATUS[bot.state];
      const role = HOME_ROLE_FROM_CREW_BOT[bot.role] ?? "build";
      const botRole = CANONICAL_FROM_CREW_BOT[bot.role] ?? (bot.role as CanonicalBotRole);
      const botName = friendlyBotName(bot.bot_name, botRole);
      const statusText = friendlyTaskTitle(bot.status_label, "");
      const meta = [statusText, bot.queue_depth > 0 ? `${bot.queue_depth} queued` : null].filter(Boolean).join(" · ") || "Thread session";
      const errorMessage = bot.last_error ? formatScrubbedError(bot.last_error) : null;
      items.push({
        id: `bot:${threadId}:${bot.bot_id}`,
        taskId: bot.active_task_id ?? null,
        threadId,
        role,
        botRole,
        roleLabel: botName,
        botName,
        title: friendlyTaskTitle(threadTitle, statusText || `${botName} session`),
        meta,
        plainStatus,
        statusLabel: PLAIN_STATUS[plainStatus].label,
        botState: botStateForPlainStatus(plainStatus),
        active: plainStatus === "working",
        outcome: OUTCOME_FOR_STATUS[plainStatus],
        errorMessage,
      });
    }
  }

  return items;
}
