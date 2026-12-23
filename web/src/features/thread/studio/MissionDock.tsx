import { ChevronDown, ChevronUp, ListTodo, Loader2 } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import type { EngineStatus, QueuedMessage, Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { toFailure } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { botAllStopKey, usePendingStop } from "../../crew";
import { api } from "../api";
import { isDelegatedBotLive } from "../crew/botMapping";
import { ChiefPlanDockView, useChiefPlanData } from "../crew/todos/ChiefPlanDock";
import { todoStateOf, type TodoStep } from "../crew/todos/ToDoDock";
import "./studioMissionDock.css";

export interface MissionDockConfig {
  bots: readonly DelegatedBotSummary[];
  goalObjective?: string | null;
  onStopBots?: () => void;
}

/**
 * Single source of truth for whether MissionDock owns the thread's Goal display and controls,
 * preventing a duplicate inline GoalLine above the composer when MissionDock is mounted.
 */
export function shouldMissionDockOwnGoal(params: {
  record: boolean;
  hero: boolean;
  thread: Pick<Thread, "goal" | "lifecycle">;
}): boolean {
  return (
    !params.record &&
    !params.hero &&
    !params.thread.lifecycle?.archived_at &&
    Boolean(params.thread.goal?.objective?.trim())
  );
}

function formatElapsed(ms: number): string {
  const totalSeconds = Math.max(0, Math.floor(ms / 1000));
  if (totalSeconds < 60) return `${totalSeconds}s`;
  const minutes = Math.floor(totalSeconds / 60);
  if (minutes < 60) {
    const seconds = totalSeconds % 60;
    return `${minutes}m ${String(seconds).padStart(2, "0")}s`;
  }
  const hours = Math.floor(minutes / 60);
  const remMinutes = minutes % 60;
  return `${hours}h ${String(remMinutes).padStart(2, "0")}m`;
}

function formatGoalStatus(status: string): string {
  const words = status.trim().replace(/_/g, " ");
  if (!words) return "";
  return words[0]!.toUpperCase() + words.slice(1);
}

function goalSummaryOf(
  goalObjective: string | null | undefined,
  planTitle: string | null | undefined,
  steps: readonly TodoStep[],
  threadTitle: string,
): string {
  const objective = goalObjective?.trim();
  if (objective) return objective;
  const activeStep = steps.find((step) => todoStateOf(step) === "in_progress")?.text.trim();
  if (activeStep) return activeStep;
  const titled = planTitle?.trim();
  if (titled) return titled;
  const fallback = threadTitle.trim();
  return fallback || "Active mission";
}

function useElapsedLabel(startedAt: string | null | undefined, active: boolean): string | null {
  const startedMs = useMemo(() => {
    if (!active || !startedAt) return null;
    const parsed = Date.parse(startedAt);
    return Number.isFinite(parsed) ? parsed : null;
  }, [active, startedAt]);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (startedMs === null) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [startedMs]);
  if (startedMs === null) return null;
  return formatElapsed(now - startedMs);
}

/**
 * Unified Mission Dock above the composer (Phase 1 · #4609).
 * Combines active goal/run progress, To-dos + workflow actions, and queued prompts
 * into one calm collapsible surface, rendering nothing when idle with no items.
 */
