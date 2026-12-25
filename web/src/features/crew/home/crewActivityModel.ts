import type { BackgroundRun } from "../../../generated/BackgroundRun";
import type { BackgroundStopReason } from "../../../generated/BackgroundStopReason";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { FlowCrewRow } from "../../../generated/FlowCrewRow";
import type { FlowTaskRow } from "../../../generated/FlowTaskRow";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import {
  isBotFaceStyle,
  isBotFailed,
  isBotWaitingApproval,
  type BotFaceStyle,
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
  looksLikeInternalId,
  type PlainStatusKey,
} from "./crewFormat";

export type ActivityFilter = "all" | "reviewer";
export type ActivityOutcome = "running" | "finished" | "blocked" | "attention" | "cancelled";

export interface BuildActivityOptions {
  unavailableFlowCrews?: ReadonlySet<string>;
  flowTasksByCrew?: Record<string, readonly FlowTaskRow[]>;
  threadBots?: Record<string, readonly DelegatedBotSummary[]>;
  threadTitles?: Record<string, string>;
  projectName?: string;
}

export interface ActivityBot {
  /** Present only when a bot explicitly identifies a task on the queried channel. */
  reportedTaskId?: string | null;
  id: string;
  threadId: string;
  workerThreadId?: string | null;
  name: string;
  role: BotRole;
  botRole: CanonicalBotRole;
  faceStyle?: BotFaceStyle;
  status: PlainStatusKey;
  summary: string | null;
}

