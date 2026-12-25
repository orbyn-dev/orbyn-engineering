import type { SessionWorker } from "../../../../generated/SessionWorker";
import { routeHref } from "../../../../product/state/route";
import { formatCount, formatElapsedMs, toCount } from "../session/sessionFormat";
import { sessionCacheHitLabel, sessionSpeedLabel, sessionStatsOf } from "../session/progress/sessionProgress";
import "../todos/todos.css";

/**
 * Statistics for the selected worker session only. Parent totals are never shown as a child's cost;
 * omit missing readings and keep measured zeros.
 */
export function WorkerStats({
  botName,
  worker,
  turns: transcriptTurns,
}: {
  botName: string;
  worker: SessionWorker | null;
  /** Distinct runs recorded in this worker's own transcript. */
  turns: number;
}) {
  // A missing cumulative total can coexist with measured worker counts and rates.
  const stats = sessionStatsOf(worker?.stats);
  const turns = stats?.turns ?? null;
  const steps = stats?.steps_completed ?? null;
  const cache = stats?.cache_hit_percent ?? null;
  const speed = stats?.tokens_per_second ?? null;
  const tokens = toCount(worker?.cumulative_tokens);
  const attemptNumber = worker?.attempt_number ?? null;
  const elapsedSecs = toCount(worker?.elapsed_secs ?? null);
  const elapsed = elapsedSecs !== null ? formatElapsedMs(elapsedSecs * 1000) : null;
  const verified = worker?.verified_result ?? null;
  const candidate = worker?.candidate_revision?.trim() || null;
  return (
    <div className="crew-pane-stats" aria-label={botName + " session statistics"}>
      {attemptNumber !== null ? (
        <span title="Which attempt of its shared task this worker is on.">
          Attempt <b>{attemptNumber}</b>
        </span>
      ) : null}
      {!stats && transcriptTurns > 0 && <span><b>{transcriptTurns}</b> {transcriptTurns === 1 ? "run" : "runs"}</span>}
      {turns !== null && <span><b>{turns}</b> {turns === 1 ? "turn" : "turns"}</span>}
      {steps !== null && <span>{formatCount(steps)} {steps === 1 ? "step" : "steps"}</span>}
      {tokens !== null && <span>Cumulative {formatCount(tokens)} tokens</span>}
      {cache !== null && <span>{sessionCacheHitLabel(cache)} cache hit</span>}
      {speed !== null && <span>{sessionSpeedLabel(speed)}</span>}
      {verified !== null ? (
        <span title="A recorded check or review pass for the current candidate; the worker's own brief never verifies itself.">
          {verified ? "Verified for " + (candidate ? candidate.slice(0, 7) : "current candidate") : "Not verified"}
        </span>
      ) : null}
      {elapsed && <span className="crew-stat-note">Elapsed {elapsed}</span>}
      <a href={routeHref({ name: "usage" })}>Usage</a>
    </div>
  );
}
