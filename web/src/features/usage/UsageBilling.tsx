import type { UsageReport } from "../../api/types";
import { usageTotals, type UsageDays, type UsageMetric } from "./usageModel";
import { costByCurrency, formatClock, formatCost, formatWindow, formatCount, formatReadWindow } from "./usageReadings";
import { ReadingTag } from "./UsageParts";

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
 * Account statement reading (usage-billing): the provider's reported charges for the selected
 * window, kept separate from local estimates. Cursor's account read has its own window
 * (`billed_read`); a read that does not cover the selected window is partial and never shown
 * as a complete total or a complete zero. Organization reporting is optional, separately
 * authorized and not connected; no organization total, unmatched row or delayed row is claimed.
 */
export function UsageBilling({
  report,
  days,
  only,
  now,
  nameOf,
  onTab,
}: {
  report: UsageReport;
  days: UsageDays;
  only: string | null;
  now: number;
  nameOf(engine: string): string;
  onTab(tab: UsageMetric): void;
}) {
  const engines = report.engines.filter((engine) => engine.status !== "no_history" && (!only || engine.engine === only));
  const models = engines.flatMap((engine) => engine.models);
  const totals = usageTotals(engines, days, new Date(now));
  const currencies = costByCurrency(models);
  const primary = currencies.find((entry) => entry.estimated !== null || entry.reported !== null) ?? currencies[0];
  const currency = primary?.currency ?? "USD";
  const billed = engines.filter((engine) => typeof engine.billed_cents === "number" || engine.billed_read != null);
  const billedCents = billed.reduce((sum, engine) => sum + (engine.billed_cents ?? 0), 0);
  const read = billed.map((engine) => engine.billed_read).find((entry) => entry != null) ?? null;
  const readWindow = read ? formatReadWindow(read.since, read.until) : null;
  const partial = billed.some((engine) => engine.billed_read?.complete === false);
  const selectedWindow = formatWindow(days, now);
  const statementValue =
    billed.length === 0 ? "Not connected" : partial && billedCents === 0 ? "Partial read" : formatCost(billedCents / 100, "USD");
  const statementNote =
    billed.length === 0
      ? "No account statement in this window; organization reporting is not connected"
      : partial
        ? billedCents === 0
          ? `No reported events in the account read window (${readWindow}); a complete zero is not claimed`
          : `Partial read (${readWindow}); reported events known so far; never added to local estimates`
        : "Provider-reported charges in this window; never added to local estimates";
  const readSentence = read
    ? partial
      ? ` Account read covers ${readWindow} and does not cover the full selected window, so reported events are partial.`
      : ` Account read covers ${readWindow}.`
    : "";
  const reportedCost = primary?.reported ?? null;
  const estimatedCost = primary?.estimated ?? null;
  const hasReported = reportedCost !== null;
  const hasEstimated = estimatedCost !== null;
  const isMixed = hasReported && hasEstimated;
  const localCost = isMixed
    ? reportedCost + estimatedCost
    : (reportedCost ?? estimatedCost);
  const localKind = isMixed ? "reported + estimated" : hasReported ? "reported" : "estimated";
  const localCostSummary = isMixed
    ? `${formatCost(reportedCost, currency)} reported + ${formatCost(estimatedCost, currency)} estimated`
    : `${localKind} cost ${formatCost(localCost, currency)}`;
  const localAmountText = isMixed
    ? `${formatCost(reportedCost, currency)} reported + ${formatCost(estimatedCost, currency)} estimated`
    : formatCost(localCost, currency);
  const localHandling = isMixed
    ? "Includes both provider-reported charges (for requests that reported one) and rate-card estimates (for requests without a reported charge)."
    : hasReported
      ? "Provider-reported charges replace the estimate for those requests."
      : "Estimated from the rate card; no reported charge in this window.";

  return (
    <div className="usage-reading">
      <div className="usage-summary-strip">
        <span>Account statement <b>{billed.length === 0 ? "Not connected" : partial ? "Partial read" : "Reported events"}</b></span>
        <span>Local window <b>{selectedWindow}</b></span>
        <span>Last refresh <b>{formatClock(report.scanned_at)}</b></span>
      </div>
      <p className="usage-reading-sub">Account billing is the provider’s own reported charges for the selected window. It is separate from local estimates and is never added to them.{readSentence} Organization reporting is not connected.</p>
      <div className="usage-reading-grid">
        <ReadingCard
          label="Local measured"
          value={formatCount(totals.tokens)}
          note={`${localCostSummary} · from request-level evidence, history and imports`}
        />
        <ReadingCard
          label="Account billing"
          value={statementValue}
          note={statementNote}
        />
      </div>
      <table className="usage-table usage-data-table">
        <thead>
          <tr><th scope="col">Row</th><th scope="col">Amount</th><th scope="col">Handling</th></tr>
        </thead>
        <tbody>
          <tr>
            <td><b>Local measured requests</b></td>
            <td>{localAmountText} <small>{formatCount(totals.tokens)} tokens</small></td>
            <td>From this device, local history and imported devices. {localHandling}</td>
          </tr>
          {billed.length > 0 ? (
            billed.map((engine) => {
              const engineRead = engine.billed_read;
              const enginePartial = engineRead?.complete === false;
              const engineCents = engine.billed_cents ?? 0;
              if (enginePartial) {
                const engineWindow = engineRead ? formatReadWindow(engineRead.since, engineRead.until) : selectedWindow;
                return (
                  <tr key={engine.engine}>
                    <td><b>{nameOf(engine.engine)} account statement (partial)</b></td>
                    <td><b>{engineCents > 0 ? formatCost(engineCents / 100, "USD") : "Not complete"}</b></td>
                    <td><ReadingTag tone="unknown">Partial</ReadingTag> Read {engineWindow}; selected window {selectedWindow}. Reported events are partial and never added to local estimates.</td>
                  </tr>
                );
              }
              return (
                <tr key={engine.engine}>
                  <td><b>{nameOf(engine.engine)} account statement</b></td>
                  <td><b>{formatCost(engineCents / 100, "USD")}</b></td>
                  <td><ReadingTag tone="reported">Reported</ReadingTag> Provider-reported charges in this window; shown separately and never added to local estimates.</td>
                </tr>
              );
            })
          ) : (
            <tr>
              <td><b>Account statement</b></td>
              <td>Not reported</td>
              <td><ReadingTag tone="unavailable">Not connected</ReadingTag> No provider account statement in this window.</td>
            </tr>
          )}
          <tr>
            <td><b>Organization reporting</b></td>
            <td>Not connected</td>
            <td><ReadingTag tone="unavailable">Not connected</ReadingTag> Organization reporting is optional and separately authorized; not implemented. No organization total is claimed; unmatched external use and delayed data would stay in their own rows only after it is connected.</td>
          </tr>
        </tbody>
      </table>
      <div className="usage-callout usage-callout-warn">
        <b>Never add a provider statement to local estimates</b>
        <p>A reported charge replaces the estimate for that request only. A separate organization total is never added. Where aggregation prevents exact reconciliation, both sources are shown with a coverage warning instead of one made-up number.</p>
      </div>
      <div className="usage-callout">
        <b>What is authorized</b>
        <p>Reporting is optional and read-only and can be revoked without affecting chat. Orbyn never stores admin credentials for ordinary use and never allocates team-wide spend to a single bot. When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here.</p>
      </div>
      <div className="usage-reading-controls">
        <button type="button" className="usage-tab-link" onClick={() => onTab("cost")}>Cost</button>
        <button type="button" className="usage-tab-link" onClick={() => onTab("tokens")}>Usage overview</button>
      </div>
    </div>
  );
}
