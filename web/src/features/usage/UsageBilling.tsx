import type { UsageReport } from "../../api/types";
import { usageTotals, type UsageDays, type UsageMetric } from "./usageModel";
import { costByCurrency, formatCost, formatWindow, formatCount, formatReadWindow } from "./usageReadings";
import { ReadingTag, UsageDisclosure } from "./UsageParts";
import { OrgBilling, OrgBillingRow } from "./orgBilling/OrgBilling";
import { orgStatementCard } from "./orgBilling/orgBillingFormat";
import { useOrgBilling } from "./orgBilling/useOrgBilling";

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
 * as a complete total or a complete zero. Organization reporting stays optional and separate:
 * its own Admin key, connection status, reconciliation statement, buckets and UTC days.
 */
export function UsageBilling({
  report,
  days,
  only,
  now,
  nameOf,
}: {
  report: UsageReport;
  days: UsageDays;
  only: string | null;
  now: number;
  nameOf(engine: string): string;
  onTab?(tab: UsageMetric): void;
}) {
  const org = useOrgBilling();
  const orgConnected = org.connections.some((entry) => entry.status === "connected");
  const orgReport = org.connections
    .filter((entry) => entry.status === "connected")
    .map((entry) => org.reports[entry.provider])
    .find((report) => report !== undefined);
  const orgCard = orgReport ? orgStatementCard(orgReport.org_statement.costs_by_currency) : null;
  const engines = report.engines.filter((engine) => engine.status !== "no_history" && (!only || engine.engine === only));
  const models = engines.flatMap((engine) => engine.models);
  const totals = usageTotals(engines, days, new Date(now));
  const currencies = costByCurrency(models);
  const localCostEntries = currencies.flatMap(({ currency, reported, estimated }) => [
    ...(reported === null ? [] : [currency + " reported " + formatCost(reported, currency)]),
    ...(estimated === null ? [] : [currency + " estimated " + formatCost(estimated, currency)]),
  ]);
  const localCosts = localCostEntries.join(" · ") || "Unavailable";
  const localCostNote = `${localCosts} · from request-level evidence, history and imports`;
  const localCostHandling =
    localCostEntries.length > 0
      ? "A reported charge replaces the estimate for the same request and is never added. Each currency is shown separately."
      : "No rate card or reported charge in this window; costs read Unavailable and unpriced tokens are never $0.00.";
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
      ? orgConnected
        ? "No account statement in this window"
        : org.overview
          ? "No account statement in this window; organization reporting is not connected"
          : "No account statement in this window"
      : partial
        ? billedCents === 0
          ? `No reported events in the account read window (${readWindow}); a complete zero is not claimed`
          : `Partial read (${readWindow}); reported events known so far; never added to local estimates`
        : readWindow
          ? `Account read ${readWindow}; never added to local estimates`
          : "Provider-reported charges in this window; never added to local estimates";
  return (
    <div className="usage-reading">
      <div className="usage-reading-grid">
        <ReadingCard
          label="Local measured"
          value={formatCount(totals.tokens)}
          note={localCostNote}
        />
        <ReadingCard
          label="Account billing"
          value={statementValue}
          note={statementNote}
        />
        {orgCard ? <ReadingCard label="Organization statement" value={orgCard.value} note={orgCard.note} /> : null}
      </div>
      <table className="usage-table usage-data-table org-billing-table">
        <thead>
          <tr><th scope="col">Row</th><th scope="col">Amount</th><th scope="col">Handling</th></tr>
        </thead>
        <tbody>
          <tr>
            <td><b>Local measured requests</b></td>
            <td>{localCosts} <small>{formatCount(totals.tokens)} tokens</small></td>
            <td>From this device, local history and imported devices. {localCostHandling}</td>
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
          <OrgBillingRow org={org} />
        </tbody>
      </table>
      <OrgBilling org={org} />
      <UsageDisclosure summary="About account billing">
        <div className="usage-callout usage-callout-warn">
          <b>Never add a provider statement to local estimates</b>
          <p>A reported charge replaces the estimate for that request only. A separate organization total is never added. Where aggregation prevents exact reconciliation, both sources are shown with a coverage warning instead of one made-up number.{orgConnected ? " Organization statements are org-wide and never allocated to bots or agents." : ""}</p>
        </div>
        <div className="usage-callout">
          <b>What is authorized</b>
          <p>Reporting is optional and read-only and can be revoked without affecting chat. Orbyn never stores admin credentials for ordinary use and never allocates team-wide spend to a single bot. {orgConnected ? "Disconnect removes the stored Admin API key and connection metadata; local measured usage, estimates and chat stay." : org.overview ? "When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here." : "When organization reporting is connected, unmatched external use and delayed data stay in their own rows."}</p>
        </div>
      </UsageDisclosure>
    </div>
  );
}
