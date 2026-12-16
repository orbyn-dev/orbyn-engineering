import type { SessionWorker } from "../../../../generated/SessionWorker";
import { routeHref } from "../../../../product/state/route";
import { formatCount, formatElapsedMs, toCount } from "../session/sessionFormat";
import "../todos/todos.css";

/**
 * Statistics for the selected worker session only. Parent totals are never shown as a child's cost;
 * readings the session view does not report stay Unknown rather than being guessed.
 */
export function WorkerStats({
  botName,
  worker,
  fallbackContextPercent,
  turns,
}: {
  botName: string;
  worker: SessionWorker | null;
  fallbackContextPercent?: number | null;
  /** Distinct runs recorded in this worker's own transcript. */
  turns: number;
}) {
  const rawContext = typeof worker?.context_percent === "number" ? worker.context_percent : fallbackContextPercent ?? null;
  const context = typeof rawContext === "number" && Number.isFinite(rawContext) ? Math.min(100, Math.max(0, Math.round(rawContext))) : null;
  const tokens = toCount(worker?.cumulative_tokens ?? null);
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
      <span title="Distinct runs recorded in this worker's own transcript.">
        <b>{turns}</b> {turns === 1 ? "turn" : "turns"}
      </span>
      <span title="Current context occupancy for this worker session.">
        {context === null ? "Context occupancy Unknown" : "Context occupancy " + context + "%"}
      </span>
      <span title="This worker session's cumulative tokens, never one attempt's cost or the parent's total.">
        {tokens === null ? "Cumulative usage Unknown" : "Cumulative " + formatCount(tokens) + " tokens"}
      </span>
      {verified !== null ? (
        <span title="A recorded check or review pass for the current candidate; the worker's own brief never verifies itself.">
          {verified ? "Verified for " + (candidate ? candidate.slice(0, 7) : "current candidate") : "Not verified"}
        </span>
      ) : null}
      <span className="crew-stat-note" title="The session view does not report completed steps, cache hit or tokens per second yet.">
        {elapsed ? "Elapsed " + elapsed : "Elapsed Unknown"} · Steps, cache hit, tok/s: Unknown
      </span>
      <a href={routeHref({ name: "usage" })}>Usage</a>
    </div>
  );
}
