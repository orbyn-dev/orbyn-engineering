import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import type { CrewStopCode } from "../../../../generated/CrewStopCode";
import { Button, LinkButton } from "../../../../ui/controls";
import { formatCount, shortClock } from "../session/sessionFormat";
import {
  continueCopy,
  currentStepOf,
  policyView,
  runLimitView,
  stopLabelOf,
  turnWindowView,
} from "../../../crew";
import "./continuity.css";

/** P0 B worker fields read structurally until the generated SessionWorker carries them. */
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

function tokensOf(worker: WorkerRunRead): string {
  const raw = worker.cumulative_tokens;
  if (raw === null || raw === undefined) return "Unknown";
  let value: number;
  try { value = typeof raw === "bigint" ? Number(raw) : raw; } catch { return "Unknown"; }
  if (!Number.isFinite(value) || value < 0) return "Unknown";
  return `${formatCount(value)} tokens`;
}

function contextOf(worker: WorkerRunRead): string {
  const pct = worker.context_percent;
  return typeof pct === "number" && Number.isFinite(pct) ? `${Math.min(100, Math.max(0, Math.round(pct)))}%` : "Unknown";
}

function activityOf(worker: WorkerRunRead): string {
  return shortClock(worker.last_activity_at ?? worker.last_known_at) ?? "Unknown";
}

/**
 * Pass 642 run-state card: the Finite fallback alert and/or the worker paused at the turn budget.
 * Derived view of policy + worker fields; never a Verify claim and never a fabricated cause.
 */
