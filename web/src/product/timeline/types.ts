import type { McpAppView } from "./mcpAppBridge";
import type { Approval, AttachmentSource, JsonValue, WireThreadEvent } from "../../api/types";
import type { ChiefCommsDowngradeReason } from "../../generated/ChiefCommsDowngradeReason";
import type { ChiefCommsMode } from "../../generated/ChiefCommsMode";
import type { ChiefMessageKind } from "../../generated/ChiefMessageKind";
import type { ContextHandoffStrategy } from "../../generated/ContextHandoffStrategy";

export interface ItemBase {
  key: string;
  seq: number;
  ts: string;
  runId: string | null;
  /** Inherited parent run id reconstructed from `RUN_STARTED` when `wire.run_id === null` (e.g. `/fork`). */
  implicitRunId?: string;
}

/** A file the message carried, as the server recorded it at send time. */
export interface SentAttachment {
  id: string;
  name: string;
  mime: string;
  size: number;
  /** Where a Snap Shot came from, when the service kept it (docs/snapshots.md). */
  source?: AttachmentSource;
}

/** Service-attested metadata attached to a user-facing Chief message from `crew.chief_message`. */
export interface ChiefMessageMeta {
  kind: ChiefMessageKind;
  headline?: string;
  workerRefs: readonly string[];
  fallbackReason?: string;
  callIndex: number;
}

/** One private Chief scratchpad block from `chief.internal_text` (never stored in `ThreadLog.items`). */
export interface ChiefInternalTextItem {
  key: string;
  seq: number;
  ts: string;
  runId: string | null;
  internalMessageId: string;
  text: string;
  done: boolean;
  truncated?: boolean;
}

export interface MessageItem extends ItemBase {
  kind: "message";
  role: string;
  text: string;
  done: boolean;
  /** Attachments this user message carried; absent when it had none. */
  attachments?: readonly SentAttachment[];
  /** Where this mid-turn message went, when it was sent into a running turn. */
  steer?: "pending" | "delivered" | "queued" | "failed";
  /** Chief communication metadata when emitted through `crew.chief_message`. */
  chiefMessage?: ChiefMessageMeta;
}
export interface ReasoningItem extends ItemBase {
  kind: "reasoning";
  text: string;
  done: boolean;
}
export interface ToolItem extends ItemBase {
  kind: "tool";
  /** The engine's id for the call, which the server's item record also uses. */
  callId: string;
  name: string;
  args: string;
  /** Output streamed while the tool runs, until its final result arrives. */
  output: string;
  result: string | null;
  done: boolean;
  /** When the call's end or result arrived; the row's duration runs from `ts` to here. */
  endedAt?: string;
  /** What a command exited with, when the engine reports it. */
  exitCode: number | null;
  /** The driver's reported protocol outcome; absent in older logs. */
  outcome?: "success" | "failure";
  /** The engine workflow this call launched, while the engine reports one. */
  workflow?: ToolWorkflow;
  /** The MCP App page the service stored for this call. */
  app?: McpAppView;
}
export type WorkflowState = "running" | "completed" | "failed" | "stopped";
export interface ToolWorkflow {
  state: WorkflowState;
  name: string | null;
  /** The engine refused the last stop. */
  stopError?: string;
}
export interface ApprovalItem extends ItemBase {
  kind: "approval";
  approval: Approval;
}
export interface PlanStep {
  text: string;
  status: string | null;
}
export interface PlanItem extends ItemBase {
  kind: "plan";
  steps: PlanStep[];
}
export interface DiffSummaryItem extends ItemBase {
  kind: "diff";
  files: { path: string; additions: number | null; deletions: number | null }[];
}
export interface ActivityItem extends ItemBase {
  kind: "activity";
  activityType: string;
  content: JsonValue;
}
/** Sign-in recovery metadata captured from `engine.sign_in_required` on a failed run. */
export interface SignInRequirement {
  command: string | null;
  engine: string | null;
  bundled: boolean;
}

