import { useState } from "react";
import type { UsageSessionPage, UsageSessionRow } from "../../api/types";
import { ErrorState } from "../../product/ui/states";
import type { ApiFailure } from "./api";
import { formatClock, formatCount, formatHit, formatWindow, readSessionPage } from "./usageReadings";
import type { UsageDays, UsageMetric } from "./usageModel";

function ReadingCard({ label, value, note }: { label: string; value: string; note: string }) {
  return (
    <div className="usage-reading-card">
      <small>{label}</small>
      <b>{value}</b>
      <span>{note}</span>
    </div>
  );
}

const turnsText = (row: UsageSessionRow): string => (row.unknown || row.turns === null || row.steps === null ? "Unknown" : `${row.turns} · ${row.steps}`);

const tokenText = (row: UsageSessionRow): string => (row.cumulative_tokens === null ? "Unknown" : formatCount(row.cumulative_tokens));

const cacheText = (row: UsageSessionRow): string => {
  if (row.unknown) return "Unknown";
  if (row.measured_zero || row.cache_hit === null) return "—";
  return formatHit(row.cache_hit);
};

const speedText = (row: UsageSessionRow): string => {
  if (row.unknown) return "Unknown";
  if (row.measured_zero || row.speed_tokens_per_second === null) return "—";
  const speed = row.speed_tokens_per_second;
  return speed >= 10 ? `~${Math.round(speed)} tok/s` : `${speed.toFixed(1)} tok/s`;
};

const contextText = (row: UsageSessionRow): string => {
  if (row.unknown) return "Unknown";
  if (row.measured_zero || row.context_percent === null) return "—";
  return `${Math.round(row.context_percent)}%`;
};

/**
 * Session usage (usage-session): per-agent and per-session readings with context occupancy
 * separated from cumulative usage. Unknown and measured zero stay distinct; Crew usage is never
 * double-billed. Session cumulative usage is not the cost of one attempt.
 */
