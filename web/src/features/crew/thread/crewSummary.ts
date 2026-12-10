import type { FlowEdge } from "../../../generated/FlowEdge";
import type { FlowLane } from "../../../generated/FlowLane";
import type { FlowNode } from "../../../generated/FlowNode";
import type { FlowRunPage } from "../../../generated/FlowRunPage";
import type { FlowTaskDetail } from "../../../generated/FlowTaskDetail";
import type { FlowTaskRow } from "../../../generated/FlowTaskRow";
import type { ThreadItem } from "../../../product/timeline/types";
import { cellOf, laneWord, STAGES, stageWord, taskFinal } from "../flow/live/model";
import { deliveryWord } from "../map/model";

export type SummaryTone = "ok" | "info" | "warn" | "err" | "neutral";

export interface CrewSummaryStatus {
  tone: SummaryTone;
  label: string;
}

export interface CrewSummaryStage {
  stage: string;
  name: string;
  tone: SummaryTone;
  text: string;
}

export interface CrewSummaryWorker {
  id: string;
  engine: string;
  taskName: string;
  kind: "passed" | "running" | "quiet" | "needs_you" | "failed" | "stopped";
  stateText: string;
  detailText: string | null;
}

export interface CrewSummaryLane {
  lane: string;
  group: string;
  engine: string | null;
  stateText: string;
  active: boolean;
}

export interface CrewSummaryModel {
  kind: "empty" | "active";
  taskTitle: string;
  status: CrewSummaryStatus;
  elapsed: string | null;
  sentence: string;
  tasksSentence: string;
  tailSentence: string | null;
  failedSentenceCount: number;
  stages: CrewSummaryStage[];
  workers: CrewSummaryWorker[];
  lanes: CrewSummaryLane[];
  failures: string[];
  notVerified: string[];
  primaryTaskId: string | null;
  hasRunning: boolean;
}

const ACTIVE_STATES = new Set(["briefed", "routed", "running", "verifying", "changed_approach"]);

/** True when a timeline tool item belongs to the Crew MCP surface. */
export function isCrewToolName(name: string): boolean {
  const bare = name.startsWith("mcp__") ? (name.split("__").pop() ?? name) : name;
  return bare.startsWith("crew_");
}

/** True when a thread's timeline already shows a Crew tool call before any task row exists. */
export function hasCrewToolCall(items: readonly ThreadItem[] | undefined): boolean {
  if (!items) return false;
  return items.some((item) => item.kind === "tool" && isCrewToolName(item.name));
}

/** Formats elapsed duration from `startIso` to `endMs` as compact human text (e.g. `4m 12s`, `15m`, `<1m`). */
export function formatElapsed(startIso: string, endMs: number): string | null {
  const startMs = Date.parse(startIso);
  if (Number.isNaN(startMs)) return null;
  const totalSecs = Math.max(0, Math.floor((endMs - startMs) / 1000));
  if (totalSecs < 60) return `${totalSecs}s`;
  const mins = Math.floor(totalSecs / 60);
  const secs = totalSecs % 60;
  if (mins < 60) return secs > 0 ? `${mins}m ${secs}s` : `${mins}m`;
  const hours = Math.floor(mins / 60);
  const remMins = mins % 60;
  return remMins > 0 ? `${hours}h ${remMins}m` : `${hours}h`;
}

function isFailedTask(row: FlowTaskRow): boolean {
  return row.state === "failed" || row.could_not_start;
}

export function isActiveTask(row: FlowTaskRow): boolean {
  return !row.could_not_start && ACTIVE_STATES.has(row.state);
}

export function pickPrimaryTask(tasks: readonly FlowTaskRow[]): FlowTaskRow | null {
  if (tasks.length === 0) return null;
  return (
    tasks.find((task) => task.state === "needs_person")
    ?? tasks.find(isFailedTask)
    ?? tasks.find(isActiveTask)
    ?? tasks[0]!
  );
}

