import type { WireThreadEvent } from "../../../../api/types";
import type { SessionQuestion } from "../../../../generated/SessionQuestion";
import type {
  ApprovalItem,
  DiffSummaryItem,
  NoticeItem,
  PlanItem,
  ThreadItem,
  ToolItem,
} from "../../../../product/timeline/types";
import { callOutcome, parsed, paths, toolFailed } from "../../../../product/timeline/toolTrace";
import { callKind, callState, type CallKind } from "../../tools/toolCalls";
import { formatElapsedMs, shortClock } from "../session/sessionFormat";
import { todoStateOf, todoSummary } from "../todos/ToDoDock";
import { asRecord, safeRelativePath, safeText } from "./evidenceFormat";

// ---------------------------------------------------------------- progress report (since previous checkpoint)

export type ProgressCheckStatus = "passed" | "failed" | "unknown";

export interface ProgressToolGroup {
  kind: CallKind;
  label: string;
  count: number;
}

export interface ProgressFileRow {
  path: string;
  detail: string | null;
}

export interface ProgressCheckRow {
  key: string;
  label: string;
  status: ProgressCheckStatus;
  statusLabel: string;
  clock: string | null;
  note: string | null;
}

export interface ProgressBlockerRow {
  key: string;
  kind: "approval" | "question" | "failure" | "context";
  kindLabel: string;
  label: string;
  clock: string | null;
}

export interface ProgressPlanRow {
  key: string;
  kind: "added" | "changed" | "removed" | "reordered";
  kindLabel: string;
  text: string;
  detail: string | null;
}

export interface ProgressPlan {
  state: "changes" | "recorded" | "unchanged" | "unknown";
  summary: string;
  /** The latest worker plan's own summary (bot-local to-dos; never the Chief's plan or the shared board). */
  currentSummary: string | null;
  rows: ProgressPlanRow[];
  truncated: number;
}

export interface ProgressReport {
  hasCheckpoint: boolean;
  checkpoint: { clock: string | null; tokens: string | null } | null;
  /** True when a committed checkpoint exists but no loaded record follows it. */
  emptySince: boolean;
  timeSpan: string | null;
  tools: { total: number; groups: ProgressToolGroup[] };
  files: { rows: ProgressFileRow[]; unknown: boolean; note: string | null };
  checks: {
    rows: ProgressCheckRow[];
    passed: number;
    failed: number;
    unknown: number;
    /** Non-check tool calls that failed in the window; evidence arrived, not counted as checks. */
    failedCalls: { key: string; label: string; clock: string | null }[];
  };
  blockers: { rows: ProgressBlockerRow[]; unknowns: string[]; truncated: number };
  plan: ProgressPlan;
}

const TOOL_ORDER: readonly CallKind[] = [
  "command", "read", "edit", "create", "search", "list", "fetch", "web", "browser", "mcp", "subagent", "image", "other",
];

const TOOL_LABEL: Record<CallKind, string> = {
  command: "Commands",
  read: "Reads",
  edit: "Edits",
  create: "Creates",
  search: "Searches",
  list: "Listings",
  fetch: "Fetches",
  web: "Web searches",
  browser: "Browser actions",
  mcp: "MCP calls",
  subagent: "Subagent calls",
  image: "Image views",
  other: "Other calls",
};

const CHECK_STATUS_LABEL: Record<ProgressCheckStatus, string> = { passed: "Passed", failed: "Failed", unknown: "Unknown" };

const PLAN_STATE_LABEL: Record<string, string> = {
  completed: "complete",
  in_progress: "in progress",
  failed: "failed",
  stopped: "stopped",
  pending: "pending",
};

const MAX_FILE_ROWS = 12;
const MAX_CHECK_ROWS = 10;
const MAX_BLOCKER_ROWS = 10;
const MAX_PLAN_ROWS = 6;
const MAX_LABEL = 110;

