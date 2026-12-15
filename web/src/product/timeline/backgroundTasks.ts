import type { JsonValue } from "../../api/types";
import type {
  BackgroundTaskKind,
  BackgroundTaskState,
  BackgroundTaskStatus,
  NoticeItem,
  StoppedTask,
  TimelineEntry,
  ToolHeartbeat,
} from "./types";

const KINDS: readonly BackgroundTaskKind[] = ["shell", "agent", "workflow"];
const TERMINAL_STATES: readonly Exclude<BackgroundTaskStatus, "running">[] = ["finished", "failed", "stopped"];

function asRecord(value: JsonValue | undefined): { [key in string]?: JsonValue } | null {
  if (value === undefined) return null;
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : null;
}

function asNonEmptyString(value: JsonValue | undefined): string | null {
  return typeof value === "string" && value.trim() !== "" ? value : null;
}

function asKind(value: JsonValue | undefined): BackgroundTaskKind | null {
  return typeof value === "string" && (KINDS as readonly string[]).includes(value)
    ? (value as BackgroundTaskKind)
    : null;
}

function asTerminalState(value: JsonValue | undefined): Exclude<BackgroundTaskStatus, "running"> {
  return typeof value === "string" && (TERMINAL_STATES as readonly string[]).includes(value)
    ? (value as Exclude<BackgroundTaskStatus, "running">)
    : "finished";
}

function asOptionalNumber(value: JsonValue | undefined): number | undefined {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined;
}

/** Display title for a background task: command first, then tool name, then taskId. */
export function backgroundTaskTitle(task: Pick<BackgroundTaskState, "command" | "tool" | "taskId">): string {
  const command = task.command?.trim();
  if (command) return command;
  const tool = task.tool?.trim();
  if (tool) return tool;
  return task.taskId;
}

/** True for notice codes emitted when a background task finishes, fails, or is stopped. */
export function isBackgroundTaskNoticeCode(code: string | null): boolean {
  return (
    code === "background.task.finished" ||
    code === "background.task.failed" ||
    code === "background.task.stopped"
  );
}

/** Formats heartbeat elapsed seconds as "45s" or "N min" for active run status. */
export function formatHeartbeatDuration(seconds: number): string {
  const safe = Math.max(0, Math.floor(Number.isFinite(seconds) ? seconds : 0));
  if (safe < 60) return `${safe}s`;
  return `${Math.floor(safe / 60)} min`;
}

/** Formats a concise status string for an active `tool.heartbeat` (e.g. "Running Bash · 2 min"). */
export function formatHeartbeatStatus(heartbeat: ToolHeartbeat): string {
  const dur = formatHeartbeatDuration(heartbeat.elapsedSecs);
  const first = heartbeat.tools[0];
  if (first && heartbeat.tools.length === 1) return `Running ${first} · ${dur}`;
  if (first && heartbeat.tools.length > 1) return `Running ${first} +${heartbeat.tools.length - 1} · ${dur}`;
  return `Running ${heartbeat.inFlight} ${heartbeat.inFlight === 1 ? "tool" : "tools"} · ${dur}`;
}

export interface BackgroundTaskPatchResult {
  notice?: Omit<NoticeItem, "key" | "seq" | "ts" | "runId">;
  timeline?: Pick<TimelineEntry, "label" | "detail" | "tone">;
}

/**
 * Applies `background.task.started`, `background.task.progress`, or `background.task.ended`
 * to the mutable `tasks` map in a projection fold.
 */