export interface NoticeItem extends ItemBase {
  kind: "notice";
  tone: "error" | "warn" | "neutral";
  text: string;
  code: string | null;
  /** Sign-in metadata for auth failures, recorded from the failed run's `engine.sign_in_required` event. */
  signIn?: SignInRequirement;
  /** Engine id that ran the failed attempt, when reported by `RUN_STARTED`, `engine.sign_in_required`, or `RUN_ERROR`. */
  runEngine?: string;
}
/** One task the engine stopped when its run ended, from a background.stopped event. */
export interface StoppedTask {
  taskId: string;
  taskType: string;
  /** The engine's own words for the task; null when it said nothing. */
  description: string | null;
}
export interface StoppedItem extends ItemBase {
  kind: "stopped";
  /** One row per task, in the order the engine reported them. */
  tasks: StoppedTask[];
}

export type BotResultStatus = "Done" | "Failed" | "Stopped";

/** Structured terminal outcome for one delegated Project Crew bot, from `crew.bot_result`. */
export interface BotResultItem extends ItemBase {
  kind: "bot_result";
  botId: string;
  botName: string;
  role: string;
  taskId: string;
  workerThreadId: string | null;
  worktree: string | null;
  status: BotResultStatus;
  summary: string | null;
  error: string | null;
  fallbackMessageId: string | null;
  /** Safe, read-only failure copy, classified once when folding the event. */
  failure?: { cause: string; detail?: string };
  /** Core-owned review state is separate from completion of the bot turn and its raw summary. */
  reviewRequired?: boolean;
  reviewerBotId?: string | null;
  reviewWarning?: string | null;
  reviewDecision?: string | null;
  /** Chief parent run that delegated this bot task, when reported on `crew.bot_result`. */
  callerRunId?: string | null;
  /** True when the worker outcome explicitly requires person attention (`needs_person`). */
  needsPerson?: boolean;
}

export type CounterexampleConfidence = "repeatable" | "unstable" | "inconclusive";

/** One Counterexample finding reported inline in the Chief thread, from `crew.counterexample_finding`. */
export interface CounterexampleFindingItem extends ItemBase {
  kind: "counterexample_finding";
  findingId: string;
  digest: string;
  projectId: string;
  scenarioId: string | null;
  scenarioVersion: number | null;
  /** The Counterexamples run behind the finding; ItemBase.runId stays the thread run. */
  counterexampleRunId: string;
  title: string;
  summary: string;
  violation: string | null;
  confidence: CounterexampleConfidence | null;
  reducedSteps: number | null;
  ownerBotId: string | null;
  verifierBotId: string | null;
  fallbackMessageId: string | null;
}

/** One Counterexamples paired comparison, from `crew.counterexample_comparison`. */
export interface CounterexampleComparisonItem extends ItemBase {
  kind: "counterexample_comparison";
  comparisonId: string;
  digest: string;
  projectId: string;
  scenarioId: string | null;
  scenarioVersion: number | null;
  findingId: string | null;
  state: string | null;
  title: string | null;
  question: string | null;
  fallbackMessageId: string | null;
}

/** One normalized historical item carried inside a `context.handoff` custom event. */
export interface ContextHandoffIncludedItem {
  id: string;
  kind: string;
  role: string | null;
  seq: number | null;
  ts: string | null;
  text: string;
  status: string | null;
  truncated: boolean;
}

/** Structured context handoff boundary projected from `CUSTOM "context.handoff"`. */
export interface ContextHandoffTimelineItem extends ItemBase {
  kind: "context_handoff";
  handoffId: string;
  strategy: ContextHandoffStrategy | (string & {});
  sourceEngine: string | null;
  targetEngine: string | null;
  includedCount: number;
  omittedCount: number;
  estimatedTokens: number;
  tokenBudget: number;
  includedItems: readonly ContextHandoffIncludedItem[];
  omittedItemIds: readonly string[];
  summaryText?: string | null;
}