/** A bounded, control-free single-line label; never a path or body reconstruction. */
function clip(value: string, max = MAX_LABEL): string {
  return value
    // eslint-disable-next-line no-control-regex
    .replace(/[\u0000-\u001f\u007f]+/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, max)
    .trim();
}

function tokenCount(body: Record<string, unknown>, keys: readonly string[]): number | null {
  for (const key of keys) {
    const value = body[key];
    if (value === undefined) continue;
    if (typeof value === "number" && Number.isFinite(value)) return value;
  }
  return null;
}

interface CommittedCheckpoint {
  seq: number;
  at: string;
  clock: string | null;
  tokens: string | null;
}

/** The most recent committed compaction checkpoint in the loaded events; a failed or cancelled one never counts. */
function latestCommittedCheckpoint(events: readonly WireThreadEvent[]): CommittedCheckpoint | null {
  let found: CommittedCheckpoint | null = null;
  for (const wire of events) {
    if (wire.event.type !== "CUSTOM" || wire.event.name !== "context.compacted") continue;
    const body = asRecord(wire.event.value) ?? {};
    const before = tokenCount(body, ["beforeTokens", "before_tokens", "beforeTokenCount"]);
    const after = tokenCount(body, ["afterTokens", "after_tokens", "afterTokenCount"]);
    found = {
      seq: wire.seq,
      at: wire.ts,
      clock: shortClock(wire.ts),
      tokens: before !== null && after !== null
        ? before.toLocaleString("en-US") + " → " + after.toLocaleString("en-US") + " tokens"
        : null,
    };
  }
  return found;
}

function isToolItem(item: ThreadItem): item is ToolItem {
  return item.kind === "tool";
}

function isPlanItem(item: ThreadItem): item is PlanItem {
  return item.kind === "plan";
}

function isDiffItem(item: ThreadItem): item is DiffSummaryItem {
  return item.kind === "diff";
}

function isNoticeItem(item: ThreadItem): item is NoticeItem {
  return item.kind === "notice";
}

function isApprovalItem(item: ThreadItem): item is ApprovalItem {
  return item.kind === "approval";
}

const CHECK_NAME = /(?:^|[_.:-])(?:tests?|checks?|verify|verification|typecheck|lint)(?:$|[_.:-])/i;
const CHECK_COMMAND = /(?:\b(?:npm|pnpm|yarn|bun)\s+(?:run\s+)?(?:test|t|check|lint|typecheck|build|verify)\b)|(?:\b(?:vitest|jest|pytest|mocha|rspec|phpunit|nextest)\b)|(?:\bcargo\s+(?:test|nextest|check|clippy|build)\b)|(?:\bgo\s+(?:test|vet|build)\b)|(?:\b(?:tsc|eslint|mypy|ruff|flake8)\b)|(?:\bplaywright\s+test\b)|(?:\b(?:dotnet\s+test|mvn\s+test|gradle\s+test)\b)|(?:\.(?:test|spec)\.[cm]?[jt]sx?\b)/i;

/** A check-like tool call's label (test/lint/typecheck/build command or a check/verify tool); null for ordinary calls. */
function checkLabelOf(item: ToolItem): string | null {
  const kind = callKind(item);
  if (kind === "command") {
    const body = parsed(item.args);
    const command = typeof body.command === "string" ? body.command : typeof body.cmd === "string" ? body.cmd : null;
    const trimmed = command ? clip(command) : "";
    if (trimmed && CHECK_COMMAND.test(command ?? "")) return trimmed;
  }
  if (CHECK_NAME.test(item.name.trim())) return clip(item.name, 60);
  return null;
}

