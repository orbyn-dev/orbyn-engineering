import type { EngineUsage, UsageReport, UsageRequestPage, UsageRequestRow } from "../../api/types";
import type { ApiFailure } from "./api";
import type { UsageRequestsErrorSource } from "./useUsageRequests";
import { costByCurrency, formatCost, readRequestPage, requestPricing, formatCount } from "./usageReadings";
import { ReadingCard, ReadingTag, UsageDisclosure } from "./UsageParts";
import { UsageCoverage } from "./UsageCoverage";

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

interface ProvenanceRow {
  key: string;
  engine: string;
  model: string;
  source: string;
  rateVersion: string | null;
  estimatedCost: number | null;
  costCurrency: string;
  reportedCost: number | null;
  reportedCurrency: string;
}

/** Collects rate provenance keyed by engine, model, pricing source, rate version and currencies. */
function rateProvenanceRows(engines: readonly EngineUsage[]): ProvenanceRow[] {
  const rows = new Map<string, ProvenanceRow>();
  for (const engine of engines) {
    for (const model of engine.models) {
      const hasReported = model.reported_cost !== null && model.reported_cost !== undefined;
      const source = model.pricing_source ?? "unpriced";
      if (model.estimated_cost === null && !hasReported && source === "unpriced") continue;
      const rateVersion = model.rate_version ?? null;
      const costCurrency = model.cost_currency ?? "USD";
      const reportedCurrency = model.reported_currency ?? "USD";
      const key = `${engine.engine}\0${model.model}\0${source}\0${rateVersion ?? ""}\0${costCurrency}\0${reportedCurrency}`;
      const existing = rows.get(key);
      if (existing) {
        if (model.estimated_cost !== null) existing.estimatedCost = (existing.estimatedCost ?? 0) + model.estimated_cost;
        if (hasReported) existing.reportedCost = (existing.reportedCost ?? 0) + model.reported_cost!;
        continue;
      }
      rows.set(key, {
        key,
        engine: engine.engine,
        model: model.model,
        source,
        rateVersion,
        estimatedCost: model.estimated_cost,
        costCurrency,
        reportedCost: hasReported ? model.reported_cost! : null,
        reportedCurrency,
      });
    }
  }
  return [...rows.values()];
}

/**
 * Cost reading (usage-cost): estimated cost from a versioned rate card, provider-reported cost
 * replacing the estimate for the same request, unpriced requests and separate currencies.
 */
export function UsageCostDetails({
  report,
  requests,
  loadingMore = false,
  requestsError = null,
  requestsErrorSource = null,
  only,
  nameOf,
  loadMore,
}: {
  report: UsageReport;
  requests: UsageRequestPage | null;
  loadingMore?: boolean;
  requestsError?: ApiFailure | null;
  requestsErrorSource?: UsageRequestsErrorSource | null;
  only: string | null;
  nameOf(engine: string): string;
  loadMore?: () => void;
}) {
  const engines = report.engines.filter((engine) => engine.status !== "no_history" && (!only || engine.engine === only));
  const models = engines.flatMap((engine) => engine.models);
  const currencies = costByCurrency(models);
  const amounts = (kind: "estimated" | "reported") =>
    currencies.flatMap((entry) => entry[kind] === null ? [] : [formatCost(entry[kind], entry.currency)])
      .join(" · ") || "Unavailable";
  // A missing page (a peer scope) is an honest empty reading; a wrong-shaped answer is not.
  const requestsReading = readRequestPage(requests);
  const requestPage = requestsReading.kind === "page" ? requestsReading.page : null;
  const malformed = requestsReading.kind === "malformed";
  const scoped = (requestPage?.requests ?? []).filter((row) => row.operation === "billable" && (!only || row.harness === only));
  const billable = scoped.filter((row) => row.billable);
  const included = scoped.length - billable.length;
  const unpriced = billable.filter((row) => row.pricing_source === "unpriced" && (row.total_tokens ?? 0) > 0);
  // Local request pages can omit scanned history, peers and older rows. All totals use the report.
  const unpricedTokens = models.length > 0 && models.every((model) => Number.isSafeInteger(model.unpriced_tokens) && model.unpriced_tokens >= 0)
    ? models.reduce((sum, model) => sum + model.unpriced_tokens, 0)
    : null;
  const unpricedValue = unpricedTokens === null || !Number.isSafeInteger(unpricedTokens) ? "Unavailable" : `${formatCount(unpricedTokens)} token${unpricedTokens === 1 ? "" : "s"}`;
  const modelRows = rateProvenanceRows(engines);
  const provenance = [
    ...engines.flatMap((engine) => engine.coverage ?? []),
    ...(requestPage?.coverage ?? []),
  ].filter((note, at, all) => all.indexOf(note) === at);
  const requestNote = requestPage ? "" : " · request detail unavailable";
  const retryMore = requestsError !== null && requestsErrorSource === "more";
  const breakdown = billable.length
    ? `${billable.length} local request${billable.length === 1 ? "" : "s"} shown${unpriced.length ? ` · ${unpriced.length} unpriced` : ""}`
    : undefined;

  return (
    <div className="usage-reading">
      <section className="usage-reading-grid" aria-label="Totals">
        <ReadingCard
          label="Estimated"
          value={amounts("estimated")}
          note={`Rate card applied to measured tokens${requestNote}`}
        />
        <ReadingCard
          label="Reported"
          value={amounts("reported")}
          note={`Provider charge replaces the estimate for the same request${requestNote}`}
        />
        <ReadingCard label="Unpriced" value={unpricedValue} note="No rate or reported charge" />
        {currencies.length > 1 ? (
          <ReadingCard
            label="Currencies"
            value={currencies.map((entry) => entry.currency).join(", ")}
            note="Amounts stay in their original currency."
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
          meta={breakdown}
        >
          {!requestPage ? (
            requestsError ? (
              <div className="usage-callout usage-callout-alert" role="alert">
                <b>Couldn’t load request-level usage</b>
                <p>{requestsError.message}</p>
              </div>
            ) : (
              <p className="usage-reading-sub">Request-level pricing evidence is not available for this scope; the estimates and reported totals come from aggregated history and this computer’s rate card.</p>
            )
          ) : billable.length === 0 ? (
            <p className="usage-reading-sub">No billable requests in the local records shown.</p>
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
                <button
                  type="button"
                  className="usage-tab-link"
                  disabled={loadingMore}
                  aria-busy={loadingMore || undefined}
                  onClick={loadMore}
                >
                  {loadingMore ? "Loading older…" : retryMore ? "Retry" : "Show older"}
                </button>
              ) : null}
            </div>
          ) : null}
          {requestsError && requestPage ? (
            <div className="usage-callout usage-callout-alert" role="alert">
              <b>{retryMore ? "Couldn’t load older requests" : "Couldn’t refresh request-level usage"}</b>
              <p>{requestsError.message}</p>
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
              {modelRows.map((row) => {
                const version = row.rateVersion ? ` · ${row.rateVersion}` : "";
                return (
                  <li key={row.key}>
                    <b>{row.model}</b>
                    <span>
                      {nameOf(row.engine)} · {row.source} · {row.estimatedCost === null ? "no rate-card estimate" : `estimated ${formatCost(row.estimatedCost, row.costCurrency)}`}
                      {row.reportedCost !== null ? ` · reported ${formatCost(row.reportedCost, row.reportedCurrency)}` : ""}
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
