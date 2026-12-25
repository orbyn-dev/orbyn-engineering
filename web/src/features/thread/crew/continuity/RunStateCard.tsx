import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import type { CrewStopCode } from "../../../../generated/CrewStopCode";
import { Button } from "../../../../ui/controls";
import { formatCount, shortClock } from "../session/sessionFormat";
import { currentStepOf, policyView } from "../../../crew";
import "./continuity.css";

/** Worker fields read structurally from SessionWorker. */
export interface WorkerRunRead {
  bot_id?: string;
  bot_name?: string;
  worker_thread_id?: string | null;
  task_id?: string | null;
  attempt_id?: string | null;
  group?: string;
  status_label?: string;
  turns_used?: number | null;
  stop_code?: CrewStopCode | null;
  policy?: CrewPolicyRead | null;
  plan?: readonly { text: string; status?: string | null }[];
  progress?: { summary?: string | null; at?: string | null } | null;
  context_percent?: number | null;
  cumulative_tokens?: bigint | number | null;
  last_activity_at?: string | null;
  last_known_at?: string | null;
}

function durableOf(worker: WorkerRunRead): string {
  const summary = worker.progress?.summary?.trim();
  if (!summary) return "Unknown";
  const at = shortClock(worker.progress?.at);
  return at ? `${summary} · recorded ${at}` : summary;
}

export function formatWorkerTokens(raw: bigint | number | null | undefined): string {
  if (raw === null || raw === undefined) return "Unknown";
  const value = typeof raw === "bigint" ? Number(raw) : raw;
  if (!Number.isFinite(value) || value < 0) return "Unknown";
  return `${formatCount(value)} tokens`;
}

export function formatContextPercent(pct: number | null | undefined): string {
  return typeof pct === "number" && Number.isFinite(pct) ? `${Math.min(100, Math.max(0, Math.round(pct)))}%` : "Unknown";
}

function tokensOf(worker: WorkerRunRead): string {
  return formatWorkerTokens(worker.cumulative_tokens);
}

function contextOf(worker: WorkerRunRead): string {
  return formatContextPercent(worker.context_percent);
}

function activityOf(worker: WorkerRunRead): string {
  return shortClock(worker.last_activity_at ?? worker.last_known_at) ?? "Unknown";
}

/**
 * Continuous run-state card shown for a long-running live worker.
 * Derived view of policy + worker fields; never a Verify claim and never a fabricated cause.
 */
export function RunStateCard({
  policy,
  workers = [],
  goalState,
  onStop,
  canStop,
  stopPending,
  onReviewChanges,
  live = true,
}: {
  policy?: CrewPolicyRead | null;
  workers?: readonly WorkerRunRead[];
  goalState?: string | null;
  onContinue?: (worker: WorkerRunRead) => void;
  onStop?: (worker: WorkerRunRead) => void;
  canStop?: (worker: WorkerRunRead) => boolean;
  stopPending?: (worker: WorkerRunRead) => boolean;
  onReviewChanges?: () => void;
  /** False when no delegated bot is live; a running worker row alone must not show the Running card. */
  live?: boolean;
}) {
  const pv = policyView(policy);
  const goalClosed = goalState === "paused" || goalState === "stopped";
  const showRunState = !goalClosed;
  const runningWorker = workers.find((worker) => worker.group === "running" || /^(Running|Working)/i.test(worker.status_label ?? "")) ?? null;
  const runningTurns = runningWorker?.turns_used ?? null;
  const running = live && pv.tone === "continuous" && showRunState && runningWorker !== null && typeof runningTurns === "number" && runningTurns > 20;
  if (!running || !runningWorker) return null;
  const stop = (!canStop || canStop(runningWorker)) ? onStop : undefined;
  return (
    <div className="cng-runstate">
      <section
        className="cng-limit cng-running"
        role="status"
        aria-label="Continuous run running"
        data-run-state="running-continuous"
        data-execution-policy="continuous"
      >
        <div className="cng-chips">
          <span className="cng-chip cng-chip-policy">Running · Continuous</span>
          <span className="cng-chip">No turn limit</span>
          {stop && <span className="cng-chip cng-chip-stop">Stop always available</span>}
        </div>
        <p className="cng-lead">
          {runningWorker.bot_name?.trim() || "Builder"} is running continuously and making progress.
        </p>
        <dl className="cng-grid">
          <div><dt>Current step</dt><dd>{currentStepOf(runningWorker.plan)}</dd></div>
          <div><dt>Last durable progress</dt><dd>{durableOf(runningWorker)}</dd></div>
          <div><dt>Turns</dt><dd>{runningTurns}</dd></div>
          <div><dt>Cumulative usage</dt><dd>{tokensOf(runningWorker)}<small>worker session · never parent total</small></dd></div>
          <div><dt>Context</dt><dd>{contextOf(runningWorker)}</dd></div>
          <div><dt>Last activity</dt><dd>{activityOf(runningWorker)}</dd></div>
        </dl>
        <p className="cng-note">Running. Stop ends the active run and keeps recorded changes, checks and receipts.</p>
        <div className="cng-actions">
          {stop ? (
            <Button small tone="secondary" busy={Boolean(stopPending?.(runningWorker))} disabled={Boolean(stopPending?.(runningWorker))} onClick={() => stop(runningWorker)}>
              {stopPending?.(runningWorker) ? "Stopping…" : "Stop"}
            </Button>
          ) : null}
          {onReviewChanges ? (
            <button type="button" className="text-action" onClick={onReviewChanges}>Review changes</button>
          ) : null}
        </div>
      </section>
    </div>
  );
}