function checkRowOf(item: ToolItem, live: boolean, cancelled: boolean): ProgressCheckRow {
  const state = callState(item, live, cancelled);
  let status: ProgressCheckStatus;
  let note: string | null;
  if (state === "running") {
    status = "unknown";
    note = "Still running; no result yet.";
  } else {
    const outcome = callOutcome(item, cancelled);
    status = outcome === "success" ? "passed" : outcome === "failed" ? "failed" : "unknown";
    note = outcome === "no-result" ? "No result reported." : outcome === "unknown" ? "Outcome unknown." : null;
  }
  return {
    key: "check:" + item.key,
    label: checkLabelOf(item) ?? clip(item.name, 60),
    status,
    statusLabel: CHECK_STATUS_LABEL[status],
    clock: shortClock(item.ts),
    note,
  };
}

interface PlanStepRow {
  text: string;
  state: string;
}

function planRowsOf(plan: PlanItem): PlanStepRow[] {
  return plan.steps
    .map((step) => ({ text: clip(step.text, 160), state: todoStateOf(step) }))
    .filter((step) => step.text.length > 0);
}

function planStateLabel(state: string): string {
  return PLAN_STATE_LABEL[state] ?? state;
}

function planOf(before: PlanItem | null, after: PlanItem | null, current: PlanItem | null): ProgressPlan {
  if (!current) {
    return {
      state: "unknown",
      summary: "Unknown · no worker plan snapshot in the loaded events.",
      currentSummary: null,
      rows: [],
      truncated: 0,
    };
  }
  const currentSummary = current.steps.length > 0 ? todoSummary(current.steps) : null;
  if (!before && after) {
    return {
      state: "recorded",
      summary: "Worker plan recorded after the checkpoint; no earlier snapshot to compare.",
      currentSummary,
      rows: [],
      truncated: 0,
    };
  }
  if (!after) {
    return {
      state: "unchanged",
      summary: "No worker plan update since the previous checkpoint.",
      currentSummary,
      rows: [],
      truncated: 0,
    };
  }
  const beforeRows = planRowsOf(before!);
  const afterRows = planRowsOf(after);
  const beforeByText = new Map(beforeRows.map((step) => [step.text, step]));
  const afterByText = new Map(afterRows.map((step) => [step.text, step]));
  const rows: ProgressPlanRow[] = [];
  for (const step of afterRows) {
    const old = beforeByText.get(step.text);
    if (!old) {
      rows.push({ key: "plan:add:" + step.text, kind: "added", kindLabel: "Added", text: step.text, detail: "New worker to-do" });
    } else if (old.state !== step.state) {
      rows.push({ key: "plan:chg:" + step.text, kind: "changed", kindLabel: "Changed", text: step.text, detail: planStateLabel(old.state) + " → " + planStateLabel(step.state) });
    }
  }
  for (const step of beforeRows) {
    if (!afterByText.has(step.text)) {
      rows.push({ key: "plan:del:" + step.text, kind: "removed", kindLabel: "Removed", text: step.text, detail: "Removed from the worker plan" });
    }
  }
  let added = 0;
  let changed = 0;
  let removed = 0;
  for (const row of rows) {
    if (row.kind === "added") added += 1;
    else if (row.kind === "changed") changed += 1;
    else if (row.kind === "removed") removed += 1;
  }
  const reordered = added === 0 && changed === 0 && removed === 0
    && afterRows.some((step, index) => beforeRows[index]?.text !== step.text);
  const parts: string[] = [];
  if (added > 0) parts.push("Added " + added);
  if (changed > 0) parts.push("Changed " + changed);
  if (removed > 0) parts.push("Removed " + removed);
  if (reordered) parts.push("Reordered");
  if (parts.length === 0) {
    return {
      state: "unchanged",
      summary: "No worker plan change since the previous checkpoint.",
      currentSummary,
      rows: [],
      truncated: 0,
    };
  }
  if (reordered) rows.push({ key: "plan:order", kind: "reordered", kindLabel: "Reordered", text: "Worker to-do order changed", detail: "Same items, different order" });
  return {
    state: "changes",
    summary: parts.join(" · "),
    currentSummary,
    rows: rows.slice(0, MAX_PLAN_ROWS),
    truncated: Math.max(0, rows.length - MAX_PLAN_ROWS),
  };
}