export function applyBackgroundTaskEvent(
  tasks: Record<string, BackgroundTaskState>,
  name: string,
  value: JsonValue,
  ts: string,
): BackgroundTaskPatchResult | null {
  const body = asRecord(value);
  const taskId = asNonEmptyString(body?.taskId);
  if (!body || !taskId) return null;
  const existing = tasks[taskId];

  if (name === "background.task.started") {
    const kind = asKind(body.kind) ?? existing?.kind ?? "shell";
    const startedAt = asNonEmptyString(body.startedAt) ?? existing?.startedAt ?? ts;
    const toolCallId = body.toolCallId !== undefined ? (asNonEmptyString(body.toolCallId) ?? null) : existing?.toolCallId;
    const command = body.command !== undefined ? (asNonEmptyString(body.command) ?? null) : existing?.command;
    const tool = body.tool !== undefined ? (asNonEmptyString(body.tool) ?? null) : existing?.tool;
    const cwd = body.cwd !== undefined ? (asNonEmptyString(body.cwd) ?? null) : existing?.cwd;
    const stoppable = typeof body.stoppable === "boolean" ? body.stoppable : (existing?.stoppable ?? false);
    const next: BackgroundTaskState = {
      ...existing,
      taskId,
      kind,
      startedAt,
      state: "running",
      stoppable,
      ...(toolCallId !== undefined ? { toolCallId } : {}),
      ...(command !== undefined ? { command } : {}),
      ...(tool !== undefined ? { tool } : {}),
      ...(cwd !== undefined ? { cwd } : {}),
    };
    tasks[taskId] = next;
    return {
      timeline: {
        label: "Background task started",
        detail: backgroundTaskTitle(next),
        tone: "neutral",
      },
    };
  }

  if (name === "background.task.progress") {
    const toolCallId = asNonEmptyString(body.toolCallId) ?? existing?.toolCallId ?? null;
    const outputTail = typeof body.outputTail === "string" ? body.outputTail : existing?.outputTail;
    const elapsedSecs = asOptionalNumber(body.elapsedSecs) ?? existing?.elapsedSecs;
    const logPath = body.logPath !== undefined ? (asNonEmptyString(body.logPath) ?? null) : existing?.logPath;
    tasks[taskId] = {
      taskId,
      kind: existing?.kind ?? "shell",
      startedAt: existing?.startedAt ?? ts,
      state: existing?.state ?? "running",
      stoppable: existing?.stoppable ?? false,
      ...existing,
      ...(toolCallId !== undefined ? { toolCallId } : {}),
      ...(outputTail !== undefined ? { outputTail } : {}),
      ...(elapsedSecs !== undefined ? { elapsedSecs } : {}),
      ...(logPath !== undefined ? { logPath } : {}),
    };
    return {};
  }

  if (name === "background.task.ended") {
    const state = asTerminalState(body.state);
    const kind = asKind(body.kind) ?? existing?.kind ?? "shell";
    const endedAt = asNonEmptyString(body.endedAt) ?? ts;
    const toolCallId = asNonEmptyString(body.toolCallId) ?? existing?.toolCallId ?? null;
    const exitCode = typeof body.exitCode === "number" && Number.isFinite(body.exitCode)
      ? body.exitCode
      : body.exitCode === null
        ? null
        : existing?.exitCode;
    const reason = asNonEmptyString(body.reason) ?? existing?.reason ?? null;
    const outputTail = typeof body.outputTail === "string" && body.outputTail.length > 0
      ? body.outputTail
      : existing?.outputTail;

    const next: BackgroundTaskState = {
      ...existing,
      taskId,
      kind,
      startedAt: existing?.startedAt ?? ts,
      endedAt,
      state,
      stoppable: existing?.stoppable ?? false,
      ...(toolCallId !== undefined ? { toolCallId } : {}),
      ...(exitCode !== undefined ? { exitCode } : {}),
      ...(reason !== null ? { reason } : {}),
      ...(outputTail !== undefined ? { outputTail } : {}),
    };
    tasks[taskId] = next;

    const subject = backgroundTaskTitle(next);
    const suffix = reason
      ? `: ${reason}`
      : typeof exitCode === "number" && (state === "failed" || exitCode !== 0)
        ? ` (exit ${exitCode})`
        : "";
    const text =
      state === "failed"
        ? `${subject} failed${suffix}`
        : state === "stopped"
          ? `${subject} stopped${suffix}`
          : `${subject} finished${suffix}`;
    const label =
      state === "failed"
        ? "Background task failed"
        : state === "stopped"
          ? "Background task stopped"
          : "Background task finished";

    return {
      notice: {
        kind: "notice",
        tone: state === "failed" ? "error" : "neutral",
        text,
        code: `background.task.${state}`,
      },
      timeline: {
        label,
        detail: reason ? `${subject} — ${reason}` : typeof exitCode === "number" ? `${subject} (exit ${exitCode})` : subject,
        tone: state === "failed" ? "error" : "neutral",
      },
    };
  }

  return null;
}

/** Parses `tool.heartbeat` into a `ToolHeartbeat` or `null` when no tools are in flight. */
export function parseToolHeartbeat(value: JsonValue, ts: string): ToolHeartbeat | null {
  const body = asRecord(value);
  if (!body) return null;
  const inFlight = asOptionalNumber(body.in_flight);
  if (inFlight === undefined || inFlight <= 0) return null;
  const elapsedSecs = Math.max(0, asOptionalNumber(body.elapsed_secs) ?? 0);
  const tools = Array.isArray(body.tools)
    ? body.tools.filter((entry): entry is string => typeof entry === "string" && entry.trim() !== "")
    : [];
  return { inFlight, elapsedSecs, tools, at: ts };
}

/** Parses one `background.stopped` task entry; ignores workflows and missing taskIds. */
export function readStoppedTask(value: JsonValue): StoppedTask | null {
  const body = asRecord(value);
  const taskId = body?.taskId;
  const taskType = typeof body?.taskType === "string" ? body.taskType : "";
  if (typeof taskId !== "string" || taskId === "" || taskType === "local_workflow") return null;
  const description = typeof body?.description === "string" && body.description !== "" ? body.description : null;
  return { taskId, taskType, description };
}