export type ThreadItem =
  | MessageItem
  | ReasoningItem
  | ToolItem
  | ApprovalItem
  | PlanItem
  | DiffSummaryItem
  | ActivityItem
  | NoticeItem
  | StoppedItem
  | BotResultItem
  | CounterexampleFindingItem
  | CounterexampleComparisonItem
  | ContextHandoffTimelineItem;

export interface TimelineEntry {
  seq: number;
  ts: string;
  label: string;
  detail: string | null;
  tone: "neutral" | "error" | "attention";
  /** The key of the thread item this entry reports, for a tool call. */
  call?: string;
}

export interface RoutingChoice {
  model?: string;
  effort?: string;
}

export interface TurnRoute {
  attempt: 1 | 2;
  requested: RoutingChoice;
  driver: RoutingChoice;
  fallback?: "model_unavailable";
  responsesSettings?: true;
  sent?: RoutingChoice;
  reported?: RoutingChoice;
}

/** One turn's span and how it ended, read from its own events. */
export interface RunSpan {
  routing?: readonly TurnRoute[];
  startedAt: string;
  endedAt: string | null;
  outcome: "success" | "cancelled" | "failed" | null;
  chiefCommsMode?: ChiefCommsMode;
  chiefCommsRequested?: ChiefCommsMode;
  chiefCommsDowngradeReason?: ChiefCommsDowngradeReason;
  chiefSilentHandoff?: boolean;
}

/** A delegated agent the engine reported on this thread's stream. */
export interface SubagentActivity {
  id: string;
  /** Parent tool call id linking this activity to a tool row, when reported. */
  parentToolCallId?: string | null;
  /** Child agent thread id when the engine reports one. */
  agentThreadId?: string | null;
  tool: string | null;
  status: string | null;
  agentPath: string | null;
  model?: string | null;
  effort?: string | null;
  toolCount?: number;
  /** Most recent nested tool names reported by the subagent (bounded). */
  recentTools?: readonly string[];
  transcriptPath?: string | null;
  recentText?: string | null;
}

/** One background task tracked from `background.task.{started,progress,ended}` events. */
export type BackgroundTaskKind = "shell" | "agent" | "workflow";
export type BackgroundTaskStatus = "running" | "finished" | "failed" | "stopped";

export interface BackgroundTaskState {
  taskId: string;
  toolCallId?: string | null;
  kind: BackgroundTaskKind;
  command?: string | null;
  tool?: string | null;
  cwd?: string | null;
  startedAt: string;
  endedAt?: string;
  state: BackgroundTaskStatus;
  exitCode?: number | null;
  reason?: string | null;
  outputTail?: string | null;
  logPath?: string | null;
  stoppable: boolean;
  elapsedSecs?: number;
}

/** Latest in-flight tool heartbeat from `tool.heartbeat`. */
export interface ToolHeartbeat {
  inFlight: number;
  elapsedSecs: number;
  tools: readonly string[];
  at: string;
}

export interface ThreadLog {
  /** Run boundaries and skill receipts. Stable across unrelated streaming deltas. */
  skillEvents?: readonly WireThreadEvent[];
  /** Every accepted event, ascending by seq. */
  events: readonly WireThreadEvent[];
  seen: ReadonlySet<number>;
  lastSeq: number;
  items: readonly ThreadItem[];
  timeline: readonly TimelineEntry[];
  runs: Readonly<Record<string, RunSpan>>;
  subagents: readonly SubagentActivity[];
  /** Background tasks started/updated/ended on this thread, keyed by `taskId`. */
  backgroundTasks: Readonly<Record<string, BackgroundTaskState>>;
  /** Latest active tool heartbeat, or null when no tools are in flight. */
  toolHeartbeat: ToolHeartbeat | null;
  /** The latest usage report, as the engine sent it. */
  usage: JsonValue | null;
  /** What each run's message carried, kept until that run's message starts. */
  sent: Readonly<Record<string, readonly SentAttachment[]>>;
  /** Private Chief scratchpad entries grouped by run id (`""` when unattributed); never in `items`. */
  internalWork?: Readonly<Record<string, readonly ChiefInternalTextItem[]>>;
}