/**
 * A compact "since previous checkpoint" report derived ONLY from the loaded worker transcript,
 * evidence events, checkpoints and question rows. It never waits on a backend, never interrupts
 * the run, never creates a second board and never fabricates counts: work not in the loaded
 * records stays Unknown. The previous checkpoint is the latest committed compaction checkpoint.
 */
export function progressReportOf(input: {
  items: readonly ThreadItem[];
  evidenceEvents: readonly WireThreadEvent[];
  questions?: readonly SessionQuestion[] | null;
  live?: boolean;
  cancelled?: boolean;
}): ProgressReport {
  const { items, evidenceEvents, questions = null, live = false, cancelled = false } = input;
  const checkpoint = latestCommittedCheckpoint(evidenceEvents);
  if (!checkpoint) {
    return {
      hasCheckpoint: false,
      checkpoint: null,
      emptySince: false,
      timeSpan: null,
      tools: { total: 0, groups: [] },
      files: { rows: [], unknown: false, note: null },
      checks: { rows: [], passed: 0, failed: 0, unknown: 0, failedCalls: [] },
      blockers: { rows: [], unknowns: [], truncated: 0 },
      plan: planOf(null, null, null),
    };
  }
  const windowItems = items.filter((item) => item.seq > checkpoint.seq).sort((left, right) => left.seq - right.seq);
  const windowEvents = evidenceEvents.filter((wire) => wire.seq > checkpoint.seq).sort((left, right) => left.seq - right.seq);
  const emptySince = windowItems.length === 0 && windowEvents.length === 0;

  // Time span: from the checkpoint to the latest loaded record after it (never "now").
  let latestAt: string | null = null;
  let latestMs = Number.NEGATIVE_INFINITY;
  for (const ts of [...windowItems.map((item) => item.ts), ...windowEvents.map((wire) => wire.ts)]) {
    const ms = Date.parse(ts);
    if (Number.isFinite(ms) && ms > latestMs) {
      latestMs = ms;
      latestAt = ts;
    }
  }
  const startMs = Date.parse(checkpoint.at);
  let timeSpan: string | null = null;
  if (latestAt !== null && Number.isFinite(startMs) && Number.isFinite(latestMs)) {
    const startClock = shortClock(checkpoint.at) ?? "Unknown";
    const endClock = shortClock(latestAt) ?? "Unknown";
    const duration = formatElapsedMs(Math.max(0, latestMs - startMs));
    timeSpan = startClock + " → " + endClock + (duration ? " · " + duration : "");
  }

  // Tools run: grouped counts by call kind.
  const windowTools = windowItems.filter(isToolItem);
  const toolCounts = new Map<CallKind, number>();
  for (const tool of windowTools) {
    const kind = callKind(tool);
    toolCounts.set(kind, (toolCounts.get(kind) ?? 0) + 1);
  }
  const groups = TOOL_ORDER
    .filter((kind) => (toolCounts.get(kind) ?? 0) > 0)
    .map((kind) => ({ kind, label: TOOL_LABEL[kind], count: toolCounts.get(kind) ?? 0 }));

  // Files changed/observed: diff summaries plus structured paths on edit/create tool calls only.
  const fileByPath = new Map<string, ProgressFileRow>();
  let unparsedEdits = 0;
  let sawFileEvidence = false;
  for (const item of windowItems) {
    if (isDiffItem(item)) {
      sawFileEvidence = true;
      for (const file of item.files) {
        const path = safeText(file.path ?? null, 240);
        if (!path || /[\r\n]|\[redacted\]|\[masked\]/i.test(path)) continue;
        const stats: string[] = [];
        if (typeof file.additions === "number") stats.push("+" + file.additions);
        if (typeof file.deletions === "number") stats.push("−" + file.deletions);
        const detail = stats.join(" ") || null;
        const existing = fileByPath.get(path);
        if (existing) existing.detail = detail ?? existing.detail;
        else fileByPath.set(path, { path, detail });
      }
      continue;
    }
    if (!isToolItem(item)) continue;
    const kind = callKind(item);
    if (kind !== "edit" && kind !== "create") continue;
    sawFileEvidence = true;
    const body = parsed(item.args);
    const recorded = paths(body)
      .map((entry) => safeText(entry ?? null, 240))
      .filter((entry): entry is string => entry !== null && !/[\r\n]|\[redacted\]|\[masked\]/i.test(entry));
    if (recorded.length === 0) {
      unparsedEdits += 1;
      continue;
    }
    for (const path of recorded) {
      if (fileByPath.has(path)) continue;
      fileByPath.set(path, { path, detail: kind === "create" ? "Created by tool call" : "Edited by tool call" });
    }
  }
  const fileRows = [...fileByPath.values()];
  const filesUnknown = fileRows.length === 0;
  let filesNote: string | null = null;
  if (filesUnknown && unparsedEdits > 0) {
    filesNote = unparsedEdits + " edit call" + (unparsedEdits === 1 ? "" : "s") + " carried no structured file path; those files stay Unknown.";
  } else if (filesUnknown) {
    filesNote = sawFileEvidence
      ? "No structured file path was recorded in the loaded file-change events; those files stay Unknown."
      : "No file-change tool or diff event is recorded in the loaded records since the checkpoint; changed files stay Unknown.";
  } else if (unparsedEdits > 0) {
    filesNote = unparsedEdits + " edit call" + (unparsedEdits === 1 ? "" : "s") + " carried no structured file path; those files stay Unknown.";
  }

  // Checks and evidence: check-like tool calls (passed/failed/unknown) plus other failed calls.
  const checkRows: ProgressCheckRow[] = [];
  const failedCalls: { key: string; label: string; clock: string | null }[] = [];
  for (const tool of windowTools) {
    if (checkLabelOf(tool) !== null) {
      checkRows.push(checkRowOf(tool, live, cancelled));
      continue;
    }
    if (toolFailed(tool)) {
      failedCalls.push({ key: "fail:" + tool.key, label: clip(tool.name || "tool call", 60), clock: shortClock(tool.ts) });
    }
  }
  const passed = checkRows.filter((row) => row.status === "passed").length;
  const failed = checkRows.filter((row) => row.status === "failed").length;
  const unknown = checkRows.filter((row) => row.status === "unknown").length;

  // Blockers and waits: pending approvals/questions now, error notices in the window, context omissions.
  const blockerRows: ProgressBlockerRow[] = [];
  const unknowns: string[] = [];
  const latestApprovals = new Map<string, ApprovalItem>();
  for (const item of [...items].sort((left, right) => left.seq - right.seq)) {
    if (!isApprovalItem(item)) continue;
    latestApprovals.set(item.approval.id, item);
  }
  for (const item of latestApprovals.values()) {
    if (item.approval.state !== "pending") continue;
    const summary = clip(item.approval.summary?.trim() || item.approval.kind || "request", 100);
    blockerRows.push({
      key: "block:approval:" + item.approval.id,
      kind: "approval",
      kindLabel: "Approval",
      label: "Approval pending · " + summary,
      clock: shortClock(item.approval.created_at ?? item.ts),
    });
  }
  if (Array.isArray(questions)) {
    for (const question of questions) {
      if (question.state !== "pending") continue;
      const first = question.prompts?.[0];
      const header = first ? clip(first.header ?? "", 60) : "";
      const prompt = first ? clip(first.question ?? "", 90) : "";
      const labelText = header && prompt ? header + " — " + prompt : prompt || header || "Question";
      blockerRows.push({
        key: "block:question:" + question.id,
        kind: "question",
        kindLabel: "Question",
        label: "Question pending · " + labelText,
        clock: shortClock(question.asked_at ?? null),
      });
    }
  } else {
    unknowns.push("Pending questions: Unknown · the session view did not report question rows.");
  }
  for (const item of windowItems) {
    if (isNoticeItem(item) && item.tone === "error") {
      blockerRows.push({
        key: "block:notice:" + item.key,
        kind: "failure",
        kindLabel: "Failed run",
        label: "Error · " + clip(item.text || "run error", 100),
        clock: shortClock(item.ts),
      });
    }
  }
  if (cancelled) {
    blockerRows.push({ key: "block:cancelled", kind: "failure", kindLabel: "Run", label: "Run cancelled or interrupted", clock: null });
  }
  for (const wire of windowEvents) {
    if (wire.event.type !== "CUSTOM") continue;
    const body = asRecord(wire.event.value) ?? {};
    if (wire.event.name === "context.injection") {
      const instructions = asRecord(body.instructions);
      if (instructions?.complete === false) {
        blockerRows.push({
          key: "block:ctx:" + wire.seq,
          kind: "context",
          kindLabel: "Context",
          label: "Instruction discovery incomplete",
          clock: shortClock(wire.ts),
        });
      }
      const omitted = instructions ? instructions.omitted : null;
      if (Array.isArray(omitted)) {
        for (const entry of omitted) {
          const path = safeRelativePath(typeof entry === "string" ? entry : null);
          if (!path) continue;
          blockerRows.push({
            key: "block:omitted:" + wire.seq + ":" + path,
            kind: "context",
            kindLabel: "Context",
            label: "Context omitted · " + path,
            clock: shortClock(wire.ts),
          });
        }
      }
    } else if (wire.event.name === "context.compaction_failed" || wire.event.name === "context.compaction_stopped") {
      const cancelledCompaction = wire.event.name === "context.compaction_stopped" || body.cancelled === true;
      blockerRows.push({
        key: "block:compact:" + wire.seq,
        kind: "context",
        kindLabel: "Context",
        label: cancelledCompaction ? "Compaction cancelled; history remains readable" : "Compaction failed; history remains readable",
        clock: shortClock(wire.ts),
      });
    }
  }
  const dedupedBlockers: ProgressBlockerRow[] = [];
  const blockerKeys = new Set<string>();
  for (const row of blockerRows) {
    const key = row.kind + ":" + row.label;
    if (blockerKeys.has(key)) continue;
    blockerKeys.add(key);
    dedupedBlockers.push(row);
  }

  // Plan/to-do changes: the worker's own plan snapshots only (bot-local; not the shared board).
  const planItems = items.filter(isPlanItem).sort((left, right) => left.seq - right.seq);
  const beforePlan = [...planItems].reverse().find((item) => item.seq <= checkpoint.seq) ?? null;
  const afterPlan = [...planItems].reverse().find((item) => item.seq > checkpoint.seq) ?? null;
  const plan = planOf(beforePlan, afterPlan, afterPlan ?? beforePlan ?? null);

  return {
    hasCheckpoint: true,
    checkpoint: { clock: checkpoint.clock, tokens: checkpoint.tokens },
    emptySince,
    timeSpan,
    tools: { total: windowTools.length, groups },
    files: { rows: fileRows.slice(0, MAX_FILE_ROWS), unknown: filesUnknown, note: filesNote },
    checks: {
      rows: checkRows.slice(0, MAX_CHECK_ROWS),
      passed,
      failed,
      unknown,
      failedCalls: failedCalls.slice(0, MAX_CHECK_ROWS),
    },
    blockers: {
      rows: dedupedBlockers.slice(0, MAX_BLOCKER_ROWS),
      unknowns,
      truncated: Math.max(0, dedupedBlockers.length - MAX_BLOCKER_ROWS),
    },
    plan,
  };
}
