import type { CrewBotRole } from "../../../../generated/CrewBotRole";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { CrewGoalAttempt } from "../../../../generated/CrewGoalAttempt";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import type { SessionWorkspaceLease } from "../../../../generated/SessionWorkspaceLease";
import type { ThreadChannelEvent } from "../../../../generated/ThreadChannelEvent";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import type { BotRole } from "../../bot-faces";
import { classifyParallelState, type GoalRow, type ParallelUnitState } from "../goalRows";

export type BoardStage = "ready" | "working" | "checking" | "needs_you" | "done";

export const BOARD_STAGE_ORDER: readonly BoardStage[] = [
  "ready",
  "working",
  "checking",
  "needs_you",
  "done",
];

export const BOARD_STAGE_LABELS: Readonly<Record<BoardStage, string>> = {
  ready: "Ready",
  working: "Working",
  checking: "Checking",
  needs_you: "Needs you",
  done: "Done",
};

/** Strict 6-state evidence pills shown on Live Crew Board cards and workers. */
export type BoardEvidenceState =
  | "queued"
  | "executing"
  | "waiting"
  | "failed"
  | "verified"
  | "unknown";

export const BOARD_EVIDENCE_LABELS: Readonly<Record<BoardEvidenceState, string>> = {
  queued: "Queued",
  executing: "Executing",
  waiting: "Waiting",
  failed: "Failed",
  verified: "Verified",
  unknown: "Unknown evidence",
};

export interface BoardDeepLink {
  kind: "issue" | "pr" | "check";
  label: string;
  href: string;
}

export interface BoardTaskCard {
  stepId: string;
  title: string;
  kind: string;
  stage: BoardStage;
  evidenceState: BoardEvidenceState;
  evidenceLabel: string;
  elapsedLabel: string;
  workerId: string | null;
  workerName: string;
  workerRole: BotRole;
  dependsOn: readonly string[];
  blockedBy: readonly string[];
  dependencyChip: string | null;
  workspaceLabel: string | null;
  deepLinks: readonly BoardDeepLink[];
  stale: boolean;
  row: GoalRow;
}

export interface BoardColumn {
  stage: BoardStage;
  label: string;
  cards: readonly BoardTaskCard[];
}

export type WorkerSurfaceMode = "code" | "browser" | "guest_desktop";

export interface WorkerStripCard {
  botId: string;
  botName: string;
  role: BotRole;
  roleLabel: string;
  mode: WorkerSurfaceMode;
  workspaceId: string | null;
  generation: number | null;
  checkout: string | null;
  ownedPaths: readonly string[];
  state: BoardEvidenceState;
  evidenceLabel: string;
  paused: boolean;
  stale: boolean;
  diffSummary: string | null;
  terminalSnippet: string | null;
  previewTabId: string | null;
  stepId: string | null;
  overlapWindow: string | null;
}

export interface ProjectBoardOptions {
  nowMs?: number;
  stale?: boolean;
}

const ROLE_TO_BOT_FACE: Readonly<Record<string, BotRole>> = {
  chief: "chief_of_staff",
  chief_of_staff: "chief_of_staff",
  lead: "chief_of_staff",
  builder: "builder",
  build: "builder",
  reviewer: "reviewer",
  review: "reviewer",
  designer: "designer",
  design: "designer",
  tester: "qa",
  qa: "qa",
  researcher: "researcher",
  research: "researcher",
  architect: "researcher",
  custom: "custom",
};

const ROLE_DISPLAY_LABEL: Readonly<Record<BotRole, string>> = {
  chief_of_staff: "Chief of Staff",
  builder: "Builder",
  reviewer: "Reviewer",
  designer: "Designer",
  qa: "Tester",
  researcher: "Researcher",
  custom: "Worker",
};

export function toBoardBotRole(role?: string | null, stepKind?: string): BotRole {
  if (role) {
    const mapped = ROLE_TO_BOT_FACE[role.trim().toLowerCase()];
    if (mapped) return mapped;
  }
  if (stepKind === "review") return "reviewer";
  if (stepKind === "check") return "qa";
  if (stepKind === "delivery") return "chief_of_staff";
  return "builder";
}

