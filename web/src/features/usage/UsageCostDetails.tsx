import type { UsageReport, UsageRequestPage, UsageRequestRow } from "../../api/types";
import type { UsageDays, UsageMetric } from "./usageModel";
import { costByCurrency, formatCost, readRequestPage, requestPricing, formatCount } from "./usageReadings";
import { ReadingTag, UsageDisclosure } from "./UsageParts";
import { UsageCoverage } from "./UsageCoverage";

function ReadingCard({ label, value, note }: { label: string; value: string; note: string }) {
  return (
    <div className="usage-reading-card">
      <small>{label}</small>
      <b>{value}</b>
      <span>{note}</span>
    </div>
  );
}

function requestTokens(row: UsageRequestRow): { input: string; output: string } {
  const prompt =
    row.prompt_tokens ??
    (row.input_tokens !== null
      ? row.input_tokens + (row.cache_read_tokens ?? 0) + (row.cache_write_tokens ?? 0)
      : null);
  const input =
    prompt === null
      ? "Input Unknown"
      : row.input_tokens === null
        ? `${formatCount(prompt)} input (cache split unknown)`
        : `${formatCount(prompt)} input (${formatCount(row.input_tokens)} uncached, ${row.cache_read_tokens === null ? "cache read unknown" : `${formatCount(row.cache_read_tokens)} cache read`})`;
  const output = `${formatCount(row.output_tokens ?? 0)} output${row.reasoning_tokens !== null && row.reasoning_tokens > 0 ? ` (${formatCount(row.reasoning_tokens)} reasoning)` : ""}`;
  return { input, output };
}

/**
 * Cost reading (usage-cost): estimated cost from a versioned rate card, provider-reported cost
 * replacing the estimate for the same request, unpriced requests and separate currencies.
 */
