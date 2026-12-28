import { formatFailureCopy, isErrorBannerMounted, PreparationRetryButton, ResendButton, subscribeErrorBannerState } from "../banners/ThreadBanners";
import { navigate } from "../../../product/state/route";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { MessageActions } from "../messages/MessageActions";
import type { CrewQuoteAction } from "../crew/direct/quoteContext";
import { isHistoricalRecord } from "../crew/AskChief";
import { failureWantsResend } from "../prompts/runFailures";
import { Brain, Check, ChevronRight, Info, Loader2, Clock, FileDiff as FileDiffIcon, OctagonAlert, Square, Terminal, Users } from "lucide-react";
import { ReturningWorkerCall } from "../background/workerReturn";
import { memo, use, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { clockTime, elapsed, usageLimitCopy } from "../../../lib/format";
import { useNow } from "../../../lib/useNow";
import { EngineGlyph } from "../../../product/ui/badges";
import { Collapsible } from "../../../ui/Collapsible";
import { OpenStatePrefix, useOpenControl, useOpenState } from "../../../ui/openState";
import { useUi } from "../../../product/state/ui";
import { Button, Pill } from "../../../ui/controls";
import { ApprovalCard, useResolvedApproval } from "../prompts/ApprovalCard";
import { SurfacedWorkflows, WorkflowCards } from "../prompts/WorkflowControls";
import { Markdown } from "../../content";
import { PlanCard } from "../plan/PlanCard";
import { proposedPlanIn, textAroundPlan } from "../plan/proposedPlan";
import { SentFiles } from "../messages/SentFiles";
import type { TimelineEntry, TurnFold, WorkGroup, WorkingRow } from "../../../product/timeline/timeline";
import { CompactionDivider, compactionActivityProps } from "../session/CompactionDivider";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { traceTool } from "../../../product/timeline/toolTrace";
import { turnOutcomeText, workSegments } from "../tools/toolCalls";
import { PlanRow } from "../trail/PlanRow";
import { TrailRun, trailKeys } from "../trail/ToolTrail";
import { useThreadOfTimeline, useTimelineRuns } from "./timelineThread";
import { foldTools, groupIds, ShowAllControl, useExpandReveal } from "./foldControls";
import { ContextHandoffPill } from "../handoff/ContextHandoffPill";
import { BotResultRow } from "../crew/BotResultRow";
import { ChiefMessageFooter, ChiefMessageHeader, ChiefWarnNotice } from "../crew/chiefComms/ChiefMessageChrome";
import { renderBotMentions } from "../crew/studio/BotMentionText";
import { ComparisonCard, InlineFindingCard } from "../../crew";
import type { ActivityItem, ApprovalItem, DiffSummaryItem, MessageItem, NoticeItem, ReasoningItem, StoppedItem, StoppedTask, ToolItem } from "../../../product/timeline/types";

const STEER_MARKS = {
  pending: { text: "Sending…", icon: <Loader2 size={13} className="spin" aria-hidden /> },
  delivered: { text: "Delivered", icon: <Check size={13} className="steer-ok" aria-hidden /> },
  queued: { text: "Queued for the next turn", icon: <Clock size={13} aria-hidden /> },
  failed: { text: "Not delivered · moved to the queue", icon: <OctagonAlert size={13} aria-hidden /> },
} as const;

/** Where a mid-turn message went, under its bubble. */
function SteerMark({ state }: { state: NonNullable<MessageItem["steer"]> }) {
  const mark = STEER_MARKS[state];
  return (
    <span className={`steer-mark${state === "failed" ? " failed" : ""}`} role="status" data-state={state}>
      {mark.icon}
      {mark.text}
    </span>
  );
}

function Message({ item, live, quoteToBot }: { item: MessageItem; live: boolean; quoteToBot?: CrewQuoteAction }) {
  if (item.role === "user") {
    return (
      <div className="msg-user" data-minimap={item.key} data-message-key={item.key}>
        <span className="sr-only">You said:</span>
        <p className="msg-bubble">{item.text}</p>
        <SentFiles attachments={item.attachments} text={item.text} />
        {item.steer ? <SteerMark state={item.steer} /> : null}
        <MessageActions text={item.text} runId={item.runId} role="user" at={item.ts}
          done={item.done && (!item.steer || item.steer === "delivered")} />
      </div>
    );
  }
  const plan = item.done ? proposedPlanIn(item.text) : null;
  const chief = item.chiefMessage;
  const className = chief ? `msg-assistant chief-msg chief-msg-${chief.kind}` : "msg-assistant";
  const body = (
    <>
      {chief ? <ChiefMessageHeader meta={chief} /> : null}
      {plan ? (
        <>
          {textAroundPlan(item.text) ? <Markdown text={textAroundPlan(item.text)} renderText={renderBotMentions} streaming={live && !item.done} /> : null}
          <PlanCard text={plan} />
        </>
      ) : (
        <Markdown text={item.text} renderText={renderBotMentions} streaming={live && !item.done} />
      )}
      {chief ? <ChiefMessageFooter meta={chief} runId={item.runId} /> : null}
    </>
  );
  return (
    <div
      className={className}
      data-message-key={item.key}
      data-chief-message-kind={chief?.kind}
    >
      {chief?.kind === "question" ? <div className="chief-question-card">{body}</div> : body}
      {item.done ? (
        <MessageActions text={item.text} runId={item.runId} role="assistant" at={item.ts} done={item.role === "assistant"} quoteToBot={quoteToBot} />
      ) : live ? (
        <div className="msg-streaming" aria-hidden><span className="caret" /></div>
      ) : null}
    </div>
  );
}

export function Reasoning({ item, live }: { item: ReasoningItem; live: boolean }) {
  const streaming = live && !item.done;
  return (
    <Collapsible
      className="trace"
      persistId={`think:${item.key}`}
      summaryClassName="trace-summary"
      summary={
        <>
          <Brain size={14} aria-hidden />
          <span className="trace-label">
            {streaming ? "Thinking" : "Thought"}
          </span>
          <ChevronRight size={14} className="chev trace-end" aria-hidden />
        </>
      }
    >
      <div className="trace-body trace-prose">{item.text}</div>
    </Collapsible>
  );
}

function ApprovalEntry({ item }: { item: ApprovalItem }) {
  const approval = useResolvedApproval(item.approval);
  return <ApprovalCard approval={approval} minimapKey={item.key} />;
}

function ChangedFile({ file }: { file: DiffSummaryItem["files"][number] }) {
  const revealDiff = useUi((state) => state.revealDiff);
  const threadId = useThreadOfTimeline();
  return (
    <li>
      <button type="button" onClick={() => {
        const thread = threadId ? useWorkspace.getState().threads[threadId] : null;
        if (thread) revealDiff(file.path, { threadId: thread.id, cwd: thread.cwd });
      }}>
        <span title={file.path}>{file.path}</span>
        {file.additions !== null ? <span className="diff-add">+{file.additions}</span> : null}
        {file.deletions !== null ? <span className="diff-del">-{file.deletions}</span> : null}
      </button>
    </li>
  );
}

function DiffSummary({ item }: { item: DiffSummaryItem }) {
  const openPanel = useUi((state) => state.togglePanel);
  const panelShowing = useUi((state) => state.panelOpen === true && state.panelTab === "diff");
  const [open, setOpen] = useOpenState(`diff:${item.key}`, false);
  const added = item.files.reduce((sum, file) => sum + (file.additions ?? 0), 0);
  const removed = item.files.reduce((sum, file) => sum + (file.deletions ?? 0), 0);
  return (
    <div className="diff-card">
      <div className="diff-summary">
        <FileDiffIcon size={16} aria-hidden />
        <button type="button" className="diff-count" aria-expanded={open} onClick={() => setOpen(!open)}>
          {item.files.length === 1 ? "1 file changed" : `${item.files.length} files changed`}
          <ChevronRight size={13} aria-hidden />
        </button>
        <span className="diff-add">+{added}</span>
        <span className="diff-del">-{removed}</span>
        <Button
          small
          tone="quiet"
          onClick={() => {
            if (!panelShowing) openPanel("diff");
          }}
        >
          View diff
        </Button>
      </div>
      {open ? (
        <ul className="changed-files" aria-label="Changed files">
          {item.files.map((file) => (
            <ChangedFile key={file.path} file={file} />
          ))}
        </ul>
      ) : null}
    </div>
  );
}

function Activity({ item }: { item: ActivityItem }) {
  if (item.activityType === "context-compaction") {
    const { text, state } = compactionActivityProps(item.content);
    return <CompactionDivider text={text} minimapKey={item.key} state={state} />;
  }
  return (
    <Collapsible
      className="trace"
      persistId={`activity:${item.key}`}
      summaryClassName="trace-summary"
      summary={
        <>
          <ChevronRight size={14} className="chev" aria-hidden />
          <span className="trace-label">{item.activityType}</span>
        </>
      }
    >
      <div className="trace-body">
        <pre tabIndex={0}>{JSON.stringify(item.content, null, 2)}</pre>
      </div>
    </Collapsible>
  );
}

const FALLBACK_WARNING_RE = /^(.+?)\s+is not available,\s*so this turn runs on\s+(.+?)\.?$/i;

function formatEngineWarning(text: string, engine: string | undefined, labels: Readonly<Record<string, string>>): string {
  const match = FALLBACK_WARNING_RE.exec(text.trim());
  if (!match) return text;
  const labelFor = (modelId: string) => (engine ? labels[`${engine}:${modelId}`] : undefined) || modelId;
  return `Ran on ${labelFor(match[2]!.trim())} — ${labelFor(match[1]!.trim())} unavailable`;
}

function Notice({ item }: { item: NoticeItem }) {
  const threadId = useThreadOfTimeline();
  const timestampFormat = useUi((state) => state.timestampFormat);
  const thread = useWorkspace((state) => (threadId ? state.threads[threadId] : undefined));
  const engines = useWorkspace((state) => state.engines.data);
  const modelLabels = useModelStore((state) => state.labels);
  const bannerMounted = useSyncExternalStore(subscribeErrorBannerState, () => isErrorBannerMounted(threadId, item.key));
  const preparation = item.code === "workspace_preparation_failed" || item.code === "workspace_preparation_unavailable";
  // Preserve the history and provider reason without offering a direct send.
  const sideQuestion = thread?.lifecycle?.relation === "side";
  const record = isHistoricalRecord(thread);
  const quota = usageLimitCopy(item.text);
  const resendable = !record && !quota && failureWantsResend(item.text);
  if (item.code === "run_stopped") {
    return (
      <div className="stop-mark" data-minimap={item.key}>
        <span aria-hidden /><Square size={12} aria-hidden />
        <span>{item.text}<span data-find-skip> · {clockTime(item.ts, timestampFormat)}</span></span>
        <span aria-hidden />
      </div>
    );
  }
  if (item.code === "context.compacted" || item.code === "context.compaction_stopped") return <CompactionDivider text={item.text} minimapKey={item.key} tone="neutral" />;
  if (item.code === "context.compaction_failed") return <CompactionDivider text={item.text} minimapKey={item.key} tone="error" />;
  if (item.code === "background.task.failed") {
    return (
      <div className="notice-error" role="alert" data-minimap={item.key}>
        <OctagonAlert size={16} aria-hidden />
        <div><strong>Background task failed</strong><p>{item.text}</p></div>
      </div>
    );
  }
  if (item.tone === "warn") return <ChiefWarnNotice item={item} />;
  if (item.code === "engine_warning" && item.tone === "neutral") {
    return (
      <div className="notice-info" role="status" data-notice-kind="engine_warning" data-minimap={item.key}>
        <Info size={14} aria-hidden />
        <span>{formatEngineWarning(item.text, thread?.engine, modelLabels)}</span>
      </div>
    );
  }
  if (item.tone === "neutral") return <p className="notice">{item.text}</p>;
  const copy = formatFailureCopy(item, thread?.engine, engines);
  // When ThreadErrorBanner is actively showing this failure above the composer, keep the
  // transcript entry as a concise marker so the user never sees two identical error cards.
  if (bannerMounted && !preparation && !record) {
    return <p className="notice" data-minimap={item.key}>{copy.failedEngineLabel ? `Run failed · ${copy.failedEngineLabel}` : "Run failed"}</p>;
  }
  const heading = sideQuestion ? "Couldn’t answer" : copy.switchedEngine && copy.failedEngineLabel ? `${copy.failedEngineLabel} failed` : "Run failed";
  return (
    <div className="notice-error" role="alert" data-minimap={item.key}>
      <OctagonAlert size={16} aria-hidden />
      <div>
        <strong>{heading}</strong>
        <p>{copy.switchedEngine ? copy.text.replace(`${copy.failedEngineLabel} failed: `, "") : copy.text}</p>
        {!record && !quota && item.code && !preparation && !resendable && !item.signIn ? <Pill>{item.code}</Pill> : null}
        {!record && copy.bundledSignIn ? (
          <div className="notice-actions">
            <Button small tone="primary" onClick={() => navigate({ name: "settings", section: "providers" })}>Open provider settings</Button>
          </div>
        ) : null}
        {resendable && threadId ? <div className="notice-actions"><ResendButton threadId={threadId} seq={item.seq} label="Resend" /></div> : null}
        {!record && threadId && item.runId && item.code === "workspace_preparation_failed" ? <PreparationRetryButton threadId={threadId} runId={item.runId} /> : null}
      </div>
    </div>
  );
}

/** The kind of a stopped task: a Claude or Codex subagent, a shell, or any other background task. */
export function stoppedKind(taskType: string): "Subagent" | "Shell" | "Background task" {
  if (taskType === "local_agent" || taskType === "codex_subagent") return "Subagent";
  return taskType === "local_bash" ? "Shell" : "Background task";
}

/** One task the engine stopped when its run ended: its kind, and its own words for it. */
function StoppedRow({ task }: { task: StoppedTask }) {
  const kind = stoppedKind(task.taskType);
  const Icon = kind === "Subagent" ? Users : kind === "Shell" ? Terminal : Clock;
  return (
    <div className="stopped-row">
      <Icon size={14} aria-hidden />
      <span className="stopped-text">
        <span className="stopped-kind">{kind}</span>
        {task.description ? ` · ${task.description}` : null}
      </span>
    </div>
  );
}

/** The tasks the engine stopped when this run ended, one row each, in the order it reported them. */
function Stopped({ item }: { item: StoppedItem }) {
  return (
    <div className="stopped" data-minimap={item.key}>
      <div className="stop-mark">
        <span aria-hidden />
        <Square size={12} aria-hidden />
        <span>Stopped when the run ended</span>
        <span aria-hidden />
      </div>
      <section className="steps tc" aria-label="Stopped when the run ended">
        {item.tasks.map((task) => (
          <StoppedRow key={task.taskId} task={task} />
        ))}
      </section>
    </div>
  );
}

function RunningStack({ tools }: { tools: ToolItem[] }) {
  const now = useNow(true);
  const oldest = tools[0];
  const shown = tools.slice(0, 3);
  return (
    <div className="tool-stack">
      <span className="tool-avatars" aria-hidden>
        {shown.map((tool) => (
          <EngineGlyph key={tool.key} name={tool.name} />
        ))}
        {tools.length > shown.length ? <span className="tool-more">+{tools.length - shown.length}</span> : null}
      </span>
      <span className="tool-stack-text">
        <strong>{tools.length} tools</strong>
        <span className="tone-info">{tools.length} working</span>
      </span>
      {oldest ? <span className="tool-stack-time">{elapsed(oldest.ts, now)}</span> : null}
    </div>
  );
}

/** The key hint is for keyboard focus; a pointer press on a row must not shift what lies below it. */
function keyboardOnRow(target: HTMLElement): boolean {
  if (!target.matches("button.tcr")) return false;
  try {
    return target.matches(":focus-visible");
  } catch {
    return true;
  }
}

const WORK_SEGMENT_WINDOW = 40;
const FOLD_ENTRY_WINDOW = 30;

/** Tool calls read as rows by kind; reasoning sits between them where it happened. */
export function WorkGroupView({ group, live }: { group: WorkGroup; live: boolean }) {
  const threadId = useThreadOfTimeline();
  const [focus, setFocus] = useState<{ copy: boolean } | null>(null);
  const [copied, setCopied] = useState(false);
  const call = use(ReturningWorkerCall);
  const [showAll, setShowAll] = useState(() => !!call && group.items.some((item) => item.kind === "tool" && item.callId === call));
  const sectionRef = useRef<HTMLElement>(null);
  // Reasoning stands where it happened; the calls between are read as rows by kind, once per change.
  const segments = useMemo(() => workSegments(group.items), [group.items]);
  const hiddenSegments = !showAll && segments.length > WORK_SEGMENT_WINDOW ? segments.length - WORK_SEGMENT_WINDOW : 0;
  const visibleSegments = hiddenSegments > 0 ? segments.slice(-WORK_SEGMENT_WINDOW) : segments;
  const markExpandFocus = useExpandReveal(sectionRef, hiddenSegments, () => setShowAll(true), "button.tcr, button, a, [tabindex]");
  const several = group.items.length > 1;
  const rows = visibleSegments.map((segment) =>
    "reasoning" in segment ? (
      <Reasoning key={segment.reasoning.key} item={segment.reasoning} live={live} />
    ) : (
      segment.runs.map((run) => (
        <div className="tg" key={run.key}>
          <TrailRun run={run} live={live} />
        </div>
      ))
    ),
  );
  return (
    <section
      ref={sectionRef}
      className="steps tc"
      aria-label="Activity"
      onKeyDown={(event) => trailKeys(event, () => setCopied(true))}
      onFocus={(event) => {
        const target = event.target as HTMLElement;
        setCopied(false);
        setFocus(keyboardOnRow(target) ? { copy: target.querySelector("[data-command]") !== null } : null);
      }}
      onBlur={() => {
        setFocus(null);
        setCopied(false);
      }}
    >
      <SurfacedWorkflows value={several}>
        <ShowAllControl hiddenCount={hiddenSegments} onReveal={(event) => { markExpandFocus(event); setShowAll(true); }} />
        {rows}
      </SurfacedWorkflows>
      {several ? <WorkflowCards items={group.items} threadId={threadId} live={live} /> : null}
      {focus ? (
        <div className="tchint">
          <span aria-hidden><kbd>↑</kbd><kbd>↓</kbd>Move</span>
          <span aria-hidden><kbd>→</kbd>Open</span>
          <span aria-hidden><kbd>←</kbd>Close</span>
          {focus.copy ? <span aria-hidden><kbd>C</kbd>Copy command</span> : null}
          {copied ? <span role="status">Copied</span> : null}
        </div>
      ) : null}
    </section>
  );
}

/** The same run summary at the Chat edge and inside side conversations. */
export function Working({ row, tools }: { row: WorkingRow; tools: ToolItem[] }) {
  const now = useNow(true);
  const tool = tools.length === 1 ? tools[0] : null;
  const activity = tool ? traceTool(tool).action : null;
  const action = activity ? {
    command: "Running a command", edit: "Editing files", read: "Reading files", web: "Searching the web",
    "code-search": "Searching code", browser: "Using the browser", other: "Running a tool",
  }[activity] : null;
  return (
    <details className="live-work">
      <summary className="run-status-row">
        <span className="run-status" role="status">{action ?? (tools.length ? tools.length + " tools running" : "Thinking")}</span>
        <span className="run-status-detail" aria-live="off">{elapsed(row.since, now)}</span>
        <ChevronRight size={14} aria-hidden />
      </summary>
      {tools.length > 1 ? <RunningStack tools={tools} /> : null}
      {tools.length ? <ul>{tools.map((current) => <li key={current.key}>{current.name}</li>)}</ul> : (
        <p className="run-status-detail">No tools are running.</p>
      )}
    </details>
  );
}

/**
 * The summary of a finished turn. Closed folds keep their body unmounted so large
 * threads do not retain hidden subtrees; opening renders entries with a window cap.
 */
function Fold({ fold, live }: { fold: TurnFold; live: boolean }) {
  const threadId = useThreadOfTimeline();
  const returning = use(ReturningWorkerCall) !== null;
  const [open, setOpen] = useOpenState(`fold:${fold.key}`, returning);
  const [showAll, setShowAll] = useState(returning);
  const workRef = useRef<HTMLDivElement>(null);
  const tools = useMemo(() => foldTools(fold.entries), [fold.entries]);
  const hiddenCount = !showAll && fold.entries.length > FOLD_ENTRY_WINDOW ? fold.entries.length - FOLD_ENTRY_WINDOW : 0;
  const visibleEntries = hiddenCount > 0 ? fold.entries.slice(-FOLD_ENTRY_WINDOW) : fold.entries;
  const markExpandFocus = useExpandReveal(
    workRef,
    hiddenCount,
    () => { setOpen(true); setShowAll(true); },
    ".work-fold button, .work-fold a, .work-fold [tabindex], button.work-summary",
  );
  return (
    <div ref={workRef} className="work">
      <SurfacedWorkflows value>
      <Collapsible
        open={open}
        onOpenChange={setOpen}
        summaryClassName="work-summary"
        summary={
          <>
            <span>{fold.label}</span>
            <ChevronRight size={14} className="chev" aria-hidden />
          </>
        }
      >
        {open ? (
          <div className="work-fold">
            <ShowAllControl hiddenCount={hiddenCount} onReveal={(event) => { markExpandFocus(event); setShowAll(true); }} />
            {visibleEntries.map((entry) => (
              <TimelineRow key={entry.key} entry={entry} live={false} tools={NO_TOOLS} />
            ))}
            <GroupControls entries={fold.entries} />
          </div>
        ) : null}
      </Collapsible>
      </SurfacedWorkflows>
      {/* A workflow outlives the turn that launched it, so it stays in view. */}
      <WorkflowCards items={tools} threadId={threadId} live={live} />
      <hr />
    </div>
  );
}

const NO_TOOLS: ToolItem[] = [];

/**
 * A finished turn's calls by the outcome the engine reported. The count line belongs to every
 * turn with tool calls; the bulk controls join it only once there are four or more groups.
 */
function GroupControls({ entries }: { entries: readonly TimelineEntry[] }) {
  const { setMany } = useOpenControl();
  const threadId = useThreadOfTimeline();
  const { ids, groups } = useMemo(() => groupIds(entries), [entries]);
  const tools = useMemo(() => foldTools(entries).filter((item): item is ToolItem => item.kind === "tool"), [entries]);
  const runId = tools[0]?.runId ?? null;
  const contextRuns = useTimelineRuns();
  // The fold's own run says whether its calls are still running; the page's live flag also covers
  // a later run, so it must not decide this. A run with no recorded span has ended.
  const storeRun = useThreadLogs((state) => (threadId && runId ? (state.logs[threadId]?.runs[runId] ?? null) : null));
  const contextRun = runId && contextRuns && Object.hasOwn(contextRuns, runId) ? contextRuns[runId]! : null;
  const run = contextRun ?? storeRun;
  const live = run !== null && run.endedAt === null;
  const count = useMemo(() => turnOutcomeText(tools, live, run?.outcome === "cancelled"), [tools, live, run?.outcome]);
  if (tools.length === 0) return null;
  return (
    <div className="tcmini">
      <span className="cnt">{count}</span>
      {groups >= 4 ? (
        <>
          <button type="button" className="lk" onClick={() => setMany(ids, true)}>
            Expand all
          </button>
          <span className="sep" aria-hidden />
          <button type="button" className="lk" onClick={() => setMany(ids, false)}>
            Collapse all
          </button>
        </>
      ) : null}
    </div>
  );
}

export function TimelineRow({ entry, live, tools, quoteToBot }: { entry: TimelineEntry; live: boolean; tools: ToolItem[]; quoteToBot?: CrewQuoteAction }) {
  switch (entry.kind) {
    case "work":
      return <WorkGroupView group={entry} live={live} />;
    case "fold":
      return <Fold fold={entry} live={live} />;
    case "working":
      return <Working row={entry} tools={tools} />;
    default:
      return <ThreadItemView item={entry} live={live} quoteToBot={quoteToBot} />;
  }
}

function ItemView({ item, live, quoteToBot }: { item: Exclude<TimelineEntry, WorkGroup | TurnFold | WorkingRow>; live: boolean; quoteToBot?: CrewQuoteAction }) {
  switch (item.kind) {
    case "message":
      // What a message's Markdown and plan card remember is keyed by the message, so two messages
      // with the same <details> summary, or a revised plan, never share a state.
      return (
        <OpenStatePrefix value={item.key}>
          <Message item={item} live={live} quoteToBot={quoteToBot} />
        </OpenStatePrefix>
      );
    case "approval":
      return <ApprovalEntry item={item} />;
    case "plan":
      return (
        <>
          {item.elapsedLabel ? <div className="work"><p className="work-summary">{item.elapsedLabel}</p></div> : null}
          <PlanRow item={item} live={live && item.turnLive !== false} />
        </>
      );
    case "diff":
      return <DiffSummary item={item} />;
    case "notice":
      return <Notice item={item} />;
    case "activity":
      return <Activity item={item} />;
    case "stopped":
      return <Stopped item={item} />;
    case "bot_result":
      return <BotResultRow item={item} />;
    case "counterexample_finding":
      return <InlineFindingCard item={item} />;
    case "counterexample_comparison":
      return <ComparisonCard item={item} />;
    case "context_handoff":
      return <ContextHandoffPill item={item} />;
  }
}

export const ThreadItemView = memo(ItemView);