export function MissionDock({
  thread,
  engine,
  bots,
  goalObjective,
  queued,
  editingQueue = false,
  serviceDown = false,
  stoppingRun = false,
  onStopRun,
  onStopBots,
  queuedContent,
}: {
  thread: Thread;
  engine: EngineStatus | null;
  bots: readonly DelegatedBotSummary[];
  goalObjective?: string | null;
  queued: readonly QueuedMessage[];
  editingQueue?: boolean;
  serviceDown?: boolean;
  stoppingRun?: boolean;
  onStopRun?: () => Promise<void> | void;
  onStopBots?: () => void;
  queuedContent?: ReactNode;
}) {
  const detailsId = useId();
  const panelsRef = useRef<HTMLDivElement>(null);
  const planData = useChiefPlanData(thread.id);
  const refreshThread = useWorkspace((state) => state.refreshThread);
  const pushToast = useUi((state) => state.pushToast);
  const pendingStopBots = usePendingStop(botAllStopKey(thread.id));
  const [expanded, setExpanded] = useState(false);
  const [togglingGoal, setTogglingGoal] = useState(false);

  const liveBots = useMemo(() => bots.filter(isDelegatedBotLive), [bots]);
  const hasActiveRun = thread.active_run !== null;
  const hasThreadGoal = Boolean(thread.goal?.objective?.trim());
  const hasGoal = Boolean(goalObjective?.trim() || thread.goal?.objective?.trim());
  const hasSteps = planData.steps.length > 0;
  const hasQueued = queued.length > 0 || editingQueue;
  const hasHeldQueue = queued.some((item) => item.held);
  const isLive = hasActiveRun || liveBots.length > 0;
  const hasDetails = hasSteps || hasQueued;

  useEffect(() => {
    setExpanded(false);
  }, [thread.id]);

  useEffect(() => {
    if (editingQueue || hasHeldQueue) setExpanded(true);
  }, [editingQueue, hasHeldQueue]);

  useEffect(() => {
    if (!expanded || !editingQueue) return;
    const editor = panelsRef.current?.querySelector<HTMLTextAreaElement>("textarea");
    if (editor && document.activeElement !== editor) {
      editor.focus();
    }
  }, [expanded, editingQueue]);

  const elapsed = useElapsedLabel(thread.active_run?.started_at, isLive);

  // Zero-state contract: reserve zero height when idle with no steps, no queued items, no goal, and no live mission.
  const shouldRender = hasSteps || hasQueued || liveBots.length > 0 || hasThreadGoal || (hasActiveRun && hasGoal);
  if (!shouldRender) return null;

  const doneCount = planData.steps.filter((step) => todoStateOf(step) === "completed").length;
  const heading = goalSummaryOf(
    goalObjective ?? thread.goal?.objective,
    planData.plan?.title,
    planData.steps,
    thread.title,
  );
  const canPauseGoal = thread.goal != null && engine?.capabilities.goal_control === true;
  const goalPaused = thread.goal?.status === "paused";

  const sendGoalCommand = (prompt: string) => {
    if (togglingGoal || serviceDown) return;
    setTogglingGoal(true);
    const work = thread.active_run ? api.enqueue(thread.id, prompt, []) : api.startRun(thread.id, prompt);
    void work
      .then(
        () => void refreshThread(thread.id),
        (failure: unknown) => pushToast(`Couldn't change the goal. ${toFailure(failure).message}`),
      )
      .finally(() => setTogglingGoal(false));
  };

  const toggleGoalPause = () => sendGoalCommand(goalPaused ? "/goal resume" : "/goal pause");
  const clearGoal = () => sendGoalCommand("/goal clear");

  const stopDisabled = liveBots.length > 0 ? pendingStopBots || serviceDown : stoppingRun || serviceDown;

  const handleStop = () => {
    if (stopDisabled) return;
    if (liveBots.length > 0 && onStopBots) {
      onStopBots();
      return;
    }
    if (hasActiveRun && onStopRun) {
      void onStopRun();
    }
  };

  const nonActiveGoalStatus =
    hasThreadGoal && thread.goal?.status && thread.goal.status !== "active"
      ? formatGoalStatus(thread.goal.status)
      : null;

  const subParts: ReactNode[] = [];
  if (nonActiveGoalStatus) {
    subParts.push(
      <span key="goal-status" className="studio-md-pill" data-goal-status={thread.goal!.status}>
        {nonActiveGoalStatus}
      </span>,
    );
  }
  if (hasSteps) {
    subParts.push(<span key="steps">{`${doneCount}/${planData.steps.length} done`}</span>);
  }
  if (liveBots.length === 1) {
    const bot = liveBots[0]!;
    subParts.push(
      <span key="bots">{bot.status_label ? `${bot.bot_name} · ${bot.status_label}` : `${bot.bot_name} active`}</span>,
    );
  } else if (liveBots.length > 1) {
    subParts.push(<span key="bots">{`${liveBots.length} bots active`}</span>);
  }
  if (queued.length > 0) {
    subParts.push(
      <span key="queued" className="studio-md-pill">
        {`${queued.length} queued`}
      </span>,
    );
  }
  if (elapsed) {
    subParts.push(<span key="elapsed">{elapsed}</span>);
  }
  if (subParts.length === 0 && isLive) {
    subParts.push(<span key="running">Running</span>);
  }

  return (
    <section
      className={expanded ? "studio-mission-dock is-expanded" : "studio-mission-dock"}
      data-mission-dock={expanded ? "expanded" : "collapsed"}
      aria-label="Mission dock"
    >
      <div className="studio-md-head">
        <div className="studio-md-left">
          <span className={isLive ? "studio-md-icon" : "studio-md-icon is-idle"} aria-hidden="true">
            {isLive ? <Loader2 size={14} className="spin" aria-hidden /> : <ListTodo size={14} aria-hidden />}
          </span>
          <div className="studio-md-copy">
            <div className="studio-md-goal" title={heading}>
              {heading}
            </div>
            {subParts.length > 0 ? (
              <div className="studio-md-sub">
                {subParts.map((part, index) => (
                  <span key={index} style={{ display: "contents" }}>
                    {index > 0 ? <span aria-hidden="true">·</span> : null}
                    {part}
                  </span>
                ))}
              </div>
            ) : null}
          </div>
        </div>
        <div className="studio-md-actions">
          {hasDetails ? (
            <button
              type="button"
              className={expanded ? "studio-md-btn is-active" : "studio-md-btn"}
              aria-label={expanded ? "Hide mission details" : "Show mission details"}
              aria-expanded={expanded}
              aria-controls={detailsId}
              onClick={() => setExpanded((open) => !open)}
            >
              <span>Details</span>
              {expanded ? <ChevronUp size={13} aria-hidden /> : <ChevronDown size={13} aria-hidden />}
            </button>
          ) : null}
          {canPauseGoal ? (
            <button
              type="button"
              className="studio-md-btn"
              aria-label={goalPaused ? "Resume goal" : "Pause goal"}
              disabled={serviceDown || togglingGoal}
              onClick={toggleGoalPause}
            >
              {goalPaused ? "Resume" : "Pause"}
            </button>
          ) : null}
          {hasThreadGoal && !hasDetails ? (
            <button
              type="button"
              className="studio-md-btn"
              aria-label="Clear goal"
              disabled={serviceDown || togglingGoal}
              onClick={clearGoal}
            >
              Clear
            </button>
          ) : null}
          {isLive && (onStopRun || (liveBots.length > 0 && onStopBots)) ? (
            <button
              type="button"
              className="studio-md-btn is-stop"
              aria-label={liveBots.length > 0 ? "Stop active bots" : "Stop active run"}
              disabled={stopDisabled}
              onClick={handleStop}
            >
              Stop
            </button>
          ) : null}
        </div>
      </div>
      {hasDetails ? (
        <div id={detailsId} ref={panelsRef} className="studio-md-panels" hidden={!expanded}>
          {hasSteps ? (
            <div data-dock-section="todos">
              <ChiefPlanDockView threadId={thread.id} {...planData} embedded defaultExpanded />
            </div>
          ) : null}
          {hasQueued && queuedContent ? <div data-dock-section="queued">{queuedContent}</div> : null}
          {hasThreadGoal ? (
            <div className="studio-md-goal-foot" data-dock-section="goal-actions">
              <button
                type="button"
                className="studio-md-btn"
                aria-label="Clear goal"
                disabled={serviceDown || togglingGoal}
                onClick={clearGoal}
              >
                Clear goal
              </button>
            </div>
          ) : null}
        </div>
      ) : null}
    </section>
  );
}