function toBoardEvidenceState(parallel: ParallelUnitState): BoardEvidenceState {
  // Never promote an unverified writer "complete" state to "verified".
  if (parallel === "complete") return "waiting";
  return parallel;
}

function classifyStage(
  row: GoalRow,
  evidenceState: BoardEvidenceState,
  parallel: ParallelUnitState,
): BoardStage {
  if (evidenceState === "verified") return "done";
  if (evidenceState === "failed") return "needs_you";
  if (row.state === "needs_person") return "needs_you";
  if (parallel === "complete") return "checking";
  if (evidenceState === "unknown") return "checking";
  if (evidenceState === "executing") {
    return row.step.kind === "check" || row.step.kind === "review" ? "checking" : "working";
  }
  if (evidenceState === "waiting") {
    if (row.step.kind === "check" || row.step.kind === "review") return "checking";
    return "ready";
  }
  return "ready";
}

export function formatElapsedMs(ms: number | null): string {
  if (ms === null || !Number.isFinite(ms) || ms < 0) return "—";
  const totalSeconds = Math.floor(ms / 1000);
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = totalSeconds % 60;
  if (hours > 0) return `${hours}h ${String(minutes).padStart(2, "0")}m`;
  return `${minutes}m ${String(seconds).padStart(2, "0")}s`;
}

function attemptElapsedLabel(
  attempt: CrewGoalAttempt | undefined,
  nowMs: number,
  stale: boolean,
): string {
  if (!attempt?.started_at) return "—";
  const start = Date.parse(attempt.started_at);
  if (!Number.isFinite(start)) return "—";
  if (attempt.ended_at) {
    const end = Date.parse(attempt.ended_at);
    return Number.isFinite(end) && end >= start ? formatElapsedMs(end - start) : "—";
  }
  if (stale || attempt.state !== "running") return "—";
  return nowMs >= start ? formatElapsedMs(nowMs - start) : "—";
}

function formatWorkspaceLease(lease?: SessionWorkspaceLease | null): string | null {
  if (!lease) return null;
  const modeLabel =
    lease.mode === "browser"
      ? "browser"
      : lease.mode === "guest_desktop"
        ? "desktop"
        : "code";
  return `${modeLabel} · gen ${lease.generation}`;
}

function isSafeHttpUrl(raw: string): boolean {
  try {
    const parsed = new URL(raw);
    return parsed.protocol === "https:" || parsed.protocol === "http:";
  } catch {
    return false;
  }
}

const URL_PATTERN = /https?:\/\/[^\s<>)"'`]+/g;

export function extractDeepLinks(_goal: CrewGoal, row: GoalRow): BoardDeepLink[] {
  const seen = new Set<string>();
  const links: BoardDeepLink[] = [];
  const sources = [
    row.step.title,
    row.latest?.evidence ?? "",
    row.latest?.reason ?? "",
    row.latest?.wait_reason ?? "",
    row.step.check?.commands.join(" ") ?? "",
  ];

  const pushLink = (kind: BoardDeepLink["kind"], label: string, href: string) => {
    const clean = href.replace(/[.,;:!?]+$/, "");
    if (!isSafeHttpUrl(clean) || seen.has(clean)) return;
    seen.add(clean);
    links.push({ kind, label, href: clean });
  };

  for (const text of sources) {
    if (!text) continue;
    const matches = text.match(URL_PATTERN) ?? [];
    for (const url of matches) {
      const prMatch = /\/pull\/(\d+)\b/i.exec(url);
      if (prMatch) {
        pushLink("pr", `PR #${prMatch[1]}`, url);
        continue;
      }
      const issueMatch = /\/issues\/(\d+)\b/i.exec(url);
      if (issueMatch) {
        pushLink("issue", `Issue #${issueMatch[1]}`, url);
        continue;
      }
      if (/\/(actions\/runs|checks|job)\//i.test(url)) {
        pushLink("check", row.latest?.state === "failed" ? "Failed check" : "Check run", url);
      }
    }
  }
  return links;
}