function summaryStatus(
  tasks: readonly FlowTaskRow[],
  nodeByTask: ReadonlyMap<string, FlowNode>,
): CrewSummaryStatus {
  if (tasks.some(isFailedTask)) return { tone: "err", label: "Failed" };
  const needsYou = tasks.some((task) => {
    const node = nodeByTask.get(task.id);
    return task.state === "needs_person" || node?.quiet === "may_be_stuck";
  });
  if (needsYou) return { tone: "warn", label: "Needs you" };
  const active = tasks.filter(isActiveTask);
  if (active.length > 0) {
    const allQuiet = active.every((task) => nodeByTask.get(task.id)?.quiet === "quiet");
    return allQuiet ? { tone: "neutral", label: "Stale" } : { tone: "info", label: "Running" };
  }
  if (tasks.every((task) => task.state === "passed")) return { tone: "ok", label: "Passed" };
  if (tasks.some((task) => task.state === "stopped")) return { tone: "neutral", label: "Stopped" };
  return { tone: "neutral", label: "Cancelled" };
}

function checkSummary(tasks: readonly FlowTaskRow[]): { passed: number; of: number } {
  let passed = 0;
  let of = 0;
  for (const task of tasks) {
    const checks = cellOf(task, "checks");
    if (typeof checks.passed === "number") passed += checks.passed;
    if (typeof checks.of === "number") of += checks.of;
  }
  return { passed, of };
}

function workerRow(
  task: FlowTaskRow,
  node: FlowNode | undefined,
  edges: readonly FlowEdge[],
): CrewSummaryWorker {
  const engine = task.engine ?? node?.engine ?? "Worker";
  const taskName = task.name || "Untitled task";
  const checks = cellOf(task, "checks");
  const checkText =
    typeof checks.passed === "number" && typeof checks.of === "number"
      ? `${checks.passed} of ${checks.of} ${checks.of === 1 ? "check" : "checks"}`
      : null;

  if (isFailedTask(task)) {
    const failedChecks =
      typeof checks.passed === "number" && typeof checks.of === "number" && checks.of > checks.passed
        ? `${checks.of - checks.passed} of ${checks.of} checks failed`
        : task.could_not_start
          ? "Could not start"
          : null;
    return { id: task.id, engine, taskName, kind: "failed", stateText: "Failed", detailText: failedChecks };
  }

  if (task.state === "needs_person" || node?.quiet === "may_be_stuck") {
    const detailText = node?.quiet === "may_be_stuck" ? "May be stuck · 15 min" : "Needs you";
    return { id: task.id, engine, taskName, kind: "needs_you", stateText: detailText, detailText: null };
  }

  if (node?.quiet === "quiet" && isActiveTask(task)) {
    return { id: task.id, engine, taskName, kind: "quiet", stateText: "Quiet for 5 min", detailText: null };
  }

  if (isActiveTask(task)) {
    const edgeDelivery = node
      ? edges.find((edge) => edge.to === node.member && edge.delivery)?.delivery
      : undefined;
    const delivery = deliveryWord(edgeDelivery);
    if (task.state === "verifying") {
      return { id: task.id, engine, taskName, kind: "running", stateText: "Verifying", detailText: checkText };
    }
    if (delivery === "next turn") {
      return { id: task.id, engine, taskName, kind: "running", stateText: "Running", detailText: "next turn" };
    }
    return { id: task.id, engine, taskName, kind: "running", stateText: "Running", detailText: null };
  }

  if (task.state === "passed") {
    return { id: task.id, engine, taskName, kind: "passed", stateText: "Passed", detailText: checkText };
  }

  if (task.state === "stopped") {
    return { id: task.id, engine, taskName, kind: "stopped", stateText: "Stopped", detailText: null };
  }

  return { id: task.id, engine, taskName, kind: "stopped", stateText: "Cancelled", detailText: null };
}

function stageTone(tone: ReturnType<typeof stageWord>["tone"]): SummaryTone {
  return tone;
}

function laneSummary(lane: FlowLane): CrewSummaryLane {
  const active = !taskFinal(lane.state);
  return {
    lane: lane.lane,
    group: lane.group,
    engine: lane.engine ?? null,
    stateText: laneWord(lane),
    active,
  };
}

