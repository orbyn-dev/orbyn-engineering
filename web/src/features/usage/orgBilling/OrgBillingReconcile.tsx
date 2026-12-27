import { Button } from "../../../ui/controls";
import { useMediaQuery } from "../../../lib/useLayout";
import type {
  OrgBillingConnection,
  OrgBillingProviderSupport,
  OrgBillingReconciliationReport,
  OrgReconciliationBucket,
  OrgReconciliationDay,
} from "../api";
import type { OrgBillingController } from "./useOrgBilling";
import {
  formatUtcDate,
  formatUtcDayWindow,
  formatUtcTime,
  orgMoney,
  orgProviderLabel,
  reconcileIssueView,
} from "./orgBillingFormat";
import { formatCost, formatCount } from "../usageReadings";

const BUCKET_NOTES = {
  matched: "Local and organization records agree",
  unmatched_external: "In the organization statement, not in local rows; external use or teammates",
  delayed: "Local usage within the 24h lag window; not missing",
} as const;

const dayTokenText = (tokens: number): string => (tokens > 0 ? `${formatCount(tokens)} tokens` : "—");

const bucketMoney = (bucket: OrgReconciliationBucket): string => {
  const costs = bucket.costs_by_currency.filter((entry) => entry.amount > 0);
  return costs.length > 0 ? orgMoney(costs) : "—";
};

function DayCell({ tokens, cost, emptyNote, detail }: {
  tokens: number;
  cost?: string;
  emptyNote: string;
  detail: "small" | "em";
}) {
  const Detail = detail;
  const hasTokens = tokens > 0;
  const hasCost = cost !== undefined && cost !== "—";
  if (!hasTokens && !hasCost) {
    return (
      <>
        <b>—</b>
        <Detail>{emptyNote}</Detail>
      </>
    );
  }
  return (
    <>
      <b>{hasTokens ? dayTokenText(tokens) : cost}</b>
      {hasTokens && hasCost ? <Detail>{cost}</Detail> : null}
    </>
  );
}

function bucketCellProps(bucket: OrgReconciliationBucket, emptyNote: string) {
  return { tokens: Number(bucket.tokens), cost: bucketMoney(bucket), emptyNote };
}

function sortedDays(days: readonly OrgReconciliationDay[]): OrgReconciliationDay[] {
  return [...days].sort((left, right) => right.day.localeCompare(left.day));
}

function dayLabel(day: string): string {
  return formatUtcDate(`${day}T00:00:00Z`);
}

function OrgFacts({ report }: { report: OrgBillingReconciliationReport }) {
  const org = report.org_statement;
  const local = report.local_summary;
  const localCosts = [
    ...local.reported_costs_by_currency.map(({ currency, amount }) =>
      `${currency.trim().toUpperCase()} reported ${formatCost(amount, currency)}`),
    ...local.estimated_costs_by_currency.map(({ currency, amount }) =>
      `${currency.trim().toUpperCase()} estimated ${formatCost(amount, currency)}`),
  ];
  return (
    <div className="org-facts">
      <div>
        <small>Organization tokens</small>
        <b>{formatCount(Number(org.tokens))}</b>
        <em>Input {formatCount(Number(org.input_tokens))} · output {formatCount(Number(org.output_tokens))} · cache read {formatCount(Number(org.cache_read_tokens))} · cache write {formatCount(Number(org.cache_write_tokens))}</em>
      </div>
      <div>
        <small>Organization cost</small>
        <b>{orgMoney(org.costs_by_currency)}</b>
        <em>Never added to local estimates</em>
      </div>
      <div>
        <small>Local measured</small>
        <b>{formatCount(Number(local.tokens))} tokens · {local.request_count} {local.request_count === 1 ? "request" : "requests"}</b>
        <em>{localCosts.join(" · ") || "No local estimated cost reported"}</em>
      </div>
      <div>
        <small>Pages fetched</small>
        <b>{org.usage_pages_fetched} usage · {org.cost_pages_fetched} cost</b>
      </div>
    </div>
  );
}

function OrgBuckets({ report }: { report: OrgBillingReconciliationReport }) {
  const items = [
    ["matched", "Matched", report.matched],
    ["unmatched_external", "Unmatched external", report.unmatched_external],
    ["delayed", "Delayed", report.delayed],
  ] as const;
  return (
    <div className="org-buckets">
      {items.map(([key, title, bucket]) => {
        const tokens = Number(bucket.tokens);
        const cost = bucketMoney(bucket);
        const hasTokens = tokens > 0;
        const hasCost = cost !== "—";
        return (
          <div className="usage-reading-card org-bucket" key={key} data-org-bucket={key}>
            <small>{title}</small>
            <b>{hasTokens ? dayTokenText(tokens) : hasCost ? cost : "—"}</b>
            <span>{hasTokens && hasCost ? `${cost} · ` : ""}{BUCKET_NOTES[key]}</span>
          </div>
        );
      })}
    </div>
  );
}