function buildDependencyChip(
  row: GoalRow,
  stepTitles: ReadonlyMap<string, string>,
): string | null {
  if (row.waitingFor.length > 0) {
    const names = row.waitingFor.slice(0, 2).map((step) => step.title);
    const suffix = row.waitingFor.length > 2 ? ` +${row.waitingFor.length - 2}` : "";
    return `Blocked by ${names.join(", ")}${suffix}`;
  }
  if (row.step.depends_on.length > 0) {
    const names = row.step.depends_on
      .slice(0, 2)
      .map((id) => stepTitles.get(id) ?? id);
    const suffix = row.step.depends_on.length > 2 ? ` +${row.step.depends_on.length - 2}` : "";
    return `After ${names.join(", ")}${suffix}`;
  }
  if (row.latest?.writer_head) {
    return `rev ${row.latest.writer_head.slice(0, 7)}`;
  }
  if (row.latest?.wait_reason) {
    return row.latest.wait_reason;
  }
  return null;
}

export function projectGoalToBoardColumns(
  goal: CrewGoal,
  rows: readonly GoalRow[],
  bots: readonly DelegatedBotSummary[] = [],
  options: ProjectBoardOptions = {},
): BoardColumn[] {
  const nowMs = options.nowMs ?? Date.now();
  const stale = options.stale ?? false;
  const botById = new Map<string, DelegatedBotSummary>();
  for (const bot of bots) botById.set(bot.bot_id, bot);
  const stepTitles = new Map<string, string>();
  for (const step of goal.plan.steps) stepTitles.set(step.id, step.title);

  const buckets = new Map<BoardStage, BoardTaskCard[]>(
    BOARD_STAGE_ORDER.map((stage) => [stage, []]),
  );

  for (const row of rows) {
    const parallel = classifyParallelState({
      kind: row.step.kind,
      state: row.latest?.state ?? (row.waitingFor.length > 0 ? "waiting" : "queued"),
      waitingOnCount: row.waitingFor.length,
      evidence: row.latest?.evidence,
      superseded: Boolean(row.latest?.superseded_at),
    });
    const evidenceState: BoardEvidenceState =
      stale && parallel === "executing" ? "unknown" : toBoardEvidenceState(parallel);
    const stage = classifyStage(row, evidenceState, parallel);
    const matchedBot = row.latest?.bot_id ? botById.get(row.latest.bot_id) : undefined;
    const workerRole = toBoardBotRole(matchedBot?.role ?? row.step.role, row.step.kind);
    const workerName =
      row.latest?.bot_name ?? matchedBot?.bot_name ?? ROLE_DISPLAY_LABEL[workerRole];

    const card: BoardTaskCard = {
      stepId: row.step.id,
      title: row.step.title,
      kind: row.step.kind,
      stage,
      evidenceState,
      evidenceLabel: BOARD_EVIDENCE_LABELS[evidenceState],
      elapsedLabel: attemptElapsedLabel(row.latest, nowMs, stale),
      workerId: row.latest?.bot_id ?? matchedBot?.bot_id ?? null,
      workerName,
      workerRole,
      dependsOn: row.step.depends_on.map((id) => stepTitles.get(id) ?? id),
      blockedBy: row.waitingFor.map((step) => step.title),
      dependencyChip: buildDependencyChip(row, stepTitles),
      workspaceLabel: formatWorkspaceLease(matchedBot?.workspace),
      deepLinks: extractDeepLinks(goal, row),
      stale,
      row,
    };
    buckets.get(stage)!.push(card);
  }

  return BOARD_STAGE_ORDER.map((stage) => ({
    stage,
    label: BOARD_STAGE_LABELS[stage],
    cards: buckets.get(stage) ?? [],
  }));
}

function toWorkerMode(lease?: SessionWorkspaceLease | null): WorkerSurfaceMode {
  if (lease?.mode === "browser") return "browser";
  if (lease?.mode === "guest_desktop") return "guest_desktop";
  return "code";
}