export function UsageSessions({
  page,
  pending,
  error,
  days,
  only,
  now,
  nameOf,
  local,
  onTab,
  onRetry,
}: {
  page: UsageSessionPage | null;
  pending: boolean;
  error: ApiFailure | null;
  days: UsageDays;
  only: string | null;
  now: number;
  nameOf(engine: string): string;
  local: boolean;
  onTab(tab: UsageMetric): void;
  onRetry(): void;
}) {
  const [chosen, setChosen] = useState<string | null>(null);
  if (!local) {
    return (
      <div className="usage-reading">
        <div className="usage-callout">
          <b>Session usage is local</b>
          <p>Request-level usage is recorded on the computer that made each request. A peer's history has no request rows to break down by session; switch the environment to This computer to read its sessions.</p>
        </div>
      </div>
    );
  }
  if (!page && pending) {
    return (
      <div className="usage-reading">
        <p className="usage-reading-sub" role="status">
          Reading session usage…
        </p>
      </div>
    );
  }
  if (!page && error) {
    return (
      <div className="usage-reading">
        <ErrorState title="Couldn't load sessions" failure={error} onRetry={onRetry} />
      </div>
    );
  }
  if (!page) return null;

  const reading = readSessionPage(page);
  if (!reading) {
    return (
      <div className="usage-reading">
        <div className="usage-callout usage-callout-warn" role="alert">
          <b>Session usage could not be read</b>
          <p>The service answered with an unexpected shape for per-session usage. Nothing is shown as zero; reopen the page to try the read again.</p>
        </div>
      </div>
    );
  }
  const rows = reading.sessions.filter((row) => !only || row.engine.split(", ").includes(only));
  const selected = rows.find((row) => row.thread_id === chosen) ?? rows[0] ?? null;
  const selectedTurns = selected && selected.turns !== null ? selected.turns : null;
  const contextValue = selected
    ? selected.unknown
      ? "Unknown"
      : selected.measured_zero
        ? "—"
        : selected.context_percent === null
          ? "Unknown"
          : `${Math.round(selected.context_percent)}%`
    : "—";
  const contextNote = selected
    ? selected.unknown
      ? "The provider reported no usage, so no context reading is claimed."
      : selected.context_used_tokens !== null && selected.context_window_tokens !== null
        ? `${formatCount(selected.context_used_tokens)} of ${formatCount(selected.context_window_tokens)} tokens in the current prompt and conversation. Current, not cumulative.`
        : "No current context reading for this session."
    : "Select a session to read its current context.";
  const cumulativeValue = selected ? (selected.unknown ? "Unknown" : tokenText(selected)) : "—";
  const cumulativeNote = selected
    ? selected.unknown
      ? "The thread has runs but the provider reported no usage. Unknown is not zero."
      : selected.measured_zero
        ? "No call has run in this session yet: a measured zero, not missing data."
        : "Tokens across every model call in this session, including cache reads and output."
    : "Select a session to read its cumulative usage.";
  const showEmpty = rows.length === 0;

  return (
    <div className="usage-reading">
      <div className="usage-summary-strip">
        <span>
          Session <b>{selected ? selected.title : "None"}</b>
          {selected?.bot ? ` · ${selected.bot}` : ""}
        </span>
        <span>Scope <b>This session</b></span>
        <span>Window <b>{formatWindow(days, now)}</b></span>
        <span>Last refresh <b>{selected ? formatClock(selected.last_at) : "—"}</b></span>
      </div>
      <div className="usage-reading-grid">
        <ReadingCard label="Context occupancy · current" value={contextValue} note={contextNote} />
        <ReadingCard label="Cumulative usage · session" value={cumulativeValue} note={cumulativeNote} />
      </div>
      <p className="usage-reading-sub">
        The same session has two readings. Context occupancy is what the next request carries. Cumulative usage is every request so far. Neither is spending and neither predicts a subscription allowance.
      </p>
      {only ? (
        <p className="usage-reading-sub">
          Provider filter shows sessions with {nameOf(only)} in this window; a session's token totals cover the whole session.
        </p>
      ) : null}
      {error ? (
        <div className="usage-callout usage-callout-warn" role="alert">
          <b>Some session readings couldn't refresh</b>
          <p>
            Showing the last good session rows. {error.message}{" "}
            <button type="button" className="usage-tab-link" onClick={onRetry}>
              Retry
            </button>
          </p>
        </div>
      ) : null}
      {showEmpty ? (
        <div className="usage-callout">
          <b>No session has request-level usage yet</b>
          <p>
            Sessions appear once a request records usage. A session with runs and no reported usage reads Unknown; a session that has not started is a measured zero in the composer.
          </p>
        </div>
      ) : (
        <div className="usage-session-scroll">
          <table className="usage-data-table usage-session-table">
            <thead>
              <tr>
                <th scope="col">Agent</th>
                <th scope="col">Session</th>
                <th scope="col">Turns · steps</th>
                <th scope="col">Cumulative tokens</th>
                <th scope="col">Cache hit</th>
                <th scope="col">Speed</th>
                <th scope="col">Context</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((row) => {
                const current = selected?.thread_id === row.thread_id;
                const label = row.bot ?? row.title;
                return (
                  <tr key={row.thread_id} data-selected={current || undefined}>
                    <td>
                      <button
                        type="button"
                        className="usage-session-agent"
                        aria-pressed={current}
                        onClick={() => setChosen(row.thread_id)}
                      >
                        <b>{label}</b>
                      </button>
                    </td>
                    <td>
                      {row.title}
                      <small>
                        {row.measured_zero
                          ? "not started"
                          : row.unknown
                            ? "provider reported no usage"
                            : `${row.turns ?? 0} turn${row.turns === 1 ? "" : "s"}`}
                      </small>
                    </td>
                    <td>{turnsText(row)}</td>
                    <td>{tokenText(row)}</td>
                    <td>{cacheText(row)}</td>
                    <td>{speedText(row)}</td>
                    <td>{contextText(row)}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {selected && selected.unknown ? (
        <div className="usage-callout warn">
          <b>Unknown is not zero</b>
          <p>
            {selected.title} has runs but no provider-reported usage, so every reading stays Unknown. A thread with no runs would read 0 turns and 0 tokens instead.
          </p>
        </div>
      ) : null}
      <div className="usage-callout usage-callout-warn">
        <b>Do not add these rows</b>
        <p>
          A parent session may already include work counted under a worker session. Crew totals count each request once by request ID. Where overlap is unspecified it stays Unreconciled and is shown as a note, not a made-up sum. A parent total that explicitly includes a worker's usage shows it once.
        </p>
      </div>
      <div className="usage-callout">
        <b>Definitions</b>
        <ul className="usage-key-list">
          <li>Cache hit: cache reads ÷ (uncached input + cache reads + cache writes).</li>
          <li>Speed: timed output tokens ÷ the time between a run's first and last cumulative snapshot (not provider-reported decode time); single-frame calls show —.</li>
          <li>Turns and steps: distinct turns with billable rows and effective billable requests (one per completed model call), not tool calls or user messages.</li>
          <li>Context: current occupancy, separate from cumulative usage; an absent reading stays Unknown.</li>
          <li>Unknown is not zero: a provider that reported no usage reads Unknown; a session that has not started is a measured zero.</li>
        </ul>
      </div>
      {reading.coverage.length > 0 ? (
        <div className="usage-callout usage-callout-warn" role="note">
          <b>Coverage notes</b>
          <ul className="usage-key-list">
            {reading.coverage.map((note) => (
              <li key={note}>{note}</li>
            ))}
          </ul>
        </div>
      ) : null}
      <div className="usage-reading-controls">
        <button type="button" className="usage-tab-link" onClick={() => onTab("tokens")}>
          Usage overview
        </button>
        <button type="button" className="usage-tab-link" onClick={() => onTab("cost")}>
          Cost
        </button>
      </div>
      <p className="usage-reading-sub">
        {selectedTurns !== null
          ? `Reading the session selected above; ${rows.length} session${rows.length === 1 ? "" : "s"} with request-level usage in this window.`
          : `${rows.length} session${rows.length === 1 ? "" : "s"} in this window.`}
      </p>
    </div>
  );
}
