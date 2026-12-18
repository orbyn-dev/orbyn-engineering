import type { CrewPolicyRead } from "../../../../generated/CrewPolicyRead";
import type { CrewStopCode } from "../../../../generated/CrewStopCode";
import { formatCount, shortClock } from "../session/sessionFormat";
import { G4_STOP_COPY, PROJECTION_CHIP, policyView, stopLabelOf } from "./continuityCopy";
import { useLiveHumanStop } from "./liveStop";
import type { WorkerRunRead } from "./RunStateCard";

/** Pass 642 `crew-direct-stopped`: live human-stop label + reload caveat, policy/readings, no auto replacement. */
export function DirectStopNotice({
  threadId,
  botId,
  statusLabel,
  botState,
  stopCode,
  policy,
  worker,
  contextPercent,
}: {
  threadId: string;
  botId: string;
  statusLabel: string;
  /** BotSessionState: a live human observation only applies while the bot is stopped/retired, not running. */
  botState?: string | null;
  stopCode?: CrewStopCode | null;
  policy?: CrewPolicyRead | null;
  worker?: WorkerRunRead | null;
  contextPercent?: number | null;
}) {
  const live = useLiveHumanStop(threadId, botId);
  // The real P0 paused-at-budget label is "Stopped · turn budget": it is a paused run state, not a
  // stopped bot, so it must not render this notice even though it starts with Stopped.
  const turnBudgetLabel = statusLabel.trim() === "Stopped · turn budget";
  // A live observation only counts while the bot is actually stopped/retired/failed; a running,
  // waiting or paused-at-budget bot is not a stopped bot (a later automatic stop must not be human).
  const liveStopped = live && !turnBudgetLabel && (botState === "retired" || /^(Stopped|Failed|Retired)/.test(statusLabel));
  const label = stopLabelOf(stopCode ?? null, { statusLabel, liveHumanStop: liveStopped });
  // turn_budget is a paused-at-budget run state (RunStateCard/todos), not a stopped bot; only an
  // observed human stop, a non-budget closed stop code, or an exact legacy stop/fail label counts.
  const observed = liveStopped || (stopCode != null && stopCode !== "turn_budget") || (!turnBudgetLabel && /^Stopped|^Failed/.test(statusLabel));
  if (!observed) return null;
  const pv = policyView(policy);
  const closedHuman = label.code === "stopped_by_you";
  const caveat = closedHuman
    ? null
    : label.liveHumanStop
      ? "shown while live; after reload a bare Stopped is not distinguishable without a closed cause"
      : label.label === "Stopped"
        ? "after reload a bare Stopped is not distinguishable without a closed cause"
        : null;
  const humanCopy = label.liveHumanStop || label.label === "Stopped";
  const stopBody = humanCopy
    ? G4_STOP_COPY
    : `The run ended with ${label.label}; recorded changes, checks and receipts are kept.`;
  const pct = worker?.context_percent ?? contextPercent ?? null;
  const context = typeof pct === "number" && Number.isFinite(pct) ? `${Math.min(100, Math.max(0, Math.round(pct)))}%` : "Unknown";
  const rawTokens = worker?.cumulative_tokens ?? null;
  let tokens = "Unknown";
  if (rawTokens !== null) {
    const value = typeof rawTokens === "bigint" ? Number(rawTokens) : rawTokens;
    if (Number.isFinite(value) && value >= 0) tokens = `${formatCount(value)} tokens`;
  }
  const lastActivity = shortClock(worker?.last_activity_at) ?? "Unknown";
  const policyLine = pv.known
    ? pv.effective === "continuous"
      ? "Policy: Continuous, no turn limit"
      : pv.effective === "unknown" ? "Policy: Unknown" : pv.policyLine
    : "Policy: Unknown";
  const heading = label.tone === "danger" ? "Failed · Changes kept" : "Stopped · Changes kept";
  return (
    <section
      className="cng-stopnote"
      role="status"
      aria-label="Stopped bot"
      data-stop-label={label.code ?? (label.liveHumanStop ? "stopped_by_you" : "stopped")}
      data-stop-caveat={caveat ? "true" : "false"}
    >
      <strong>{heading}</strong>
      <p>
        <b>Stop label:</b> {label.label}
        {caveat ? <small> ({caveat})</small> : null}
      </p>
      <p>{stopBody}</p>
      <p>{policyLine} <small>({PROJECTION_CHIP})</small></p>
      <p className="cng-stopnote-readings">
        Last activity {lastActivity} · Context {context} · Cumulative usage {tokens}
      </p>
      <p className="cng-stopnote-muted">Worker-session readings; never parent or attempt totals. Replacement attempts are never used automatically.</p>
    </section>
  );
}
