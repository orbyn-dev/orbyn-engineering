/** Settings → Providers → Usage: session totals, limits, account cost and billing source kept separate with window, refresh, coverage and evidence (frame provider-usage). */
import type { EngineStatus } from "../../../../../api/types";
import { NativeButton } from "../../../../../ui/native";
import { Callout, Facts, SummaryStrip, TonePill } from "../providerReadinessUi";
import {
  formatMoney, formatProbeTime, formatTokens, relativeFrom, type MatrixEntry, type ReadinessRecord, type StatusTone,
  useProviderUsage,
} from "../providerWorkspaceData";
import type { EngineStatus as _Engine } from "../../../../../api/types";

export interface UsageAreaProps {
  engine: EngineStatus;
  matrix: MatrixEntry | null;
  record: ReadinessRecord | null;
  usage: ReturnType<typeof useProviderUsage>;
}

const BILLING: Record<string, string> = {
  subscription: "Subscription", api_key: "API key", cloud_account: "Cloud account", free_tier: "Free tier", unknown: "Unknown",
};

function resetText(iso: string | null): string | null {
  if (!iso) return null;
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return null;
  return at.toLocaleString("en-AU", { weekday: "short", hour: "2-digit", minute: "2-digit", hour12: false });
}

type Reading = { key: string; label: string; value: string; window: string; evidence: { tone: StatusTone; label: string }[] };