export interface ActivityItem {
  flowCrewId?: string;
  staleTask?: boolean;
  taskState?: string;
  bots?: ActivityBot[];
  id: string;
  taskId: string | null;
  threadId: string | null;
  role: BotRole;
  botRole: CanonicalBotRole;
  faceStyle?: BotFaceStyle;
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

export const OUTCOME_FOR_STATUS: Record<PlainStatusKey, ActivityOutcome> = {
  working: "running",
  waiting: "attention",
  done: "finished",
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

/** Only the channel reports bot identity. Never infer a reviewer from task text or a failed stage. */
function reportedBots(threadId: string, bots: readonly DelegatedBotSummary[]): ActivityBot[] {
  const rows = bots.map((bot) => {
    const role = HOME_ROLE_FROM_CREW_BOT[bot.role] ?? "build";
    const botRole = CANONICAL_FROM_CREW_BOT[bot.role] ?? (bot.role as CanonicalBotRole);
    const status = isBotWaitingApproval(bot) ? "waiting" : isBotFailed(bot) ? "failed" : BOT_SESSION_STATUS[bot.state];
    return {
      id: bot.bot_id, threadId, workerThreadId: bot.worker_thread_id,
      reportedTaskId: bot.thread_id === threadId ? bot.active_task_id : null,
      name: friendlyBotName(looksLikeInternalId(bot.bot_name) ? null : bot.bot_name, botRole),
      role, botRole,
      faceStyle: isBotFaceStyle(bot.face_style) ? bot.face_style : "mochi",
      status,
      summary: formatScrubbedError(status === "failed" ? bot.last_error : status === "done" ? bot.last_summary : bot.status_label),
    };
  });
  const names = new Map<string, string[]>();
  for (const row of rows) {
    const ids = names.get(row.name) ?? [];
    ids.push(row.id);
    names.set(row.name, ids);
  }
  for (const ids of names.values()) ids.sort();
  return rows.map((row) => {
    const ids = names.get(row.name)!;
    return ids.length > 1 ? { ...row, name: `${row.name} ${ids.indexOf(row.id) + 1}` } : row;
  });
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
  const byTask = new Map<string, ActivityBot[]>();
  const byThread = new Map<string, ActivityBot[]>();
  const seenTaskIds = new Set<string>();
  // Flow owns the live task state. Keep the background crew's title when merging the same run.
  const backgroundRuns = new Map<string, { taskId: string; name: string }>();
  for (const crew of bgRead?.crews ?? []) {
    for (const run of bgRead?.runs[crew.id] ?? []) {
      if (run.task_id && run.crew_id === crew.id) backgroundRuns.set(run.id, { taskId: run.task_id, name: crew.name });
    }
  }
  const taskCrews = new Map<string, string | undefined>();
  for (const crew of flowCrews ?? []) {
    for (const task of opts?.flowTasksByCrew?.[crew.id] ?? []) {
      const ambiguous = taskCrews.has(task.id) && taskCrews.get(task.id) !== crew.id;
      taskCrews.set(task.id, ambiguous ? undefined : crew.id);
    }
  }
  const channels = Object.entries(opts?.threadBots ?? {}).map(([threadId, bots]) =>
    [threadId, bots.filter((bot) => bot.thread_id === threadId)] as const);

  for (const [threadId, bots] of channels) {
    const reports = reportedBots(threadId, bots);
    byThread.set(threadId, reports);
    bots.forEach((bot, index) => {
      const task = bot.active_task_id;
      if (task) byTask.set(task, [...(byTask.get(task) ?? []), reports[index]!]);
    });
  }

  for (const crew of flowCrews ?? []) {
    const crewTasks = opts?.flowTasksByCrew?.[crew.id];
    if (crewTasks && crewTasks.length > 0) {
      const background = backgroundRuns.get(crew.id);
      for (const task of crewTasks) {
        if (seenTaskIds.has(task.id)) continue;
        seenTaskIds.add(task.id);
        const plainStatus = statusForFlowTask(task);
        const bots = byTask.get(task.id) ?? [];
        const owner = bots.find((bot) => bot.id === task.owner || bot.name === task.owner) ?? (bots.length === 1 ? bots[0] : undefined);
        const role = owner?.role ?? "custom";
        const botRole = owner?.botRole ?? "custom";
        const botName = owner?.name ?? (looksLikeInternalId(task.owner) ? "Team" : friendlyBotName(task.owner));
        const active = plainStatus === "working" || plainStatus === "waiting";
        const checks = task.cells.find((cell) => cell.stage === "checks");
        const checkLabel = checks?.of && checks.passed != null ? `${checks.passed} of ${checks.of} checks passed` : null;
        const errorMessage = task.stop_detail === "worker_stopped_twice"
          ? "Worker stopped again after resuming once."
          : task.could_not_start
            ? "Task could not start on the configured engine."
            : null;
        items.push({
          id: `task:${task.id}`,
          taskId: task.id,
          taskState: task.state,
          staleTask: opts?.unavailableFlowCrews?.has(crew.id),
          flowCrewId: opts?.unavailableFlowCrews?.has(crew.id) ? undefined : taskCrews.get(task.id),
          threadId: bots.length && bots.every((bot) => bot.threadId === bots[0]?.threadId) ? bots[0]!.threadId : null,
          bots,
          role,
          botRole,
          faceStyle: owner?.faceStyle,
          roleLabel: botName,
          botName,
          title: friendlyTaskTitle(background?.taskId === task.id ? background.name : task.name, "Team task"),
          meta: [bots.length ? opts?.projectName : "Workspace", checkLabel, task.engine, task.round > 1 ? `Round ${task.round}` : null, when(task.updated_at)].filter(Boolean).join(" · "),
          plainStatus,
          statusLabel: task.state === "cancelled" ? "Cancelled" : task.state === "stopped" ? "Stopped" : PLAIN_STATUS[plainStatus].label,
          botState: botStateForPlainStatus(plainStatus),
          active,
          outcome: task.state === "cancelled" ? "cancelled" : OUTCOME_FOR_STATUS[plainStatus],
          errorMessage,
        });
      }
      continue;
    }

    const active = crew.tasks > crew.finished;
    const plainStatus: PlainStatusKey = active ? "working" : "done";
    const role: BotRole = "custom";
    const botRole = toCanonicalBotRole(role);
    const botName = "Team";
    items.push({
      id: `flow:${crew.id}`,
      taskId: null,
      threadId: null,
      role,
      botRole,
      roleLabel: botName,
      botName,
      title: friendlyTaskTitle(crew.label, active ? "Active team run" : "Completed team run"),
      meta: `Workspace · ${crew.tasks} ${crew.tasks === 1 ? "task" : "tasks"} · ${crew.finished} finished · ${when(crew.updated_at)}`,
      plainStatus,
      statusLabel: PLAIN_STATUS[plainStatus].label,
      botState: botStateForPlainStatus(plainStatus),
      active,
      outcome: active ? "running" : "finished",
      errorMessage: null,
    });
  }

  if (bgRead) {
    const crewMap = new Map(bgRead.crews.map((crew) => [crew.id, crew]));
    for (const [crewId, runs] of Object.entries(bgRead.runs)) {
      const crew = crewMap.get(crewId);
      for (const run of runs) {
        if (run.task_id && seenTaskIds.has(run.task_id)) continue;
        if (run.task_id) seenTaskIds.add(run.task_id);
        const running = run.state === "running";
        const waiting = run.state === "needs_review";
        const stopped = run.state === "stopped";
        const plainStatus: PlainStatusKey = running ? "working" : waiting ? "waiting" : stopped ? "failed" : "done";
        const role: BotRole = waiting || run.review_waiting || (run.stop_reason === "engine_error" && !!run.review_reason?.match(/Reviewer model/i)) ? "review" : "custom";
        const botRole = toCanonicalBotRole(role);
        const botName = "Background job";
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
          bots: run.task_id ? byTask.get(run.task_id) : undefined,
          taskId: run.task_id ?? null,
          threadId: null,
          role,
          botRole,
          faceStyle: run.task_id && byTask.get(run.task_id)?.length === 1 ? byTask.get(run.task_id)![0]!.faceStyle : undefined,
          roleLabel: botName,
          botName,
          title: friendlyTaskTitle(crew?.name ?? run.id, "Background review"),
          meta: [opts?.projectName, `${run.turns_spent} turns · ${run.minutes_spent} min`, when(run.updated_at)].filter(Boolean).join(" · "),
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

  for (const [threadId, bots] of channels) {
    const threadTitle = opts?.threadTitles?.[threadId];
    for (const [index, bot] of bots.entries()) {
      if (bot.active_task_id && seenTaskIds.has(bot.active_task_id)) continue;
      const hasSettledSignal = Boolean(bot.last_summary?.trim()) || Boolean(bot.last_error?.trim())
        || SETTLED_BOT_LABEL_RE.test(bot.status_label.trim());
      if (bot.state === "dormant" && !bot.active_task_id && bot.queue_depth === 0 && !hasSettledSignal) continue;
      const report = byThread.get(threadId)![index]!;
      const reports = bot.active_task_id ? byTask.get(bot.active_task_id)! : [report];
      if (bot.active_task_id) seenTaskIds.add(bot.active_task_id);
      const shared = reports.length > 1;
      const mixed = reports.some((entry) => entry.status !== report.status);
      const role = shared ? "custom" : report.role;
      const botRole = shared ? "custom" : report.botRole;
      const botName = shared ? `${reports.length} bots` : report.name;
      const plainStatus = mixed
        ? reports.some((entry) => entry.status === "working") ? "working"
          : reports.some((entry) => entry.status === "failed") ? "failed" : "waiting"
        : report.status;
      const statusText = friendlyTaskTitle(bot.status_label, "");
      const meta = [opts?.projectName, !shared && !report.summary ? statusText : null, !shared && bot.queue_depth > 0 ? `${bot.queue_depth} queued` : null].filter(Boolean).join(" · ") || "Thread session";
      const errorMessage = !shared && plainStatus === "failed" ? report.summary : null;
      items.push({
        id: `bot:${threadId}:${bot.bot_id}`, bots: reports,
        taskId: bot.active_task_id ?? null,
        threadId: reports.every((entry) => entry.threadId === threadId) ? threadId : null,
        role,
        botRole,
        faceStyle: shared ? undefined : report.faceStyle,
        roleLabel: botName,
        botName,
        title: friendlyTaskTitle(threadTitle, (!shared && statusText) || `${botName} session`),
        meta,
        plainStatus,
        statusLabel: mixed ? "Mixed outcomes" : PLAIN_STATUS[plainStatus].label,
        botState: botStateForPlainStatus(plainStatus),
        active: plainStatus === "working",
        outcome: OUTCOME_FOR_STATUS[plainStatus],
        errorMessage,
      });
    }
  }

  return items;
}