/** Builds the view model for the collapsed/expanded Crew summary card from live Crew Flow reads. */
export function buildCrewSummaryModel(input: {
  tasks: readonly FlowTaskRow[];
  mapNodes?: readonly FlowNode[];
  mapEdges?: readonly FlowEdge[];
  detail?: FlowTaskDetail | null;
  runPage?: FlowRunPage | null;
  nowMs?: number;
}): CrewSummaryModel {
  const { tasks, mapNodes = [], mapEdges = [], detail = null, runPage = null, nowMs = Date.now() } = input;
  const primary = pickPrimaryTask(tasks);
  if (!primary) {
    return {
      kind: "empty",
      taskTitle: "Crew summary",
      status: { tone: "neutral", label: "Idle" },
      elapsed: null,
      sentence: "The crew has not started a task yet.",
      tasksSentence: "The crew has not started a task yet.",
      tailSentence: null,
      failedSentenceCount: 0,
      stages: [],
      workers: [],
      lanes: [],
      failures: [],
      notVerified: [],
      primaryTaskId: null,
      hasRunning: false,
    };
  }

  const nodeByTask = new Map<string, FlowNode>();
  for (const node of mapNodes) {
    if (node.role === "worker" && node.task) nodeByTask.set(node.task, node);
  }

  const status = summaryStatus(tasks, nodeByTask);
  const hasRunning = tasks.some(isActiveTask);

  const startMs = tasks.reduce((min, task) => {
    const parsed = Date.parse(task.created_at);
    return Number.isNaN(parsed) ? min : Math.min(min, parsed);
  }, Number.POSITIVE_INFINITY);
  const endMs = hasRunning
    ? nowMs
    : tasks.reduce((max, task) => {
        const parsed = Date.parse(task.updated_at);
        return Number.isNaN(parsed) ? max : Math.max(max, parsed);
      }, 0);
  const elapsed =
    Number.isFinite(startMs) && endMs > 0
      ? formatElapsed(new Date(startMs).toISOString(), endMs)
      : null;

  const passedCount = tasks.filter((task) => task.state === "passed").length;
  const failedCount = tasks.filter(isFailedTask).length;
  const waitingCount = tasks.filter(
    (task) => task.state === "needs_person" || nodeByTask.get(task.id)?.quiet === "may_be_stuck",
  ).length;
  const checks = checkSummary(tasks);
  const notVerified = runPage?.not_verified ?? [];

  const tasksSentence = hasRunning
    ? `${passedCount} of ${tasks.length} ${tasks.length === 1 ? "task" : "tasks"} passed so far`
    : `${passedCount} of ${tasks.length} ${tasks.length === 1 ? "task" : "tasks"} passed`;

  const tailParts: string[] = [];
  if (hasRunning) {
    if (checks.of > 0) tailParts.push(`${checks.passed} of ${checks.of} checks run`);
  } else {
    if (waitingCount > 0) tailParts.push(`${waitingCount} waiting for you`);
    if (checks.of > 0) tailParts.push(`${checks.passed} of ${checks.of} checks passed`);
  }
  if (notVerified.length > 0) {
    tailParts.push(`${notVerified.length} ${notVerified.length === 1 ? "claim" : "claims"} not verified`);
  }
  const tailSentence = tailParts.length > 0 ? tailParts.join(" · ") : null;

  const fullParts = [tasksSentence];
  if (failedCount > 0) fullParts.push(`${failedCount} failed`);
  if (tailSentence) fullParts.push(tailSentence);

  const stages = STAGES.map((one) => {
    const cell = cellOf(primary, one.stage);
    const word = stageWord(one.stage, cell);
    return { stage: one.stage, name: one.name, tone: stageTone(word.tone), text: word.text };
  });

  const workers = tasks.map((task) => workerRow(task, nodeByTask.get(task.id), mapEdges));
  const lanes = (detail?.lanes ?? []).map(laneSummary);

  const failures: string[] = [];
  if (detail) {
    for (const finding of detail.findings) {
      if (finding.blocks && !finding.dismissed && finding.status !== "fixed" && finding.claim) {
        failures.push(finding.claim);
      }
    }
    if (failures.length === 0) {
      for (const gate of detail.gates) {
        if (gate.decision === "fail" && gate.reason) failures.push(gate.reason);
      }
    }
  }

  return {
    kind: "active",
    taskTitle: primary.name || "Untitled task",
    status,
    elapsed,
    sentence: fullParts.join(" · "),
    tasksSentence,
    tailSentence,
    failedSentenceCount: failedCount,
    stages,
    workers,
    lanes,
    failures,
    notVerified,
    primaryTaskId: primary.id,
    hasRunning,
  };
}