function classifyBotSessionState(
  bot: DelegatedBotSummary,
  matchedRow: GoalRow | undefined,
  stale: boolean,
): BoardEvidenceState {
  if (stale && (bot.state === "executing" || bot.state === "acquiring" || bot.state === "compacting")) {
    return "unknown";
  }
  if (bot.state === "executing" || bot.state === "acquiring" || bot.state === "compacting") {
    return "executing";
  }
  if (bot.state === "queued") return "queued";
  if (bot.state === "paused") return "waiting";
  if (bot.last_error) return "failed";
  if (matchedRow) {
    const parallel = classifyParallelState({
      kind: matchedRow.step.kind,
      state: matchedRow.latest?.state ?? "queued",
      waitingOnCount: matchedRow.waitingFor.length,
      evidence: matchedRow.latest?.evidence,
      superseded: Boolean(matchedRow.latest?.superseded_at),
    });
    return stale && parallel === "executing" ? "unknown" : toBoardEvidenceState(parallel);
  }
  return "unknown";
}

function buildDiffSummary(
  bot: DelegatedBotSummary | undefined,
  attempt: CrewGoalAttempt | undefined,
): string | null {
  const parts: string[] = [];
  if (bot?.owned_paths && bot.owned_paths.length > 0) {
    const preview = bot.owned_paths.slice(0, 2).join(", ");
    const extra = bot.owned_paths.length > 2 ? ` (+${bot.owned_paths.length - 2})` : "";
    parts.push(`Scope: ${preview}${extra}`);
  }
  if (attempt?.writer_head) {
    parts.push(`rev ${attempt.writer_head.slice(0, 7)}`);
  }
  if (bot?.last_summary?.trim()) {
    parts.push(bot.last_summary.trim());
  }
  return parts.length > 0 ? parts.join(" · ") : null;
}

function buildTerminalSnippet(
  bot: DelegatedBotSummary | undefined,
  attempt: CrewGoalAttempt | undefined,
): string | null {
  if (bot?.last_error?.trim()) return bot.last_error.trim();
  const activeCall = bot?.active_tool_calls?.[0];
  if (activeCall?.label.trim()) {
    return `${activeCall.kind}: ${activeCall.label.trim()}`;
  }
  if (attempt?.evidence?.trim()) {
    const firstLine = attempt.evidence.trim().split(/\r?\n/)[0] ?? "";
    return firstLine.slice(0, 140) || null;
  }
  if (attempt?.reason?.trim()) {
    return attempt.reason.trim().slice(0, 140);
  }
  return null;
}

function formatOverlapWindow(startedAt?: string | null, endedAt?: string | null): string | null {
  if (!startedAt) return null;
  const start = new Date(startedAt);
  if (!Number.isFinite(start.getTime())) return null;
  const fmt = (d: Date) =>
    d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false });
  if (endedAt) {
    const end = new Date(endedAt);
    if (!Number.isFinite(end.getTime()) || end.getTime() < start.getTime()) return null;
    return `${fmt(start)}–${fmt(end)}`;
  }
  return `Since ${fmt(start)}`;
}

function matchRowForBot(bot: DelegatedBotSummary, rows: readonly GoalRow[]): GoalRow | undefined {
  const targetTaskIds = new Set(
    [bot.active_task_id, bot.attempt_id].filter((id): id is string => Boolean(id)),
  );
  if (targetTaskIds.size > 0) {
    const byTask = rows.find(
      (row) =>
        (row.latest && targetTaskIds.has(row.latest.task_id)) ||
        row.attempts.some((attempt) => targetTaskIds.has(attempt.task_id)),
    );
    if (byTask) return byTask;
  }
  const botRows = rows.filter((row) => row.latest?.bot_id === bot.bot_id);
  const runningRow = botRows.find(
    (row) => row.latest?.state === "running" && !row.latest.superseded_at && !row.latest.ended_at,
  );
  return runningRow ?? botRows.at(-1);
}