export function UsageArea({ engine, matrix, record, usage }: UsageAreaProps) {
  const data = usage.data;
  const billing = matrix?.billing ?? "unknown";
  const billingLabel = BILLING[billing] ?? "Unknown";
  const account = record?.account ?? engine.account ?? null;
  const loading = usage.status === "loading" && !data;
  const failed = usage.status === "error";
  const errorText = usage.error?.message ?? (failed ? "Usage couldn’t be read." : null);
  const measured = data?.measuredTokens ?? null;
  const cacheHit = data?.cacheHitPct ?? null;
  const reported = data?.reportedCost ?? null;
  const estimated = data?.estimatedCost ?? null;
  const limits = data?.limits ?? null;
  const windows = limits?.windows ?? [];
  const topWindow = windows[0] ?? null;
  const limitsValue = topWindow ? `${topWindow.used_percent}% used` : "Unavailable";
  const limitsSub = topWindow
    ? `${topWindow.label} · ${resetText(topWindow.resets_at) ? `resets ${resetText(topWindow.resets_at)} · ` : ""}Reported by provider${limits?.retained ? " · retained last good" : ""}`
    : (data?.limitsReason ?? "No provider limit report is available.");
  const measuredValue = measured !== null ? formatTokens(measured) : "Unavailable";
  const measuredSub = measured !== null
    ? `Measured tokens · ${cacheHit !== null ? `cache hit ${cacheHit}%` : "cache hit unknown"} · ${data?.modelNames.length ?? 0} model${(data?.modelNames.length ?? 0) === 1 ? "" : "s"}`
    : "No measured requests for this provider on this device in this window.";
  const costValue = reported !== null ? formatMoney(reported, data?.reportedCurrency ?? null)
    : estimated !== null ? formatMoney(estimated, data?.estimatedCurrency ?? null) : "Unavailable";
  const costSub = reported !== null
    ? `Reported charge${estimated !== null ? ` · replaces the ${formatMoney(estimated, data?.estimatedCurrency ?? null)} estimate for the same request` : ""}${data?.reportedCurrency ? ` · ${data.reportedCurrency}` : ""}`
    : estimated !== null
      ? `Estimated from a rate card · ${data?.estimatedCurrency ?? "currency unknown"}. A zero charge is different from missing pricing.`
      : "No reported charge and no rate-card estimate are available.";
  const costEvidence: { tone: StatusTone; label: string }[] = [
    ...(reported !== null ? [{ tone: "good" as const, label: "Reported" }] : []),
    ...(estimated !== null ? [{ tone: "wait" as const, label: "Estimated" }] : []),
    ...(reported === null && estimated === null ? [{ tone: "muted" as const, label: "Unavailable" }] : []),
  ];
  const answered = (measured !== null ? 1 : 0) + (limits !== null ? 1 : 0);
  const windowLabel = data?.windowLabel ?? "Last 7 days";
  const deviceWindow = `This device${data?.deviceName ? ` · ${data.deviceName}` : ""}`;
  const readings: Reading[] = [
    {
      key: "session", label: "Session totals",
      value: measured !== null ? `${formatTokens(measured)} tokens${cacheHit !== null ? ` · ${cacheHit}% cache hit` : ""}` : "Unavailable",
      window: deviceWindow,
      evidence: measured !== null ? [{ tone: "good", label: "Measured" }] : [{ tone: "muted", label: "Unavailable" }],
    },
    {
      key: "limits", label: "Limits",
      value: windows.length > 0 ? windows.map((entry) => `${entry.label} ${entry.used_percent}% used`).join(" · ") : `Unavailable — ${data?.limitsReason ?? "no report"}`,
      window: "Provider window",
      evidence: windows.length > 0 ? [{ tone: "good", label: "Reported" }] : [{ tone: "muted", label: "Unavailable" }],
    },
    {
      key: "cost", label: "Account cost",
      value: reported !== null && estimated !== null
        ? `${formatMoney(reported, data?.reportedCurrency ?? null)} reported · ${formatMoney(estimated, data?.estimatedCurrency ?? null)} estimated`
        : costValue,
      window: "Provider request + rate card",
      evidence: costEvidence,
    },
    {
      key: "billing", label: "Billing source",
      value: `${billingLabel}${reported !== null ? " · provider-reported charges" : estimated !== null ? " · rate-card estimate" : " · no cost evidence"}`,
      window: windowLabel,
      evidence: [{ tone: billing === "unknown" ? "muted" : "good", label: billing === "unknown" ? "Unknown" : "Declared" }],
    },
  ];
  const noClaims = billing === "unknown" && measured === null && reported === null && estimated === null;
  return (
    <div className="pw-usage">
      <SummaryStrip>
        <span>Account <b>{account ?? "—"}</b></span>
        <span>Reporting window <b>{windowLabel}</b></span>
        <span>Last refresh <b>{data ? `${formatProbeTime(data.scannedAt)}${relativeFrom(data.scannedAt) ? ` · ${relativeFrom(data.scannedAt)}` : ""}` : "—"}</b></span>
        <span>Coverage <b>{answered} of 2 readings</b></span>
      </SummaryStrip>
      {loading ? <p className="pw-muted" role="status">Reading usage…</p> : null}
      {usage.refreshing && data ? <p className="pw-muted" role="status">Refreshing usage…</p> : null}
      {failed && errorText ? (
        <Callout title="Usage couldn’t be read" tone="alert" role="alert" actions={<NativeButton size="sm" onClick={usage.refresh}>Retry</NativeButton>}>
          <p>{errorText}{data ? " Last good figures are kept with their timestamps." : " Nothing is shown as zero."}</p>
        </Callout>
      ) : null}
      {data ? (
        <>
          <div className="pw-stat-grid">
            <div className="pw-stat">
              <small>Session totals · this account, this device</small>
              <b>{measuredValue}</b>
              <span>{measuredSub}</span>
              <TonePill tone={measured !== null ? "good" : "muted"} label={measured !== null ? "Measured" : "Unavailable"} />
            </div>
            <div className="pw-stat">
              <small>Limits · provider window</small>
              <b>{limitsValue}</b>
              <span>{limitsSub}</span>
              <TonePill tone={topWindow ? "good" : "muted"} label={topWindow ? "Reported" : "Unavailable"} />
            </div>
            <div className="pw-stat">
              <small>Account cost</small>
              <b>{costValue}</b>
              <span>{costSub}</span>
              <span className="pw-stat-tags">{costEvidence.map((tag) => <TonePill key={tag.label} tone={tag.tone} label={tag.label} />)}</span>
            </div>
            <div className="pw-stat">
              <small>Billing source</small>
              <b>{billingLabel}</b>
              <span>{reported !== null ? "Provider-reported · credits and taxes not supplied" : estimated !== null ? "Estimated from a rate card · credits and taxes not supplied" : "No billing evidence in this window"}</span>
              <TonePill tone={billing === "unknown" ? "muted" : "good"} label={billing === "unknown" ? "Unknown" : "Declared"} />
            </div>
          </div>
          <div className="pw-table-wrap">
            <table className="pw-table pw-usage-table" aria-label="Usage readings">
              <thead>
                <tr><th scope="col">Reading</th><th scope="col">Value</th><th scope="col">Window</th><th scope="col">Evidence</th></tr>
              </thead>
              <tbody>
                {readings.map((reading) => (
                  <tr key={reading.key}>
                    <th scope="row"><b>{reading.label}</b></th>
                    <td>{reading.value}</td>
                    <td>{reading.window}</td>
                    <td><span className="pw-tags">{reading.evidence.map((tag) => <TonePill key={tag.label} tone={tag.tone} label={tag.label} />)}</span></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {data.coverage.length > 0 ? (
            <Callout title="Coverage caveats">
              <ul className="pw-key-list">{data.coverage.map((line) => <li key={line}>{line}</li>)}</ul>
            </Callout>
          ) : null}
          {data.unknownTokens > 0 || data.unpricedTokens > 0 ? (
            <p className="pw-muted">
              {data.unknownTokens > 0 ? `${formatTokens(data.unknownTokens)} tokens have an unknown split (never counted as input). ` : ""}
              {data.unpricedTokens > 0 ? `${formatTokens(data.unpricedTokens)} tokens are unpriced (not zero cost).` : ""}
            </p>
          ) : null}
        </>
      ) : null}
      {noClaims ? (
        <Callout title="No cost or usage claims" tone="warn">
          <p>
            Billing mode is unknown, so Orbyn shows no cost estimates and no rate card. Token counts are Unavailable, not zero. A
            provider with no such route says so rather than rendering a blank row.
          </p>
        </Callout>
      ) : null}
      <Callout
        title="Four separate readings"
        actions={<a className="pw-link-button" href="#/usage">Open full Usage</a>}
      >
        <p>
          Session tokens, limits, account cost and billing source keep their own windows and evidence. Never convert context
          occupancy into spend, add a provider statement to a local estimate, or infer remaining allowance from token totals.
        </p>
      </Callout>
      <Callout title="Unknown, estimated and unavailable">
        <p>
          A zero charge is not missing pricing. An endpoint that returns no usage shows Unavailable, not zero. Rate provenance and
          coverage are shown on Cost; provider reconciliation stays on Account billing. Limits come from the provider’s own report and
          are never derived from token totals.
        </p>
      </Callout>
      <Facts items={[
        ["Provider", engine.name],
        ["Account", account ?? "—"],
        ["Billing mode", billingLabel],
        ["Window", windowLabel],
        ["Last refresh", data ? formatProbeTime(data.scannedAt) : "—"],
        ["Limits", windows.length > 0 ? `${windows.length} window${windows.length === 1 ? "" : "s"} reported` : "Unavailable"],
      ]} />
    </div>
  );
}