export function RunStateCard({
  policy,
  workers = [],
  goalState,
  onContinue,
  onStop,
  canStop,
  stopPending,
  onReviewChanges,
  live = true,
}: {
  policy?: CrewPolicyRead | null;
  workers?: readonly WorkerRunRead[];
  /** Thread/goal state; only an active goal gets the goal-stays-Active copy, and a closed goal owns the thread. */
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
  const pausedWorker = workers.find((worker) => {
    const stop = stopLabelOf(worker.stop_code, { statusLabel: worker.status_label });
    // The live turn_budget_hit marker can appear on a still-running row before it pauses;
    // show the paused card only once the worker is actually paused/stopped.
    const stillRunning = worker.group === "running" || /^Running/i.test(worker.status_label ?? "");
    return stop.label === "Stopped · turn budget" && !stillRunning;
  });
  // Only an explicitly active goal gets the goal-stays-Active copy; non-goal Team threads still show
  // their worker's paused-at-budget or running-Continuous state without that claim.
  const goalActive = goalState === "active";
  const goalClosed = goalState === "paused" || goalState === "stopped";
  const showRunState = !goalClosed;
  const paused = pausedWorker && showRunState ? pausedWorker : null;
  const budget = paused?.policy?.turn_budget ?? pv.turnBudget;
  const fallback = pv.fallback;
  const limit = paused && budget !== null ? runLimitView({
    targetName: paused.bot_name ?? "Builder",
    turnBudget: budget,
    turnsUsed: paused.turns_used ?? null,
    fallback,
    savedVersion: pv.savedVersion,
    goalActive,
  }) : null;
  const runningWorker = workers.find((worker) => worker.group === "running" || /^(Running|Working)/i.test(worker.status_label ?? "")) ?? null;
  const runningBudget = runningWorker ? (runningWorker.policy?.turn_budget ?? pv.turnBudget) : null;
  const runningTurns = runningWorker?.turns_used ?? null;
  // The Running · Continuous copy says the run is past the finite window: require known effective turns
  // beyond the known window (24 > 20), and at least one live bot; turns 3 or unknown must not claim it.
  const pastWindow = typeof runningTurns === "number" && runningBudget !== null && runningTurns > runningBudget;
  const running = live && !pv.fallback && pv.tone === "continuous" && showRunState && !paused && runningWorker !== null && pastWindow;
  // Nothing to show (no policy fallback, no known-budget pause, no running Continuous card): omit cleanly.
  if (!pv.fallback && !limit && !running) return null;
  const displayed = paused ?? runningWorker;
  const stop = displayed && (!canStop || canStop(displayed)) ? onStop : undefined;
  const workerPolicy = paused?.policy ?? policy;
  const workerPv = policyView(workerPolicy);
  const target = paused?.bot_name?.trim() || "Builder";
  // Direct Continue resumes the same eligible session; a worker without a worker session (or a settled/retired one) is not eligible.
  const eligible = Boolean(paused?.worker_thread_id && paused.group !== "settled");
  const turns = turnWindowView({ turnsUsed: paused?.turns_used ?? null, turnBudget: budget });
  return (
    <div className="cng-runstate">
      {pv.fallback && pv.fallbackAlert ? (
        <div
          className="cng-fallback"
          role="alert"
          data-policy-fallback="finite"
          data-saved-policy-version={pv.savedVersion ?? undefined}
        >
          <strong>{pv.fallbackAlert.title}</strong>
          <p>{pv.fallbackAlert.body}</p>
          <LinkButton small tone="secondary" href={pv.fallbackAlert.updatesHref}>{pv.fallbackAlert.updatesLabel}</LinkButton>
          <p className="cng-fallback-kept">{pv.fallbackAlert.kept}</p>
        </div>
      ) : null}
      {running ? (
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
            {runningWorker?.bot_name?.trim() || "Builder"} is past the {runningBudget === null ? "finite" : `${runningBudget}-turn`} finite window and still making progress.
          </p>
          <dl className="cng-grid">
            <div><dt>Current step</dt><dd>{currentStepOf(runningWorker?.plan)}</dd></div>
            <div><dt>Last durable progress</dt><dd>{runningWorker ? durableOf(runningWorker) : "Unknown"}</dd></div>
            <div><dt>Turns</dt><dd>{runningTurns ?? "Unknown"}</dd></div>
            <div><dt>Cumulative usage</dt><dd>{runningWorker ? tokensOf(runningWorker) : "Unknown"}<small>worker session · never parent total</small></dd></div>
            <div><dt>Context</dt><dd>{runningWorker ? contextOf(runningWorker) : "Unknown"}</dd></div>
            <div><dt>Last activity</dt><dd>{runningWorker ? activityOf(runningWorker) : "Unknown"}</dd></div>
          </dl>
          <p className="cng-note">No stop reason is recorded while running. Stop ends the active run; recorded changes, checks and receipts are kept.</p>
          <div className="cng-actions">
            {stop && runningWorker ? (
              <Button small tone="secondary" busy={Boolean(stopPending?.(runningWorker))} disabled={Boolean(stopPending?.(runningWorker))} onClick={() => stop(runningWorker)}>
                {stopPending?.(runningWorker) ? "Stopping…" : "Stop"}
              </Button>
            ) : null}
            {onReviewChanges ? (
              <button type="button" className="text-action" onClick={onReviewChanges}>Review changes</button>
            ) : null}
          </div>
        </section>
      ) : null}
      {paused && limit ? (
        <section
          className="cng-limit"
          role="status"
          aria-label={fallback ? "Task paused at turn budget while running as Finite fallback" : "Task paused at turn budget"}
          data-run-state={fallback ? "turn-limit-paused-fallback" : "turn-limit-paused"}
          data-execution-policy={fallback ? "finite-fallback" : "finite"}
        >
          <div className="cng-chips">
            <span className="cng-chip cng-chip-paused">{limit.pauseChip}</span>
            <span className="cng-chip cng-chip-stop">{limit.stopChip}</span>
            <span className="cng-chip cng-chip-policy">{limit.policyChip}</span>
          </div>
          <p className="cng-lead">{limit.body}</p>
          <dl className="cng-grid">
            <div><dt>Current step</dt><dd>{currentStepOf(paused.plan)}</dd></div>
            <div><dt>Last durable progress</dt><dd>{durableOf(paused)}</dd></div>
            <div>
              <dt>Turns</dt>
              <dd>
                {turns.known ? turns.label.replace("Turns ", "") : "Unknown"}
                {turns.note ? <small>{turns.note}</small> : null}
              </dd>
            </div>
            <div>
              <dt>Cumulative usage</dt>
              <dd>{tokensOf(paused)}<small>worker session · never parent total</small></dd>
            </div>
            <div><dt>Context</dt><dd>{contextOf(paused)}</dd></div>
            <div><dt>Last activity</dt><dd>{activityOf(paused)}</dd></div>
          </dl>
          <p className="cng-note">{limit.noSilent}</p>
          <div className="cng-actions">
            {onContinue && eligible ? (
              <Button small tone="primary" onClick={() => onContinue(paused)}>{continueCopy(target, budget).label}</Button>
            ) : null}
            {stop ? (
              <Button small tone="secondary" busy={Boolean(stopPending?.(paused))} disabled={Boolean(stopPending?.(paused))} onClick={() => stop(paused)}>
                {stopPending?.(paused) ? "Stopping…" : "Stop"}
              </Button>
            ) : null}
            {onReviewChanges ? (
              <button type="button" className="text-action" onClick={onReviewChanges}>Review changes</button>
            ) : null}
          </div>
          {workerPv.chip !== pv.chip ? <p className="cng-worker-policy">Worker launch policy: {workerPv.chip}</p> : null}
        </section>
      ) : null}
    </div>
  );
}