export function projectWorkerStrip(
  _goal: CrewGoal,
  rows: readonly GoalRow[],
  bots: readonly DelegatedBotSummary[] = [],
  options: { stale?: boolean } = {},
): WorkerStripCard[] {
  const stale = options.stale ?? false;
  const cards: WorkerStripCard[] = [];
  const seen = new Set<string>();

  for (const bot of bots) {
    if (seen.has(bot.bot_id)) continue;
    seen.add(bot.bot_id);
    const matchedRow = matchRowForBot(bot, rows);
    const attempt = matchedRow?.latest;
    const state = classifyBotSessionState(bot, matchedRow, stale);
    const role = toBoardBotRole(bot.role as CrewBotRole, matchedRow?.step.kind);
    const mode = toWorkerMode(bot.workspace);
    const overlapWindow = bot.started_at
      ? formatOverlapWindow(bot.started_at, bot.ended_at ?? null)
      : formatOverlapWindow(attempt?.started_at, attempt?.ended_at ?? null);

    cards.push({
      botId: bot.bot_id,
      botName: bot.bot_name,
      role,
      roleLabel: ROLE_DISPLAY_LABEL[role],
      mode,
      workspaceId: bot.workspace?.workspace_id ?? null,
      generation: bot.workspace?.generation ?? null,
      checkout: bot.workspace?.checkout ?? bot.worktree ?? null,
      ownedPaths: bot.owned_paths ?? [],
      state,
      evidenceLabel: BOARD_EVIDENCE_LABELS[state],
      paused: bot.state === "paused",
      stale,
      diffSummary: mode === "code" ? buildDiffSummary(bot, attempt) : null,
      terminalSnippet: mode === "code" ? buildTerminalSnippet(bot, attempt) : null,
      previewTabId: bot.workspace?.preview_tab_id ?? null,
      stepId: matchedRow?.step.id ?? null,
      overlapWindow,
    });
  }

  for (const row of rows) {
    const attempt = row.latest;
    if (!attempt?.bot_id || seen.has(attempt.bot_id)) continue;
    seen.add(attempt.bot_id);
    const parallel = classifyParallelState({
      kind: row.step.kind,
      state: attempt.state,
      waitingOnCount: row.waitingFor.length,
      evidence: attempt.evidence,
      superseded: Boolean(attempt.superseded_at),
    });
    const state: BoardEvidenceState =
      stale && parallel === "executing" ? "unknown" : toBoardEvidenceState(parallel);
    const role = toBoardBotRole(row.step.role, row.step.kind);

    cards.push({
      botId: attempt.bot_id,
      botName: attempt.bot_name,
      role,
      roleLabel: ROLE_DISPLAY_LABEL[role],
      mode: "code",
      workspaceId: null,
      generation: null,
      checkout: null,
      ownedPaths: [],
      state,
      evidenceLabel: BOARD_EVIDENCE_LABELS[state],
      paused: false,
      stale,
      diffSummary: buildDiffSummary(undefined, attempt),
      terminalSnippet: buildTerminalSnippet(undefined, attempt),
      previewTabId: null,
      stepId: row.step.id,
      overlapWindow: formatOverlapWindow(attempt.started_at, attempt.ended_at),
    });
  }

  return cards;
}

export interface ChannelEventGuardResult {
  accepted: boolean;
  nextSeq: number | null;
  event: ThreadChannelEvent | null;
}

/**
 * Monotonic sequence guard for live channel SSE updates.
 * Rejects stale or out-of-order events (`event.seq <= prevSeq`) on reconnect.
 */
export function applyLiveChannelEvent(
  prevSeq: number | null,
  event: ThreadChannelEvent,
): ChannelEventGuardResult {
  if (typeof event.seq === "number" && Number.isFinite(event.seq)) {
    if (prevSeq !== null && event.seq <= prevSeq) {
      return { accepted: false, nextSeq: prevSeq, event: null };
    }
    return { accepted: true, nextSeq: event.seq, event };
  }
  return { accepted: true, nextSeq: prevSeq, event };
}

export interface SessionSnapshotGuardResult<T extends Pick<ThreadSessionView, "revision">> {
  accepted: boolean;
  nextRev: number | null;
  snapshot: T | null;
}

/**
 * Monotonic revision guard for thread session read-model snapshots.
 * Rejects stale snapshots (`snapshot.revision <= prevRev`) on reconnect.
 */
export function applyLiveSessionSnapshot<T extends Pick<ThreadSessionView, "revision">>(
  prevRev: number | null,
  snapshot: T,
): SessionSnapshotGuardResult<T> {
  if (typeof snapshot.revision === "number" && Number.isFinite(snapshot.revision)) {
    if (prevRev !== null && snapshot.revision <= prevRev) {
      return { accepted: false, nextRev: prevRev, snapshot: null };
    }
    return { accepted: true, nextRev: snapshot.revision, snapshot };
  }
  return { accepted: true, nextRev: prevRev, snapshot };
}