function OrgDayTable({ days }: { days: readonly OrgReconciliationDay[] }) {
  return (
    <table className="usage-table usage-data-table org-reconcile-table" aria-label="Organization reconciliation by UTC day">
      <thead>
        <tr>
          <th scope="col">UTC day</th>
          <th scope="col">Local measured</th>
          <th scope="col">Organization</th>
          <th scope="col">Matched</th>
          <th scope="col">Unmatched external</th>
          <th scope="col">Delayed</th>
        </tr>
      </thead>
      <tbody>
        {sortedDays(days).map((day) => {
          return (
            <tr key={day.day} data-org-day={day.day} data-within-delay={String(day.within_reporting_delay)}>
              <td>
                <b>{dayLabel(day.day)}</b>
                {day.within_reporting_delay ? <span className="usage-tag">Within 24h lag</span> : null}
              </td>
              <td><DayCell tokens={Number(day.local_tokens)} emptyNote="None" detail="small" /></td>
              <td><DayCell tokens={Number(day.org_tokens)} emptyNote="None" detail="small" /></td>
              <td><DayCell {...bucketCellProps(day.matched, "None")} detail="small" /></td>
              <td><DayCell {...bucketCellProps(day.unmatched_external, "No external use")} detail="small" /></td>
              <td><DayCell {...bucketCellProps(day.delayed, "No delayed use")} detail="small" /></td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function OrgDayCards({ days }: { days: readonly OrgReconciliationDay[] }) {
  return (
    <div className="org-day-list">
      {sortedDays(days).map((day) => {
        return (
          <div className="org-day-card" key={day.day} data-org-day={day.day} data-within-delay={String(day.within_reporting_delay)}>
            <div className="org-day-head">
              <b>{dayLabel(day.day)}</b>
              {day.within_reporting_delay ? <span className="usage-tag">Within 24h lag</span> : null}
            </div>
            <div className="org-day-grid">
              <div>
                <small>Local measured</small>
                <DayCell tokens={Number(day.local_tokens)} emptyNote="None" detail="em" />
              </div>
              <div>
                <small>Organization</small>
                <DayCell tokens={Number(day.org_tokens)} emptyNote="None" detail="em" />
              </div>
              <div>
                <small>Matched</small>
                <DayCell {...bucketCellProps(day.matched, "None")} detail="em" />
              </div>
              <div>
                <small>Unmatched external</small>
                <DayCell {...bucketCellProps(day.unmatched_external, "No external use")} detail="em" />
              </div>
              <div>
                <small>Delayed</small>
                <DayCell {...bucketCellProps(day.delayed, "No delayed use")} detail="em" />
              </div>
            </div>
          </div>
        );
      })}
    </div>
  );
}

function Caveat({ text }: { text: string }) {
  return (
    <li>
      {text.split("`").map((part, at) => (at % 2 === 1 ? <code key={at}>{part}</code> : part))}
    </li>
  );
}

export function ConnectedOrg({ connection, org, providers, onUpdateKey, onDisconnect }: {
  connection: OrgBillingConnection;
  org: OrgBillingController;
  providers: readonly OrgBillingProviderSupport[];
  onUpdateKey(): void;
  onDisconnect(): void;
}) {
  const narrow = useMediaQuery("(max-width: 520px)");
  const provider = connection.provider;
  const label = orgProviderLabel(provider);
  const report = org.reports[provider];
  const issue = org.reconcileErrors[provider];
  const busy = org.reconciling.includes(provider);
  const issueView = issue ? reconcileIssueView(issue, provider, providers) : null;
  const shown = report && issue?.code !== "unsupported_provider" ? report : undefined;
  const lastSynced = shown?.reconciled_at ?? connection.last_synced_at;
  const connectedMeta = connection.connected_at ? `Connected ${formatUtcDate(connection.connected_at)} · ${formatUtcTime(connection.connected_at)}` : null;
  const window = shown ? formatUtcDayWindow(shown.since, shown.until) : null;
  return (
    <section
      className="org-section"
      aria-label="Organization reporting"
      data-org-billing="connected"
      data-org-status="connected"
      data-org-provider={provider}
      data-org-org-id={connection.org_id}
      data-org-label={connection.label}
      aria-busy={busy || undefined}
    >
      <div className="org-head">
        <h3>Organization reporting</h3>
        <span className="pill org-pill-good">Connected</span>
        <span className="grow" />
        <Button small data-org-reconcile busy={busy} onClick={() => void org.reconcile(provider)}>Reconcile again</Button>
        <Button small tone="danger" data-org-disconnect onClick={onDisconnect}>Disconnect</Button>
      </div>
      <p className="org-sub">
        {connection.label || label}
        {connection.org_id ? <> · <code>{connection.org_id}</code></> : null}
        {connectedMeta ? ` · ${connectedMeta}` : null}
        {lastSynced ? ` · Last synced ${formatUtcTime(lastSynced)}` : null}
        {" · Admin API key stored in the system keychain under Orbyn’s org-billing namespace."}
      </p>
      {issue && issueView ? (
        <div className="usage-callout usage-callout-alert" role="alert">
          <p>{issueView.message}</p>
          {issueView.action ? (
            <div className="org-actions">
              {issueView.action === "update" ? (
                <Button small onClick={onUpdateKey}>Update Admin API key</Button>
              ) : (
                <Button small busy={busy} onClick={() => void org.reconcile(provider)}>Retry</Button>
              )}
            </div>
          ) : null}
        </div>
      ) : null}
      {!report && busy && !issue ? <p className="org-sub" role="status">Reconciling organization statements…</p> : null}
      {shown ? (
        <>
          <p className="org-sub">Window {window} UTC · Reconciled {formatUtcTime(shown.reconciled_at)} · Windows snap to UTC days; provider reporting can lag by up to 24 hours.</p>
          <OrgBuckets report={shown} />
          <h3 className="usage-reading-h">By UTC day</h3>
          {narrow ? <OrgDayCards days={shown.days} /> : <OrgDayTable days={shown.days} />}
          <details className="org-unsupported">
            <summary>Reconciliation breakdown &amp; caveats</summary>
            <OrgFacts report={shown} />
            {shown.caveats.length > 0 ? (
              <div className="usage-callout org-caveats">
                <b>Caveats</b>
                <ul className="org-key-list">
                  {shown.caveats.map((caveat) => <Caveat key={caveat} text={caveat} />)}
                </ul>
              </div>
            ) : null}
          </details>
        </>
      ) : null}
    </section>
  );
}
