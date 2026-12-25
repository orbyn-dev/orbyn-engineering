import type { UsageReport } from "../../api/types";
import { usageTotals, type UsageDays, type UsageMetric } from "./usageModel";
import { costByCurrency, formatCost, formatWindow, formatCount, formatReadWindow } from "./usageReadings";
import { ReadingTag, UsageDisclosure } from "./UsageParts";
import { OrgBilling, OrgBillingRow } from "./orgBilling/OrgBilling";
import { useOrgBilling } from "./orgBilling/useOrgBilling";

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
  const engines = report.engines.filter((engine) => engine.status !== "no_history" && (!only || engine.engine === only));
  const models = engines.flatMap((engine) => engine.models);
  const totals = usageTotals(engines, days, new Date(now));
  const currencies = costByCurrency(models);
  const localCostEntries = currencies.flatMap(({ currency, reported, estimated }) => [
    ...(reported === null ? [] : [currency + " reported " + formatCost(reported, currency)]),
    ...(estimated === null ? [] : [currency + " estimated " + formatCost(estimated, currency)]),
  ]);
  const localCosts = localCostEntries.join(" · ") || "Unavailable";
  const localCostHandling =
    localCostEntries.length > 0
      ? "A reported charge replaces the estimate for the same request. Each currency is shown separately."
      : "No rate card or reported charge in this window; costs read Unavailable and unpriced tokens are never $0.00.";
  const billed = engines.filter((engine) => typeof engine.billed_cents === "number" || engine.billed_read != null);
  const selectedWindow = formatWindow(days, now);
  return (
    <div className="usage-reading">
      <table className="usage-table usage-data-table org-billing-table" aria-label="Billing sources">
        <thead>
          <tr><th scope="col">Source</th><th scope="col">Amount</th><th scope="col">Status &amp; handling</th></tr>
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
              const engineWindow = engineRead ? formatReadWindow(engineRead.since, engineRead.until) : selectedWindow;
              if (enginePartial) {
                return (
                  <tr key={engine.engine}>
                    <td><b>{nameOf(engine.engine)} account statement (partial)</b></td>
                    <td><b>{engineCents > 0 ? formatCost(engineCents / 100, "USD") : "Not complete"}</b></td>
                    <td><ReadingTag tone="unknown">Partial</ReadingTag> Read {engineWindow}; selected window {selectedWindow}.</td>
                  </tr>
                );
              }
              return (
                <tr key={engine.engine}>
                  <td><b>{nameOf(engine.engine)} account statement</b></td>
                  <td><b>{formatCost(engineCents / 100, "USD")}</b></td>
                  <td><ReadingTag tone="reported">Reported</ReadingTag> Account read {engineWindow}.</td>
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
      <p className="org-sub">
        Provider and organization statements are shown separately and never added to local estimates.
      </p>
      <OrgBilling org={org} />
      <UsageDisclosure summary="About account billing">
        <div className="usage-callout">
          <b>What is authorized</b>
          <p>Reporting is optional and read-only and can be revoked without affecting chat. Orbyn never stores admin credentials for ordinary use and never allocates team-wide spend to a single bot. {orgConnected ? "Disconnect removes the stored Admin API key and connection metadata; local measured usage, estimates and chat stay." : org.overview ? "When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here." : "When organization reporting is connected, unmatched external use and delayed data stay in their own rows."}</p>
        </div>
      </UsageDisclosure>
    </div>
  );
}
