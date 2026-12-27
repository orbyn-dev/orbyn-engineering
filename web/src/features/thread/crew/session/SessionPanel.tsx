import { FileText, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { Thread } from "../../../../api/types";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { useLayoutWidth } from "../../../../lib/useLayout";
import { useNow } from "../../../../lib/useNow";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { botTabId, useUi } from "../../../../product/state/ui";
import type { BackgroundTaskState } from "../../../../product/timeline/types";
import { IconButton } from "../../../../ui/controls";
import { api } from "../../../../api/client";
import { useAsync } from "../../../../lib/useAsync";
import { useSharedSessionPlan } from "../../session-plan/threadSessionStore";
import { SessionPlanDialog } from "../../session-plan/SessionPlanDialog";
import { QuestionList } from "../questions/QuestionList";
import { questionCountSummary, questionOutlineOf } from "../questions/questionOutline";
import { DeliverablesSection } from "../deliverables/DeliverablesSection";
import { changedFileRowsOf, deliverableCountSummary, deliverableOutlineOf } from "../deliverables/deliverablesModel";
import { DelegatedWorkSection } from "../completion/delegatedWork";
import { ContextEvidenceView } from "../explain/ContextEvidenceView";
import { contextEvidenceFromSession } from "../explain/contextEvidence";
import { SkillInventoryRow, sessionSkillInventoryOf } from "../explain/planE/skillInventory";
import { JobSection } from "./JobSection";
import { MonitoringRecordSection, NoticeSection, RecoverySection, WakeSuppressedSection } from "./NoticeSection";
import {
  JOBS_ACTIVE,
  TASKS_ACTIVE,
  WORKERS_ACTIVE,
  foldPanelSections,
  jobCountSummary,
  sectionWouldFold,
  taskCountSummary,
  type PanelFold,
} from "./sessionFold";
import { shortClock, workerNameOf } from "./sessionFormat";
import { noticeCopyOf, recoveryRowsOf, type NoticeCopy } from "./sessionNotices";
import {
  buildJobRows,
  buildTaskRows,
  buildWorkerRows,
  environmentRows,
} from "./sessionRows";
import type { SectionKey } from "./sessionTypes";
import { sessionMonitoringOf, sessionWakeSuppressedOf } from "./sessionTypes";
import { TaskSection } from "./TaskSection";
import { todoStateOf } from "../todos/ToDoDock";
import { sessionStatsOf, sessionStatsStateOf } from "./progress/sessionProgress";
import { SessionStatsGrid } from "./progress/SessionStatsGrid";
import { usePendingTaskFocus, useThreadSessionView } from "./useThreadSessionView";
import {
  formatOverlapDuration,
  summarizeSessionParallelism,
} from "../../../crew";
import { ChiefWorkLogJumpRow } from "../chiefComms/ChiefWorkLogView";
import { WorkerSection } from "./WorkerSection";
import "./sessionPanel.css";

const EMPTY_TASKS: Readonly<Record<string, BackgroundTaskState>> = {};

const STEP_DOT_STATE: Record<string, "done" | "ongoing" | "idle" | "failed"> = {
  completed: "done",
  in_progress: "ongoing",
  pending: "idle",
  failed: "failed",
  stopped: "idle",
};

const STEP_DOT_LABEL: Record<string, string> = {
  done: "Done",
  ongoing: "Active",
  idle: "Pending",
  failed: "Failed",
};

function PlanStepRow({ title, completed, status }: { title: string; completed: boolean; status?: string }) {
  const state = STEP_DOT_STATE[todoStateOf({ text: title, completed, status })] ?? "idle";
  return (
    <div className="crew-sp-step">
      <span className="crew-sp-step-glyph" role="img" aria-label={STEP_DOT_LABEL[state]}>
        <i className={"crew-sp-step-dot " + state} />
      </span>
      <span>{title}</span>
    </div>
  );
}

function SpSection({ label, count, action, children }: { label: string; count?: string; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="crew-sp-section" aria-label={label}>
      <div className="crew-sp-section-head">
        <b>{label}</b>
        {count ? <span className="crew-sp-count">{count}</span> : null}
        {action}
      </div>
      {children}
    </section>
  );
}

function FoldControl({
  folded,
  hiddenCount,
  hiddenLabel,
  expanded,
  canCollapse,
  onToggle,
}: {
  folded: boolean;
  hiddenCount: number;
  hiddenLabel: string;
  expanded: boolean;
  canCollapse: boolean;
  onToggle: () => void;
}) {
  if (folded) {
    return (
      <button type="button" className="crew-sp-fold" aria-expanded={false} onClick={onToggle}>
        <span className="chev" aria-hidden="true">›</span>
        Show {hiddenCount} more{hiddenLabel ? " · " + hiddenLabel : ""}
      </button>
    );
  }
  if (expanded && canCollapse) {
    return (
      <button type="button" className="crew-sp-fold" aria-expanded={true} onClick={onToggle}>
        <span className="chev" aria-hidden="true">⌄</span>
        Show fewer
      </button>
    );
  }
  return null;
}

/**
 * Thread-scoped session panel: Environment, Workers, Shared tasks and Background jobs, in that
 * order, with full counts when folded. Selecting a worker opens its own conversation; reading the
 * panel starts no run.
 */
export function SessionPanel({
  thread,
  goal,
  bots,
  refreshToken,
  goalActive: goalActiveProp,
}: {
  thread: Thread;
  goal: CrewGoal | null;
  bots?: readonly DelegatedBotSummary[];
  refreshToken?: string | number;
  /** Explicit goal-active signal from the thread channel; omitted falls back to view/goal state. */
  goalActive?: boolean;
}) {
  const { view, status, error, lastUpdatedAt, refreshing, refresh } = useThreadSessionView(thread.id, refreshToken);
  const layout = useLayoutWidth();
  const stopAllCopy =
    layout === "phone"
      ? "Close this sheet to use Stop all in the thread · open a worker to stop one."
      : "Use Stop all in the thread · open a worker to stop one.";
  // W5's optional Chief monitoring delivery/clear record; absent on older payloads / worker threads.
  const monitoringRecords = sessionMonitoringOf(view?.monitoring);
  const wakeSuppressed = sessionWakeSuppressedOf(view?.wake_suppressed);
  const openPanelTab = useUi((state) => state.openPanelTab);
  const threadTasks = useThreadLogs((state) => state.logs[thread.id]?.backgroundTasks ?? EMPTY_TASKS);
  const skillInventory = sessionSkillInventoryOf(view?.skill_inventory);
  const [expandedSections, setExpandedSections] = useState<ReadonlySet<SectionKey>>(() => new Set());
  const [expandedTaskId, setExpandedTaskId] = useState<string | null>(null);
  const [planOpen, setPlanOpen] = useState(false);
  const noticesJumpRef = useRef<HTMLButtonElement>(null);
  const recordJumpRef = useRef<HTMLButtonElement>(null);
  const jumpTo = (target: HTMLButtonElement | null) => { target?.scrollIntoView?.({ block: "nearest" }); target?.focus({ preventScroll: true }); };

  useEffect(() => {
    // Switching threads clears the old selection before showing new data.
    setExpandedSections(new Set());
    setExpandedTaskId(null);
    setPlanOpen(false);
  }, [thread.id]);

  const openBot = useCallback((botId: string) => {
    if (!botId) return;
    openPanelTab(botTabId(botId));
  }, [openPanelTab]);

  const running = Boolean(view && (view.background_jobs.some((job) => job.state === "running") || view.workers.some((worker) => worker.group === "running")));
  const now = useNow(running);

  const workerRows = useMemo(() => (view ? buildWorkerRows(view.workers, view.shared_tasks, now) : []), [view, now]);
  const taskRows = useMemo(() => (view ? buildTaskRows(view.shared_tasks) : []), [view]);
  const jobRows = useMemo(() => (view ? buildJobRows(view.background_jobs, view.workers, view.shared_tasks) : []), [view]);
  const parallelSummary = useMemo(
    () => (view && (view.workers.length > 0 || view.shared_tasks.length > 0)
      ? summarizeSessionParallelism({ workers: view.workers, tasks: view.shared_tasks, goal, nowMs: now })
      : null),
    [view, goal, now],
  );
  const fold: PanelFold = useMemo(
    () => foldPanelSections(workerRows, taskRows, jobRows, expandedSections),
    [workerRows, taskRows, jobRows, expandedSections],
  );
  const noticeCopies = useMemo<NoticeCopy[]>(
    () => (view ? view.notices.map((notice) => noticeCopyOf(notice, view)) : []),
    [view],
  );
  const recovery = useMemo(() => (view ? recoveryRowsOf(view) : []), [view]);
  const questionOutline = useMemo(() => questionOutlineOf(view?.questions), [view?.questions]);
  const deliverableOutline = useMemo(() => deliverableOutlineOf(view?.deliverables), [view?.deliverables]);
  const taskIds = useMemo(() => new Set(view?.shared_tasks.map((task) => task.id) ?? []), [view]);
  const workerByThread = useMemo(() => {
    const map = new Map<string, { botId: string; name: string }>();
    for (const worker of view?.workers ?? []) {
      if (worker.worker_thread_id) map.set(worker.worker_thread_id, { botId: worker.bot_id, name: workerNameOf(worker) });
    }
    return map;
  }, [view]);
  const openQuestionTask = useCallback((taskId: string) => {
    setExpandedTaskId(taskId);
    setExpandedSections((previous) => {
      if (previous.has("tasks")) return previous;
      const next = new Set(previous);
      next.add("tasks");
      return next;
    });
    requestAnimationFrame(() => {
      const target = document.querySelector<HTMLElement>('[data-task-id="' + CSS.escape(taskId) + '"]');
      if (target && typeof target.scrollIntoView === "function") target.scrollIntoView({ block: "center" });
    });
  }, []);
  usePendingTaskFocus(thread.id, view, taskIds, refreshing, refresh, openQuestionTask);
  const contextRecord = view?.context ?? null;
  const sessionStats = sessionStatsOf(view?.stats);
  const sessionStatsState = sessionStatsStateOf(sessionStats);
  const threadContext = useMemo(() => (contextRecord ? contextEvidenceFromSession(contextRecord) : null), [contextRecord]);
  // Context rows are evidence: never shown for an untrusted, imported, scratch or removed-project thread.
  const contextTrusted = Boolean(view?.environment.trusted) && !thread.imported_at && !thread.scratch && !thread.project_removed;

  const toggleSection = useCallback((key: SectionKey) => {
    setExpandedSections((previous) => {
      const next = new Set(previous);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });
  }, []);

  const lastRead = lastUpdatedAt ? shortClock(new Date(lastUpdatedAt).toISOString()) : null;
  const env = view?.environment;

  const goalActive = goalActiveProp ?? (goal?.state === "active" || view?.environment.goal_state === "active");
  // A thread with any delegated Crew work or goal is a Team Session; an idle or direct thread is Solo.
  const team = Boolean(
    view && (
      view.workers.length > 0 ||
      view.shared_tasks.length > 0 ||
      (view.deliverables?.length ?? 0) > 0
    ),
  );
  const solo = view !== null && !team;
  const planRead = useSharedSessionPlan(thread.id, { enabled: solo });
  const diffRead = useAsync(
    "session-panel-diff:" + thread.id,
    (signal) => api.diff(thread.id, signal),
    { enabled: solo },
  );
  const plan = planRead.status === "ready" ? (planRead.data?.plan ?? null) : null;
  const planSteps = plan?.steps ?? [];
  const changedFiles = useMemo(
    () => (diffRead.status === "ready" ? changedFileRowsOf(diffRead.data) : []),
    [diffRead],
  );
  // All-Unknown session stats are noise; only recorded readings are shown.
  const showSessionStats = sessionStatsState === "recorded" || sessionStatsState === "measured_zero";
  const questionRows = questionOutline.rows.length;
  return (
    <section className="crew-session-panel">
      <div className="crew-sp-bar">
        {!solo || planSteps.length === 0 ? (
          <button
            type="button"
            className="btn btn-secondary btn-small crew-sp-plan-btn"
            aria-haspopup="dialog"
            onClick={() => setPlanOpen(true)}
          >
            <FileText size={13} aria-hidden />
            <span>View / Edit plan</span>
          </button>
        ) : null}
        <div className="crew-sp-bar-end">
          {lastRead ? <span className="crew-sp-read">Last read {lastRead}</span> : null}
          <IconButton label="Refresh session" busy={refreshing} onClick={refresh}>
            <RefreshCw size={14} aria-hidden />
          </IconButton>
        </div>
      </div>
      <div className="crew-sp-scroll">
        {status === "offline" ? (
          <div className="crew-sp-banner warn" role="status">
            <b>Offline · Reconnect to refresh sessions</b>
            <p>
              {lastRead ? "Showing last activity from " + lastRead + ". " : ""}
              Sessions refresh automatically when the device reconnects.
            </p>
          </div>
        ) : null}
        {status === "disconnected" ? (
          <div className="crew-sp-banner alert" role="status">
            <div className="crew-sp-banner-row">
              <b>Disconnected</b>
              <button type="button" className="btn btn-secondary btn-small" onClick={refresh}>Check again</button>
            </div>
            <p>
              {view && lastRead
                ? "Can’t reach the Orbyn service. Showing last activity from " + lastRead + "."
                : "Can’t reach the Orbyn service."}
            </p>
          </div>
        ) : null}
        {status === "unavailable" ? (
          <div className="crew-sp-banner alert" role="status">
            <div className="crew-sp-banner-row">
              <b>Session unavailable</b>
              <button type="button" className="btn btn-secondary btn-small" onClick={refresh}>Try again</button>
            </div>
            <p>{error ?? "The session view could not be read. Nothing here is current."}</p>
          </div>
        ) : null}
        {!view && status === "loading" ? (
          <p className="crew-sp-state" role="status">Reading session…</p>
        ) : null}
        {!view && (status === "offline" || status === "disconnected") ? (
          <p className="crew-sp-state" role="status">No last-known session is available on this device yet.</p>
        ) : null}
        {showSessionStats ? (
          <div className="crew-sp-session-stats" data-session-stats-state={sessionStatsState}>
            <small className="crew-sp-stats-title">Session stats</small>
            <SessionStatsGrid stats={sessionStats} ariaLabel="Session statistics" />
          </div>
        ) : null}
        {view && env && solo ? (
          <>
            {planSteps.length > 0 ? (
              <SpSection
                label="Plan"
                count={planSteps.length + (planSteps.length === 1 ? " step" : " steps")}
                action={(
                  <button type="button" className="crew-sp-edit" onClick={() => setPlanOpen(true)}>Edit</button>
                )}
              >
                {planSteps.map((step) => (
                  <PlanStepRow key={step.id} title={step.title} completed={step.completed} status={step.status} />
                ))}
              </SpSection>
            ) : null}

            {changedFiles.length > 0 ? (
              <SpSection label="Files" count={changedFiles.length + " changed"}>
                <div className="crew-sp-files" role="list" aria-label="Changed files">
                  {changedFiles.map((file) => (
                    <div key={file.path} className="crew-sp-file" role="listitem">
                      <span className="crew-sp-file-meta">
                        <b>{file.path}</b>
                        <small>{file.statusLabel}</small>
                      </span>
                      <span className="crew-sp-pill muted">Changed</span>
                    </div>
                  ))}
                </div>
              </SpSection>
            ) : null}
          </>
        ) : null}
        {view && env ? <ChiefWorkLogJumpRow thread={thread} team={team} /> : null}
        {view && env && team ? (
          <>
            {parallelSummary ? (
              <div
                className="crew-sp-parallel-strip"
                role="status"
                aria-label="Parallel run overlap and blocker summary"
                data-parallel-summary={parallelSummary.mode}
                data-overlap-source="actual-events"
              >
                <div className="crew-sp-parallel-row">
                  <b>
                    {parallelSummary.activeExecutingCount > 1
                      ? `${parallelSummary.activeExecutingCount} executing in parallel`
                      : parallelSummary.activeExecutingCount === 1
                        ? "1 executing"
                        : "0 executing"}
                  </b>
                  {parallelSummary.waitingCount > 0 ? (
                    <span className="crew-sp-pstate" data-parallel-state="waiting">
                      {parallelSummary.waitingCount} waiting
                    </span>
                  ) : null}
                  {parallelSummary.queuedCount > 0 ? (
                    <span className="crew-sp-pstate" data-parallel-state="queued">
                      {parallelSummary.queuedCount} queued
                    </span>
                  ) : null}
                  {(() => {
                    const overlap = parallelSummary.mode === "interrupted"
                      ? { state: "failed" as const, ov: "interrupted", label: "Interrupted" }
                      : parallelSummary.incompleteTiming
                        ? { state: "unknown" as const, ov: "omitted", label: "Timing omitted" }
                        : parallelSummary.overlapMs !== null && parallelSummary.overlapMs > 0
                          ? { state: "executing" as const, ov: "active", label: "Overlap " + formatOverlapDuration(parallelSummary.overlapMs) }
                          : { state: undefined, ov: "none", label: "No overlap" };
                    return (
                      <span className="crew-sp-pstate" data-parallel-state={overlap.state} data-overlap-state={overlap.ov}>
                        {overlap.label}
                      </span>
                    );
                  })()}
                </div>
                {parallelSummary.overlapWindow ? (
                  <small className="crew-sp-parallel-meta">
                    Elapsed overlap from actual events (
                    {parallelSummary.overlapWindow.windowCount > 1
                      ? `${parallelSummary.overlapWindow.windowCount} windows within `
                      : null}
                    {shortClock(parallelSummary.overlapWindow.startIso)}–{shortClock(parallelSummary.overlapWindow.endIso)}
                    ) · queue time excluded
                  </small>
                ) : null}
                {parallelSummary.dependencyChains.length > 0 ? (
                  [...parallelSummary.dependencyChains]
                    .sort((a, b) => Number(b.some((n) => n.state === "waiting")) - Number(a.some((n) => n.state === "waiting")))
                    .map((chain, chainIdx) => (
                      <div
                        key={chain.map((n) => n.id).join("->") + ":" + chainIdx}
                        className="crew-sp-dep-chain"
                        data-dependency-chain="true"
                        aria-label="Dependency chain"
                      >
                        {chain.map((node, idx) => (
                          <span className="crew-sp-dep-step" key={node.id + ":" + idx}>
                            {idx > 0 ? <span aria-hidden="true">→</span> : null}
                            <span
                              className="crew-sp-pstate"
                              data-parallel-state={node.cycle ? "failed" : node.state}
                              data-dependency-cycle={node.cycle ? "true" : undefined}
                            >
                              {node.title} ({node.stateLabel})
                            </span>
                          </span>
                        ))}
                      </div>
                    ))
                ) : null}
                {parallelSummary.activeExecutingCount > 0 ? (
                  <small className="crew-sp-stop-scope" data-stop-scope="explicit">
                    {stopAllCopy}
                  </small>
                ) : null}
              </div>
            ) : null}
            {view.workers.length > 0 ? (
              <SpSection label="Workers" count={String(view.workers.length)}>
                <WorkerSection rows={fold.workers.rows} onOpenBot={openBot} threadId={thread.id} trusted={contextTrusted} onRefresh={refresh} policy={view.policy ?? null} projectId={thread.project_id} goalActive={goalActive} />
                <FoldControl
                  folded={fold.workers.folded}
                  hiddenCount={fold.workers.hiddenCount}
                  hiddenLabel={fold.workers.hiddenLabel}
                  expanded={expandedSections.has("workers")}
                  canCollapse={sectionWouldFold(workerRows, WORKERS_ACTIVE)}
                  onToggle={() => toggleSection("workers")}
                />
              </SpSection>
            ) : null}

            {view.shared_tasks.length > 0 ? (
              <SpSection label="Shared tasks" count={taskCountSummary(view.shared_tasks)}>
                <TaskSection
                  rows={fold.tasks.rows}
                  tasks={view.shared_tasks}
                  goal={goal}
                  goalAcceptance={view.goal_acceptance ?? null}
                  expandedTaskId={expandedTaskId}
                  onToggleTask={setExpandedTaskId}
                  onOpenBot={openBot}
                  threadId={thread.id}
                  deliverables={view.deliverables}
                  onRefresh={refresh}
                />
                <FoldControl
                  folded={fold.tasks.folded}
                  hiddenCount={fold.tasks.hiddenCount}
                  hiddenLabel={fold.tasks.hiddenLabel}
                  expanded={expandedSections.has("tasks")}
                  canCollapse={sectionWouldFold(taskRows, TASKS_ACTIVE)}
                  onToggle={() => toggleSection("tasks")}
                />
              </SpSection>
            ) : null}
          </>
        ) : null}
        {view && env ? (
          <>
            {view.background_jobs.length > 0 ? (
              <SpSection label="Background jobs" count={jobCountSummary(view.background_jobs)}>
                <JobSection rows={fold.jobs.rows} threadId={thread.id} threadTasks={threadTasks} onRefresh={refresh} />
                <FoldControl
                  folded={fold.jobs.folded}
                  hiddenCount={fold.jobs.hiddenCount}
                  hiddenLabel={fold.jobs.hiddenLabel}
                  expanded={expandedSections.has("jobs")}
                  canCollapse={sectionWouldFold(jobRows, JOBS_ACTIVE)}
                  onToggle={() => toggleSection("jobs")}
                />
              </SpSection>
            ) : null}

            {questionRows > 0 ? (
              <SpSection label="Questions" count={questionCountSummary(questionOutline)}>
                <QuestionList
                  outline={questionOutline}
                  scope="thread"
                  showSummary={false}
                  resolveWorker={(workerThreadId) => workerByThread.get(workerThreadId) ?? null}
                  onOpenBot={openBot}
                  taskExists={(taskId) => taskIds.has(taskId)}
                  onOpenTask={openQuestionTask}
                />
              </SpSection>
            ) : null}

            {noticeCopies.length > 0 ? (
              <SpSection label="Monitoring notices" count={String(noticeCopies.length)}
                action={monitoringRecords.length > 0 ? <button ref={noticesJumpRef} type="button" className="crew-sp-edit" onClick={() => jumpTo(recordJumpRef.current)}>View record</button> : undefined}>
                <NoticeSection notices={noticeCopies} onOpenBot={openBot} />
              </SpSection>
            ) : null}

            {monitoringRecords.length > 0 ? (
              <SpSection label="Monitoring record" count={String(monitoringRecords.length)}
                action={noticeCopies.length > 0 ? <button ref={recordJumpRef} type="button" className="crew-sp-edit" onClick={() => jumpTo(noticesJumpRef.current)}>Back to notices</button> : undefined}>
                <MonitoringRecordSection records={monitoringRecords} />
              </SpSection>
            ) : null}

            <RecoverySection rows={recovery} goalState={env.goal_state} onOpenBot={openBot} />

            {team ? (
              <SpSection
                label="Deliverables"
                count={deliverableOutline.rows.length > 0 ? deliverableCountSummary(deliverableOutline) : undefined}
              >
                <DeliverablesSection deliverables={view.deliverables} threadId={thread.id} onRefresh={refresh} />
              </SpSection>
            ) : null}
          </>
        ) : null}
        {view && env ? (
          <details className="crew-sp-details">
            <summary>Details</summary>
            <SpSection label="Environment">
              <dl className="crew-sp-env">
                {environmentRows(env).map((row) => (
                  <div key={row.label}>
                    <dt>{row.label}</dt>
                    <dd className={row.missing ? "crew-sp-muted" : undefined}>{row.value}</dd>
                  </div>
                ))}
              </dl>
            </SpSection>

            {skillInventory && contextTrusted ? (
              <SpSection label="Skill inventory">
                <SkillInventoryRow inventory={skillInventory} variant="session" />
              </SpSection>
            ) : null}

            {threadContext ? (
              <SpSection label="Context" count={(threadContext.sourceCount + " source" + (threadContext.sourceCount === 1 ? "" : "s"))}>
                <ContextEvidenceView context={threadContext} trusted={contextTrusted} compact />
              </SpSection>
            ) : null}

            {wakeSuppressed.length > 0 ? (
              <SpSection label="Wake suppression record" count={String(wakeSuppressed.length)}>
                <WakeSuppressedSection records={wakeSuppressed} />
              </SpSection>
            ) : null}

            {contextTrusted ? <DelegatedWorkSection view={view} /> : null}
          </details>
        ) : null}
      </div>
      {planOpen ? <SessionPlanDialog key={thread.id} threadId={thread.id} bots={bots} onClose={() => setPlanOpen(false)} /> : null}
    </section>
  );
}
