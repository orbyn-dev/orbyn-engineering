import type { UsageReport, UsageRequestPage } from "../../api/types";
import { usageTotals, type UsageDays, type UsageMetric } from "./usageModel";
import { formatClock, formatHit, formatWindow, readRequestPage, requestEvidence, formatCount } from "./usageReadings";
import { ReadingTag, type ReadingTone } from "./UsageParts";
import { UsageCoverage } from "./UsageCoverage";

function LayerRow({
  layer,
  value,
  tone,
  evidence,
  note,
}: {
  layer: string;
  value: string;
  tone: ReadingTone;
  evidence: string;
  note?: string;
}) {
  return (
    <tr>
      <td><b>{layer}</b></td>
      <td>{value}</td>
      <td>
        <ReadingTag tone={tone}>{evidence}</ReadingTag>
        <small>{note}</small>
      </td>
    </tr>
  );
}

function ReadingCard({ label, value, note }: { label: string; value: string; note: string }) {
  return (
    <div className="usage-reading-card">
      <small>{label}</small>
      <b>{value}</b>
      <span>{note}</span>
    </div>
  );
}

/**
 * Tokens overview (usage-overview, usage-overview-narrow): measured tokens from request-level
 * evidence with cache reads, reasoning and unknown splits shown honestly, separate from cost,
 * limits, account billing and the composer context meter.
 */
