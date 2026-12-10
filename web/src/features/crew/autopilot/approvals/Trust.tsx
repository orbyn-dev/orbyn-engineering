import { ErrorState, Loading } from "../../../../product/ui/states";
import { useAsync } from "../../../../lib/useAsync";
import type { AutopilotCrewVsSoloRow } from "../../../../generated/AutopilotCrewVsSoloRow";
import type { AutopilotRateRow } from "../../../../generated/AutopilotRateRow";
import type { AutopilotReviewerPrecision } from "../../../../generated/AutopilotReviewerPrecision";
import type { AutopilotSideSummary } from "../../../../generated/AutopilotSideSummary";
import type { AutopilotSoloBaseline } from "../../../../generated/AutopilotSoloBaseline";
import type { AutopilotTrust } from "../../../../generated/AutopilotTrust";
import { crewApi } from "./api";

/** Per thousand, as the whole percent a person reads. */
const percent = (permille: number) => Math.round(permille / 10);

const formatMinutes = (secs: number) => {
  const min = Math.round(secs / 60);
  return min < 1 ? "under 1 min" : `${min} min`;
};

const formatTokens = (tokens: number) => {
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(1)}M tokens`;
  if (tokens >= 1_000) return `${Math.round(tokens / 1_000)}k tokens`;
  return `${tokens} tokens`;
};

/** A rate shows only once the sample is big enough (`counts`); until then the cell says so. */
function RateCell({
  count,
  merges,
  permille,
  counts,
  verb,
}: {
  count: number;
  merges: number;
  permille: number;
  counts: boolean;
  verb: string;
}) {
  return (
    <span className="ap-rate">
      <b>{count} of {merges}</b>
      <small>{counts ? `${verb} · ${percent(permille)}%` : "too few for a rate"}</small>
    </span>
  );
}

function RateTable({ title, first, rows }: { title: string; first: string; rows: AutopilotRateRow[] }) {
  return (
    <section className="ap-block" aria-label={title}>
      <h3>{title}</h3>
      <div className="ap-table-frame">
        <div className="ap-trust" role="table" aria-label={title}>
          <div className="ap-trust-row ap-head" role="row">
            {[first, "Reverted", "Reworked", "Sample"].map((name) => <span key={name} role="columnheader">{name}</span>)}
          </div>
          {rows.map((row) => (
            <div key={row.name} className="ap-trust-row" role="row">
              <span role="cell"><b>{row.name}</b></span>
              <span role="cell">
                <RateCell count={row.rate.reverts} merges={row.rate.merges} permille={row.rate.revert_permille} counts={row.rate.counts} verb="reverted" />
              </span>
              <span role="cell">
                <RateCell count={row.reworked ?? 0} merges={row.rate.merges} permille={row.rework_permille ?? 0} counts={row.rate.counts} verb="reworked" />
              </span>
              <span role="cell">{row.rate.merges} merges</span>
            </div>
          ))}
        </div>
      </div>
    </section>
  );
}

function ReviewersTable({ rows }: { rows: AutopilotReviewerPrecision[] }) {
  return (
    <section className="ap-block" aria-label="Reviewers">
      <h3>Reviewers</h3>
      <div className="ap-table-frame">
        <div className="ap-trust" role="table" aria-label="Reviewers">
          <div className="ap-trust-row ap-head" role="row">
            {["Reviewer", "Confirmed", "Unconfirmed", "Sample"].map((name) => <span key={name} role="columnheader">{name}</span>)}
          </div>
          {rows.map((row) => (
            <div key={row.name} className="ap-trust-row" role="row">
              <span role="cell"><b>{row.name}</b></span>
              <span role="cell">
                <span className="ap-rate">
                  <b>{row.confirmed} of {row.findings}</b>
                  <small>{row.counts ? `confirmed findings were real · ${percent(row.precision_permille)}%` : "confirmed were real · too few for a rate"}</small>
                </span>
              </span>
              <span role="cell">
                <span className="ap-rate">
                  <b>{row.unconfirmed} of {row.findings}</b>
                  <small>{row.counts ? "left unconfirmed by the Finding check" : "unconfirmed"}</small>
                </span>
              </span>
              <span role="cell">{row.findings} findings</span>
            </div>
          ))}
        </div>
      </div>
    </section>
  );
}

function sideSummaryText(side: AutopilotSideSummary): string {
  if (side.merges === 0) return "no merges in window";
  const parts = [`${side.reverts} reverted`, `${side.reworked} reworked`];
  if (side.median_cycle_secs != null) parts.push(`median ${formatMinutes(side.median_cycle_secs)}`);
  if (side.median_tokens != null) parts.push(formatTokens(side.median_tokens));
  if (!side.counts) parts.push("too few for a rate");
  return parts.join(" · ");
}

function SideCell({ side }: { side: AutopilotSideSummary }) {
  return (
    <span className="ap-rate">
      <b>{side.merges} {side.merges === 1 ? "merge" : "merges"}</b>
      <small>{sideSummaryText(side)}</small>
    </span>
  );
}

function CrewVsSoloSection({ baseline, minSample }: { baseline: AutopilotSoloBaseline | null | undefined; minSample: number }) {
  const recorded = baseline?.recorded_merges ?? 0;
  const needed = baseline?.min_sample ?? minSample;
  const ready = Boolean(baseline && baseline.ready && recorded >= needed);
  return (
    <section className="ap-block" aria-label="Crew vs solo">
      <h3>Crew vs solo</h3>
      {!ready ? (
        <p className="ap-muted" role="status">
          Not enough solo history yet ({recorded} of {needed})
        </p>
      ) : (
        <>
          <div className="ap-table-frame">
            <div className="ap-trust ap-solo" role="table" aria-label="Crew vs solo">
              <div className="ap-trust-row ap-head" role="row">
                {["Task class", "Crew", "Solo, one engine", "What it shows"].map((name) => <span key={name} role="columnheader">{name}</span>)}
              </div>
              {(baseline?.rows ?? []).map((row: AutopilotCrewVsSoloRow) => (
                <div key={row.task_class} className="ap-trust-row" role="row">
                  <span role="cell"><b>{row.task_class}</b></span>
                  <span role="cell"><SideCell side={row.crew} /></span>
                  <span role="cell"><SideCell side={row.solo} /></span>
                  <span role="cell">{row.summary}</span>
                </div>
              ))}
            </div>
          </div>
          <div className="ap-box">
            <h4>How to read this</h4>
            <p>Solo baseline reads only recorded local non-crew merges over the window and requires at least {needed} solo merges before comparing.</p>
          </div>
        </>
      )}
    </section>
  );
}

export function TrustPageView({ view }: { view: AutopilotTrust }) {
  const young = !view.total.counts;
  const precision = view.reviewer_precision ?? [];
  return (
    <section className="ap-page" aria-label="Trust">
      <header className="ap-set-head">
        <h2>Trust</h2>
        <span className="ap-sub">last {view.window_days} days · this device</span>
      </header>
      {young ? (
        <p className="ap-banner ap-banner-plain" role="status">
          This repo has {view.total.merges} merges. A rate shows from {view.min_sample} merges, over the last {view.window_days} days, per repo on this device; until then Crew shows the individual results and the router uses defaults.
        </p>
      ) : (
        <p className="ap-lead">Revert and rework rate per engine, per area of the repo and per reviewer, shown to you and used by the router and the risk tier. Every figure carries its sample size, and a rate is shown only from {view.min_sample} merges. It is per repo, on this device, over the last {view.window_days} days.</p>
      )}
      <RateTable title="By engine" first="Engine" rows={view.engines} />
      {view.areas.length ? <RateTable title="By area" first="Area" rows={view.areas} /> : null}
      {precision.length ? <ReviewersTable rows={precision} /> : null}
      <CrewVsSoloSection baseline={view.solo_baseline} minSample={view.min_sample} />
      {view.truncated ? <p className="ap-muted">More areas and engines are tracked than listed.</p> : null}
    </section>
  );
}

export function TrustTab() {
  const read = useAsync("crew-trust", (signal) => crewApi.trust(signal), { keep: true });
  if (read.status === "loading") return <Loading label="Reading trust" rows={4} />;
  if (read.status === "error") return <ErrorState title="Can't read trust" failure={read.error} onRetry={read.reload} />;
  return <TrustPageView view={read.data} />;
}