export function UsageCostDetails({
  report,
  requests,
  only,
  nameOf,
  loadMore,
}: {
  report: UsageReport;
  requests: UsageRequestPage | null;
  days: UsageDays;
  only: string | null;
  now: number;
  nameOf(engine: string): string;
  onTab?(tab: UsageMetric): void;
  loadMore?: () => void;
}) {
  const engines = report.engines.filter((engine) => engine.status !== "no_history" && (!only || engine.engine === only));
  const models = engines.flatMap((engine) => engine.models);
  const currencies = costByCurrency(models);
  const primary = currencies.find((entry) => entry.estimated !== null || entry.reported !== null) ?? currencies[0];
  const other = currencies.filter((entry) => entry !== primary);
  const currency = primary?.currency ?? "USD";
  // A missing page (a peer scope) is an honest empty reading; a wrong-shaped answer is not.
  const requestsReading = readRequestPage(requests);
  const requestPage = requestsReading.kind === "page" ? requestsReading.page : null;
  const malformed = requestsReading.kind === "malformed";
  const scoped = (requestPage?.requests ?? []).filter((row) => row.operation === "billable" && (!only || row.harness === only));
  const billable = scoped.filter((row) => row.billable);
  const included = scoped.length - billable.length;
  const unpriced = billable.filter((row) => row.pricing_source === "unpriced" && (row.total_tokens ?? 0) > 0);
  const unpricedTokens = models.reduce((sum, model) => sum + (model.unpriced_tokens ?? 0), 0);
  const estimatedRequests = billable.filter((row) => row.estimated_cost !== null).length;
  const reportedRequests = billable.filter((row) => row.reported_cost !== null).length;
  const hasRows = requestPage !== null;
  const estimatedValue = primary?.estimated ?? null;
  const reportedValue = primary?.reported ?? null;
  const unpricedValue = hasRows ? String(unpriced.length) : unpricedTokens > 0 ? formatCount(unpricedTokens) : "0";
  const unpricedNote = hasRows
    ? "Requests with neither a rate nor a reported charge in this window"
    : "Tokens with neither a rate nor a reported charge in this window";
  const modelRows = [...new Map(models.map((model) => [model.model, model])).values()].filter(
    (model) => model.estimated_cost !== null || model.reported_cost !== null || (model.pricing_source ?? "unpriced") !== "unpriced",
  );
  const provenance = [
    ...engines.flatMap((engine) => engine.coverage ?? []),
    ...(requestPage?.coverage ?? []),
  ].filter((note, at, all) => all.indexOf(note) === at);
  const requestNote = hasRows
    ? (count: number, one: string) => ` · ${count} ${one}${count === 1 ? "" : "s"}`
    : () => " · request detail unavailable";

  return (
    <div className="usage-reading">
      <section className="usage-reading-grid" aria-label="Totals">
        <ReadingCard
          label="Estimated"
          value={formatCost(estimatedValue, currency)}
          note={`Rate card applied to measured tokens${requestNote(estimatedRequests, "request")}`}
        />
        <ReadingCard
          label="Reported"
          value={formatCost(reportedValue, currency)}
          note={`Provider charge replaces the estimate for the same request${requestNote(reportedRequests, "request")}`}
        />
        <ReadingCard label="Unpriced" value={unpricedValue} note={unpricedNote} />
        {other.length > 0 ? (
          <ReadingCard
            label="Other currencies"
            value={other.map((entry) => entry.currency).join(", ")}
            note="Kept separate, never converted or combined"
          />
        ) : null}
      </section>
      {malformed ? (
        <div className="usage-callout usage-callout-warn" role="alert">
          <b>Request-level usage could not be read</b>
          <p>
            The service answered with an unexpected shape for request-level usage. The cost totals and rate provenance below come from the report and this computer’s rate card; per-request rows are unavailable and nothing is treated as zero. Reopen the page to try the read again.
          </p>
        </div>
      ) : (
        <UsageDisclosure
          summary="Request breakdown"
          meta={hasRows ? `${billable.length} request${billable.length === 1 ? "" : "s"}` : undefined}
        >
          {!hasRows ? (
            <p className="usage-reading-sub">Request-level pricing evidence is not available for this scope; the estimates and reported totals come from aggregated history and this computer’s rate card.</p>
          ) : billable.length === 0 ? (
            <p className="usage-reading-sub">No billable requests with request-level evidence in this window.</p>
          ) : (
            <table className="usage-table usage-data-table">
              <thead>
                <tr>
                  <th scope="col">Request</th>
                  <th scope="col">Tokens</th>
                  <th scope="col">Reported</th>
                  <th scope="col">Estimated</th>
                  <th scope="col">Pricing evidence</th>
                </tr>
              </thead>
              <tbody>
                {billable.map((row) => {
                  const pricing = requestPricing(row);
                  const tokens = requestTokens(row);
                  const label = row.request_id ?? row.request_key;
                  return (
                    <tr key={row.request_key}>
                      <td>
                        <b>{label.length > 20 ? `${label.slice(0, 20)}…` : label}</b>
                        <small>{row.model ?? "Unknown model"} · {nameOf(row.harness)} · {row.account}</small>
                      </td>
                      <td>{tokens.input}<small>{tokens.output}</small></td>
                      <td>
                        {row.reported_cost === null ? "—" : <b>{formatCost(row.reported_cost, row.reported_currency ?? "USD")}</b>}
                        {row.reported_cost === null ? null : <small>replaces the estimate</small>}
                      </td>
                      <td>
                        {row.reported_cost !== null
                          ? "—"
                          : row.estimated_cost === null
                            ? "Unavailable"
                            : formatCost(row.estimated_cost, row.cost_currency ?? "USD")}
                        {row.reported_cost !== null ? <small>superseded for this request</small> : row.estimated_cost === null ? <small>no rate card for this model</small> : <small>{row.rate_version ? `rate ${row.rate_version}` : "rate card"}</small>}
                      </td>
                      <td><ReadingTag tone={pricing.tone}>{pricing.label}</ReadingTag><small>{pricing.detail}</small></td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
          {included > 0 ? (
            <p className="usage-reading-sub">{included} request{included === 1 ? " is" : "s are"} counted under another source (a parent request, local history or account billing) and not added here.</p>
          ) : null}
          {requestPage && requestPage.requests.length < requestPage.total ? (
            <div className="usage-reading-controls">
              <span className="usage-reading-sub">Showing newest {requestPage.requests.length} of {requestPage.total} requests.</span>
              {requestPage.next_before !== null && loadMore ? (
                <button type="button" className="usage-tab-link" onClick={loadMore}>Show older</button>
              ) : null}
            </div>
          ) : null}
        </UsageDisclosure>
      )}
      <UsageDisclosure summary="Rate provenance & notes" meta={provenance.length > 0 ? `${provenance.length} note${provenance.length === 1 ? "" : "s"}` : undefined}>
        <div className="usage-rate-card">
          <b>Rate provenance</b>
          {modelRows.length === 0 ? (
            <span>No model in this window has a rate card or a reported charge; costs read Unavailable.</span>
          ) : (
            <ul className="usage-key-list">
              {modelRows.map((model) => {
                const source = model.pricing_source ?? "unpriced";
                const version = model.rate_version ? ` · ${model.rate_version}` : "";
                return (
                  <li key={model.model}>
                    <b>{model.model}</b>
                    <span>
                      {source} · {model.estimated_cost === null ? "no rate-card estimate" : `estimated ${formatCost(model.estimated_cost, model.cost_currency ?? "USD")}`}
                      {model.reported_cost !== null && model.reported_cost !== undefined ? ` · reported ${formatCost(model.reported_cost, model.reported_currency ?? "USD")}` : ""}
                      {version}
                    </span>
                  </li>
                );
              })}
            </ul>
          )}
          <p>Currencies are preserved separately and shown with their own totals. Where a rate is unknown, the value is Unavailable rather than estimated from another model. Credits and taxes: not supplied, so Orbyn does not infer them.</p>
        </div>
        <div className="usage-callout usage-callout-warn">
          <b>Unpriced is not zero</b>
          <p>A request with no rate card and no reported charge reads Unavailable and counts under Unpriced; it is never shown as $0. A changed price sheet creates a new rate card version and does not rewrite earlier requests.</p>
        </div>
        <div className="usage-callout">
          <b>A reported charge replaces an estimate, never adds to it</b>
          <p>The provider’s reported charge replaces the estimate for that request. A separate organization statement on Account billing is never added to local estimates, and subscription traffic is not charged at API rates.</p>
        </div>
        {provenance.length > 0 ? (
          <div className="usage-callout usage-callout-warn" role="note">
            <b>Coverage notes</b>
            <ul className="usage-key-list">
              {provenance.map((note) => <li key={note}>{note}</li>)}
            </ul>
          </div>
        ) : null}
        <UsageCoverage report={report} requests={requestPage} only={only} nameOf={nameOf} />
      </UsageDisclosure>
    </div>
  );
}