export function UsageTokensOverview({
  report,
  requests,
  days,
  only,
  now,
  nameOf,
  onTab,
}: {
  report: UsageReport;
  requests: UsageRequestPage | null;
  days: UsageDays;
  only: string | null;
  now: number;
  nameOf(engine: string): string;
  onTab(tab: UsageMetric): void;
}) {
  const engines = report.engines.filter((engine) => engine.status !== "no_history" && (!only || engine.engine === only));
  const models = engines.flatMap((engine) => engine.models);
  const totals = usageTotals(engines, days, new Date(now));
  const requestsReading = readRequestPage(requests);
  const requestPage = requestsReading.kind === "page" ? requestsReading.page : null;
  const malformed = requestsReading.kind === "malformed";
  const evidence = requestEvidence(requestPage, only);
  const rows = (requestPage?.requests ?? []).filter((row) => row.operation === "billable" && row.billable && (!only || row.harness === only));
  const unknownTokens = models.reduce((sum, model) => sum + (model.unknown_tokens ?? 0), 0);
  const reasoning = models.reduce((sum, model) => sum + (model.reasoning_tokens ?? 0), 0);
  const reasoningReported = models.some((model) => model.reasoning_tokens !== undefined && model.reasoning_tokens !== null);
  const answered = engines.filter((engine) => engine.status === "scanned").length;
  const hasRows = evidence.hasRequests;

  const unknownSuffix = (unknown: number) => (unknown > 0 ? ` · ${unknown} request${unknown === 1 ? "" : "s"} left this unknown` : "");
  const uncachedValue = hasRows ? evidence.uncached.value : totals.input;
  const cacheReadValue = hasRows ? evidence.cacheRead.value : totals.cached;
  const cacheWriteValue = hasRows ? evidence.cacheWrite.value : totals.cacheWrites;
  const inputTotal = hasRows
    ? evidence.prompt.value ?? (uncachedValue !== null ? uncachedValue + (cacheReadValue ?? 0) + (cacheWriteValue ?? 0) : null)
    : totals.input + totals.cached + totals.cacheWrites;
  const hit = (() => {
    if (hasRows) {
      const read = cacheReadValue;
      if (read === null) return null;
      const denominator = evidence.prompt.value ?? (uncachedValue !== null ? uncachedValue + read + (cacheWriteValue ?? 0) : null);
      return denominator !== null && denominator > 0 ? read / denominator : null;
    }
    const denominator = totals.input + totals.cached + totals.cacheWrites;
    return denominator > 0 ? totals.cached / denominator : null;
  })();
  const notes = [
    ...engines.flatMap((engine) => engine.coverage ?? []),
    ...(requestPage?.coverage ?? []),
  ].filter((note, at, all) => all.indexOf(note) === at);

  return (
    <div className="usage-reading">
      <div className="usage-summary-strip">
        <span>Scope <b>{only ? nameOf(only) : "All projects · all accounts"}</b></span>
        <span>Window <b>{formatWindow(days, now)}</b></span>
        <span>Last refresh <b>{formatClock(report.scanned_at)}</b></span>
        <span>Coverage <b>{answered} of {engines.length} sources</b></span>
      </div>
      <h2 className="usage-reading-h">Measured tokens</h2>
      <p className="usage-reading-sub">Measured from provider-reported request-level usage. This is not an estimate and it is never converted into spend.</p>
      <div className="usage-reading-grid">
        <ReadingCard
          label="Total tokens"
          value={formatCount(totals.tokens)}
          note={`Measured · ${hasRows ? `${rows.length} request${rows.length === 1 ? "" : "s"}` : "aggregate history"} · input + output${unknownTokens > 0 ? ` · includes ${formatCount(unknownTokens)} unknown-split` : ""}`}
        />
        <ReadingCard
          label="Input"
          value={inputTotal === null ? "Unknown" : formatCount(inputTotal)}
          note={`Uncached ${uncachedValue === null ? "Unavailable" : formatCount(uncachedValue)} · cache read ${cacheReadValue === null ? "Unavailable" : formatCount(cacheReadValue)}`}
        />
        <ReadingCard
          label="Output"
          value={formatCount(totals.output)}
          note={reasoningReported ? `Includes ${formatCount(reasoning)} reasoning tokens` : "Reasoning not reported by this provider"}
        />
        <ReadingCard
          label="Cache hit"
          value={formatHit(hit)}
          note="Cache reads ÷ (uncached input + cache reads + cache writes)"
        />
      </div>
      <table className="usage-table usage-data-table">
        <thead>
          <tr><th scope="col">Layer</th><th scope="col">Tokens</th><th scope="col">Evidence</th></tr>
        </thead>
        <tbody>
          <LayerRow
            layer="Input total"
            value={inputTotal === null ? "Unknown" : formatCount(inputTotal)}
            tone={inputTotal === null ? "unknown" : "measured"}
            evidence={inputTotal === null ? "Unknown" : "Measured"}
            note={hasRows ? "provider usage" : "aggregate history"}
          />
          <LayerRow
            layer="Uncached input"
            value={uncachedValue === null ? "Unknown" : formatCount(uncachedValue)}
            tone={uncachedValue === null ? "unknown" : "measured"}
            evidence={uncachedValue === null ? "Unknown" : "Measured"}
            note={uncachedValue === null ? "the provider gave a prompt total without a cache split" : `prompt tokens minus cache hits${unknownSuffix(evidence.uncached.unknown)}`}
          />
          <LayerRow
            layer="Cache read"
            value={cacheReadValue === null ? "Unavailable" : formatCount(cacheReadValue)}
            tone={cacheReadValue === null ? "unavailable" : "measured"}
            evidence={cacheReadValue === null ? "Unavailable" : "Measured"}
            note={cacheReadValue === null ? "not reported by this provider, not zero" : `explicit cache field${unknownSuffix(evidence.cacheRead.unknown)}`}
          />
          <LayerRow
            layer="Cache write"
            value={cacheWriteValue === null ? "Unavailable" : formatCount(cacheWriteValue)}
            tone={cacheWriteValue === null ? "unavailable" : "measured"}
            evidence={cacheWriteValue === null ? "Unavailable" : "Measured"}
            note={cacheWriteValue === null ? "not reported by this provider, not zero" : `explicit cache field${unknownSuffix(evidence.cacheWrite.unknown)}`}
          />
          <LayerRow
            layer="Output total"
            value={formatCount(totals.output)}
            tone="measured"
            evidence="Measured"
            note="completion tokens"
          />
          <LayerRow
            layer="Reasoning"
            value={reasoningReported ? formatCount(reasoning) : "Unavailable"}
            tone={reasoningReported ? "measured" : "unavailable"}
            evidence={reasoningReported ? "Measured" : "Unavailable"}
            note={reasoningReported ? "Included in output; do not add again" : "not reported separately by this provider"}
          />
          <LayerRow
            layer="Total"
            value={formatCount(totals.tokens)}
            tone="measured"
            evidence="Measured"
            note={unknownTokens > 0 ? `${formatCount(unknownTokens)} tokens have an unknown split; input + output + unknown.` : "Input + output. A repeated final frame did not increase the total."}
          />
        </tbody>
      </table>
      {malformed ? (
        <div className="usage-callout usage-callout-warn" role="alert">
          <b>Request-level usage could not be read</b>
          <p>
            The service answered with an unexpected shape for request-level usage, so per-request evidence is unavailable. The figures below come from the report and nothing is treated as zero. Reopen the page to try the read again.
          </p>
        </div>
      ) : !hasRows && requests !== null ? (
        <p className="usage-reading-sub">Request-level rows are not available for this scope; the figures come from aggregated history. Request detail is recorded on the computer that made each request.</p>
      ) : null}
      <div className="usage-callout">
        <b>Unknown is not zero</b>
        <p>Cache write is absent from this provider’s usage, so it reads Unavailable rather than 0. A request with no usage at all stays Unknown. A reported zero charge would be a real measured zero, not missing data.</p>
      </div>
      <div className="usage-callout">
        <b>Four readings stay separate</b>
        <p>Session tokens and estimated cost are here. Limits are quota remaining and reset time. Account billing is the provider’s own statement over its own window. The composer meter is current context occupancy. None is derived from another.</p>
        <div className="usage-reading-controls">
          <button type="button" className="usage-tab-link" onClick={() => onTab("cost")}>Cost</button>
          <button type="button" className="usage-tab-link" onClick={() => onTab("limits")}>Limits</button>
          <button type="button" className="usage-tab-link" onClick={() => onTab("billing")}>Account billing</button>
          <button type="button" className="usage-tab-link" onClick={() => onTab("session")}>Session breakdown</button>
          <button type="button" className="usage-tab-link" onClick={() => document.getElementById("usage-accounts")?.scrollIntoView?.({ behavior: "smooth", block: "start" })}>Accounts</button>
          <button type="button" className="usage-tab-link" onClick={() => document.getElementById("usage-agents")?.scrollIntoView?.({ behavior: "smooth", block: "start" })}>By agent</button>
        </div>
      </div>
      {notes.length > 0 ? (
        <div className="usage-callout usage-callout-warn" role="note">
          <b>Coverage notes</b>
          <ul className="usage-key-list">
            {notes.map((note) => <li key={note}>{note}</li>)}
          </ul>
        </div>
      ) : null}
      <UsageCoverage report={report} requests={requestPage} only={only} nameOf={nameOf} />
    </div>
  );
}