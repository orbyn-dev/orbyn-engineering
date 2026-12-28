import { useMemo, useState } from "react";
import type { ModelUsage, UsageReport } from "../../api/types";
import { NativeButton } from "../../ui/native";
import { UsageChart } from "./UsageChart";
import { UsageDevices } from "./UsageDevices";
import {
  CANONICAL_USAGE_PROVIDERS,
  TIER_LABELS,
  USAGE_CHART_COLORS,
  formatBilledCents,
  formatPercent,
  formatUsd,
  hasOtherCurrency,
  modelCost,
  modelTrend,
  usageTotals,
  type UsageDays,
} from "./usageModel";
import { formatTokens } from "../../lib/format";
import { ReadingTag, Segment, ShareBar, Sparkline, Stat, UsageDisclosure, hitText, perMillion } from "./UsageParts";
import { ModelPriceDialog } from "./ModelPriceDialog";
import { cacheHitOf, costByCurrency, formatCost, formatCount, formatHit } from "./usageReadings";

function displayCost(models: readonly ModelUsage[], dollars: number | null) {
  if (!models.some(hasOtherCurrency)) return dollars === null ? "Unpriced" : formatUsd(dollars);
  return costByCurrency(models)
    .filter((row) => row.estimated !== null || row.reported !== null)
    .map((row) => formatCost((row.estimated ?? 0) + (row.reported ?? 0), row.currency))
    .join(" · ");
}

export function UsageView({
  report,
  metric,
  days,
  only,
  selectedDevice,
  now,
  nameOf,
  embedded,
  onSaved,
  onSelectDevice,
  onSelectProvider,
}: {
  report: UsageReport;
  metric: "cost" | "tokens";
  days: UsageDays;
  only: string | null;
  selectedDevice?: string;
  now?: number;
  nameOf(engine: string): string;
  /** Hide duplicate KPI strip and inactive provider chip wall when embedded under a reading header. */
  embedded?: boolean;
  /** A price or alias changed, so the report does too. */
  onSaved(): void;
  onSelectDevice?(device: string): void;
  onSelectProvider?(engine: string | null): void;
}) {
  const totals = useMemo(
    () => usageTotals(report.engines.filter((engine) => !only || engine.engine === only), days, now === undefined ? new Date() : new Date(now)),
    [report, days, only, now],
  );
  const [breakdown, setBreakdown] = useState<"model" | "time">("model");
  const [pricing, setPricing] = useState<string | null>(null);
  const colorOf = (engine: string) => {
    const at = report.engines.findIndex((entry) => entry.engine === engine);
    return USAGE_CHART_COLORS[(at >= 0 ? at : 0) % USAGE_CHART_COLORS.length] ?? "var(--color-text)";
  };
  const activeSet = useMemo(() => new Set(totals.engines.map((e) => e.engine)), [totals.engines]);
  const inactiveIds = useMemo(() => {
    const seen = new Set<string>();
    const ids: string[] = [];
    for (const provider of CANONICAL_USAGE_PROVIDERS) {
      if (!activeSet.has(provider.id) && !seen.has(provider.id)) {
        seen.add(provider.id);
        ids.push(provider.id);
      }
    }
    for (const entry of report.engines) {
      if (!activeSet.has(entry.engine) && !seen.has(entry.engine)) {
        seen.add(entry.engine);
        ids.push(entry.engine);
      }
    }
    return ids;
  }, [report.engines, activeSet]);
  const devicesPanel =
    report.devices && report.devices.length > 0 && onSelectDevice ? (
      <UsageDevices
        devices={report.devices}
        selectedDevice={selectedDevice ?? "all"}
        metric={metric}
        now={now ?? Date.now()}
        nameOf={nameOf}
        onSelectDevice={onSelectDevice}
      />
    ) : null;
  if (totals.engines.length === 0) {
    return (
      <div className="usage-body">
        <p className="usage-note">
          {only !== null ? (
            <>
              No usage for {nameOf(only)} in this period.{" "}
              {onSelectProvider ? (
                <NativeButton size="sm" variant="secondary" onClick={() => onSelectProvider(null)}>
                  Show all providers
                </NativeButton>
              ) : null}
            </>
          ) : (
            "No usage in this period."
          )}
        </p>
        {devicesPanel}
      </div>
    );
  }
  const models = totals.engines.flatMap((engine) => engine.models).sort((a, b) => b.tokens - a.tokens);
  const otherCurrencies = models.some(hasOtherCurrency);
  const chartTitle = metric === "tokens" ? "Daily processed tokens"
    : otherCurrencies || models.some((model) => model.reported_cost != null) ? "Daily USD cost" : "Daily estimated cost";
  const chart = days > 1 && (metric === "tokens" || totals.cost !== null);
  const cachedShare = totals.cached + totals.input > 0 ? totals.cached / (totals.cached + totals.input) : null;
  const tokensTile = { label: "Processed tokens", value: formatTokens(totals.tokens) };
  const costTile = {
    label: "Estimated cost",
    value: displayCost(models, totals.cost),
    note: `API estimate${totals.unpriced && totals.cost !== null ? ", some usage is unpriced" : ""}`,
  };
  const dated = [...totals.dates].reverse().filter((date) => totals.engines.some((engine) => engine.daily.has(date)));
  return (
    <div className="usage-body">
      {!embedded ? (
        <>
          <section className="usage-tiles" aria-label="Totals">
            <Stat {...tokensTile} />
            <Stat {...costTile} />
            {totals.billedCents !== null || totals.billedPartial ? (
              <Stat
                label="Account statement"
                value={totals.billedPartial && (totals.billedCents ?? 0) === 0 ? "Partial read" : formatUsd((totals.billedCents ?? 0) / 100)}
                note={totals.billedPartial ? "Partial read; reported events only" : "Reported by provider"}
              />
            ) : null}
            <Stat label="Cache hits" value={cachedShare === null ? "—" : formatPercent(cachedShare)} />
          </section>
          <p className="usage-note usage-detail">
            Output {formatTokens(totals.output)} · Cached input {formatTokens(totals.cached)} · Uncached input {formatTokens(totals.input)}
          </p>
        </>
      ) : null}
      {otherCurrencies && metric === "cost" ? (
        <p className="usage-note">Charts and cost splits show known USD amounts. Provider and model totals keep currencies separate.</p>
      ) : null}
      <section className="usage-cols">
        {chart ? (
          <div className="usage-plot">
            <h2>{chartTitle}</h2>
            <UsageChart
              title={chartTitle}
              engines={totals.engines}
              dates={totals.dates}
              colorOf={colorOf}
              nameOf={nameOf}
              metric={metric}
            />
          </div>
        ) : null}
        <div className="usage-summary">
          <h2>Providers</h2>
          {totals.engines.length > 1 ? (
            <ShareBar engines={totals.engines} metric={metric} colorOf={colorOf} nameOf={nameOf} />
          ) : null}
          {totals.engines.map((engine) => {
            const share = totals.tokens > 0 ? engine.tokens / totals.tokens : 0;
            const billedLabel = engine.billedPartial
              ? engine.billedCents === null || engine.billedCents === 0
                ? "partial read"
                : `${formatBilledCents(engine.billedCents)} · partial`
              : formatBilledCents(engine.billedCents);
            return (
              <div key={engine.engine} className="usage-engine">
                <div>
                  <span>
                    <span className="usage-dot" style={{ background: colorOf(engine.engine) }} />
                    {nameOf(engine.engine)}
                  </span>
                  <strong>{metric === "cost" ? displayCost(engine.models, engine.cost) : formatTokens(engine.tokens)}</strong>
                </div>
                <span className="usage-share">
                  {metric === "cost"
                    ? `${formatTokens(engine.tokens)} tokens${billedLabel ? ` · ${billedLabel}` : ""}`
                    : `${formatPercent(share)} of tokens · ${displayCost(engine.models, engine.cost)}${billedLabel ? ` · ${billedLabel}` : ""}`}
                </span>
              </div>
            );
          })}
          {!embedded && !only && inactiveIds.length > 0 ? (
            <div className="usage-zero-providers">
              <p className="usage-note">Other supported providers with no usage in this period</p>
              <div className="usage-provider-chips">
                {inactiveIds.map((id) => (
                  <button
                    key={id}
                    type="button"
                    className="usage-provider-chip"
                    onClick={() => onSelectProvider?.(id)}
                  >
                    <span>{nameOf(id)}</span>
                    <span>0</span>
                  </button>
                ))}
              </div>
            </div>
          ) : null}
        </div>
      </section>
      {devicesPanel}
      {metric === "cost" ? (
        <section className="usage-section" aria-label="Cost split">
          <h2>Cost by token type</h2>
          {totals.costSplit ? (
            <div className="usage-stats">
              <Stat label="Uncached input" value={formatUsd(totals.costSplit.input)} />
              <Stat label="Output" value={formatUsd(totals.costSplit.output)} />
              <Stat label="Cached input" value={formatUsd(totals.costSplit.cache_read)} />
              <Stat label="Cache write" value={formatUsd(totals.costSplit.cache_write)} />
            </div>
          ) : (
            <p className="usage-note">{otherCurrencies ? "No USD cost split available." : "No model in this period has a price."}</p>
          )}
          <h2>Cost by tier</h2>
          {totals.tiers.some((tier) => tier.tier !== "standard" && tier.unpricedTokens > 0) ? (
            <p className="usage-note" role="note">
              A price without a tier now covers the standard tier only. Set a price for each other tier from its model.
            </p>
          ) : null}
          <div className="usage-stats">
            {totals.tiers.map((tier) => (
              <Stat
                key={tier.tier}
                label={`${TIER_LABELS[tier.tier] ?? tier.tier} · ${formatTokens(tier.tokens)} tokens`}
                value={
                  tier.cost === null
                    ? otherCurrencies ? "USD unavailable" : "Unpriced"
                    : `${formatUsd(tier.cost)}${tier.unpricedTokens > 0 ? ` + ${formatTokens(tier.unpricedTokens)} unpriced` : ""}`
                }
              />
            ))}
          </div>
        </section>
      ) : null}
      <section className="usage-section">
        <div className="usage-section-head">
          <h2>Breakdown</h2>
          <Segment
            label="Usage breakdown"
            value={breakdown}
            options={[
              { value: "model", label: "Model" },
              { value: "time", label: "Day" },
            ]}
            onChange={setBreakdown}
          />
        </div>
        <div className="usage-table">
          {breakdown === "model" ? (
            <table>
              <thead>
                <tr>
                  <th>Model</th>
                  <th>Cost</th>
                  <th>Per million</th>
                  <th>Cache hit</th>
                  <th>Trend</th>
                  <th>Share</th>
                  <th>Tokens</th>
                </tr>
              </thead>
              <tbody>
                {models.map((model, index) => (
                  // Two accounts can share one provider and model; the index keeps the mock's merged
                  // codex rows (and any real same-name pair) distinct without hiding either.
                  <tr key={`${model.engine}:${model.model}:${index}`}>
                    <td>
                      <button type="button" className="text-action" aria-label={`Set price for ${model.model}`} onClick={() => setPricing(model.model)}>
                        {model.model}
                      </button>
                    </td>
                    <td>{displayCost([model], modelCost(model))}</td>
                    <td>{perMillion(model)}</td>
                    <td>{hitText(model)}</td>
                    <td>
                      <Sparkline values={modelTrend(model, totals.dates)} label={`${model.model} daily tokens`} />
                    </td>
                    <td>{formatPercent(totals.tokens > 0 ? model.tokens / totals.tokens : 0)}</td>
                    <td>{formatTokens(model.tokens)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <table>
              <thead>
                <tr>
                  <th>Day</th>
                  {totals.engines.map((engine) => (
                    <th key={engine.engine}>{nameOf(engine.engine)}</th>
                  ))}
                  <th>Tokens</th>
                </tr>
              </thead>
              <tbody>
                {dated.map((date) => (
                  <tr key={date}>
                    <td>{date}</td>
                    {totals.engines.map((engine) => (
                      <td key={engine.engine}>{formatTokens(engine.daily.get(date) ?? 0)}</td>
                    ))}
                    <td>
                      {formatTokens(totals.engines.reduce((sum, engine) => sum + (engine.daily.get(date) ?? 0), 0))}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      </section>
      {pricing ? <ModelPriceDialog model={pricing} onClose={() => setPricing(null)} onSaved={onSaved} /> : null}
    </div>
  );
}

// ---------------------------------------------------------------- Accounts breakdown (usage-accounts)
// Exported from UsageView so the Tokens overview can render it without widening the usage feature's flat file set.

type Engine = UsageReport["engines"][number];
type AccountUsage = NonNullable<Engine["accounts"]>[number];

/** Accounts visible per engine before the list folds; models and coverage notes fold at the row. */
export const ACCOUNT_LIMIT = 4;
export const MODEL_LIMIT = 3;

export interface CostLine {
  currency: string;
  estimated: number | null;
  reported: number | null;
}

type CostSource = Pick<
  AccountUsage,
  "costs_by_currency" | "cost_currency" | "estimated_cost" | "reported_cost" | "reported_currency"
>;

/** Cost lines by currency. Currencies are never added together; absent evidence is not zero. */
export function costLines(account: CostSource): CostLine[] {
  const lines: CostLine[] = [];
  const merge = (currency: string, estimated: number | null, reported: number | null) => {
    const code = currency.trim().toUpperCase() || "USD";
    const line = lines.find((entry) => entry.currency === code);
    if (line) {
      if (estimated !== null) line.estimated = estimated;
      if (reported !== null) line.reported = reported;
      return;
    }
    if (estimated !== null || reported !== null) lines.push({ currency: code, estimated, reported });
  };
  for (const entry of account.costs_by_currency ?? []) {
    merge(entry.currency, entry.estimated_cost ?? null, entry.reported_cost ?? null);
  }
  // Older payloads carry the aggregate fields without a currency list.
  if (lines.length === 0) {
    merge(account.cost_currency ?? "USD", account.estimated_cost ?? null, null);
    merge(account.reported_currency ?? account.cost_currency ?? "USD", null, account.reported_cost ?? null);
  }
  return lines.sort((a, b) => a.currency.localeCompare(b.currency));
}

function accountLabel(account: string): string {
  return account.trim() === "" ? "Default account" : account;
}

type UsageRowCellsSource = CostSource & Pick<
  AccountUsage,
  "tokens" | "input_tokens" | "output_tokens" | "reasoning_tokens" | "unknown_tokens" | "cache_read_tokens" | "cache_write_tokens" | "unpriced_tokens"
>;

export function UsageTokenCacheCostCells({ row }: { row: UsageRowCellsSource }) {
  const hit = cacheHitOf(row.input_tokens, row.cache_read_tokens, row.cache_write_tokens);
  const lines = costLines(row);
  const unpriced = row.unpriced_tokens ?? 0;
  return (
    <>
      <td>
        <b>{formatCount(row.tokens)}</b>
        <small>Input {formatCount(row.input_tokens)} · Output {formatCount(row.output_tokens)}</small>
        {row.reasoning_tokens > 0 ? (
          <small>{formatCount(row.reasoning_tokens)} reasoning · included in output, not added again</small>
        ) : null}
        {row.unknown_tokens > 0 ? (
          <small>{formatCount(row.unknown_tokens)} tokens with an unknown split · counted in total, not in input</small>
        ) : null}
      </td>
      <td>
        <b>{formatCount(row.cache_read_tokens)} read</b>
        <small>
          {hit === null ? "Cache hit Unknown" : `${formatHit(hit)} hit`}
          {row.cache_write_tokens > 0 ? ` · ${formatCount(row.cache_write_tokens)} write` : ""}
        </small>
      </td>
      <td>
        {lines.map((line) => (
          <span key={line.currency} data-currency={line.currency}>
            {line.reported !== null ? (
              <><b>{formatCost(line.reported, line.currency)}</b><small>Reported · {line.currency}</small></>
            ) : null}
            {line.estimated !== null ? (
              <><b>{formatCost(line.estimated, line.currency)}</b><small>Estimated · {line.currency}</small></>
            ) : null}
          </span>
        ))}
        {unpriced > 0 ? (
          <><ReadingTag tone="unavailable">Unpriced</ReadingTag><small>{formatCount(unpriced)} tokens with no rate or reported charge</small></>
        ) : null}
        {lines.length === 0 && unpriced === 0 ? (
          <><ReadingTag tone="unavailable">Unavailable</ReadingTag><small>No rate card or reported charge in this window</small></>
        ) : null}
      </td>
    </>
  );
}

export function UsageModelsCell({ models }: { models: readonly string[] }) {
  const shownModels = models.slice(0, MODEL_LIMIT);
  return (
    <td>
      {models.length === 0 ? (
        <><b>Unavailable</b><small>no model attribution</small></>
      ) : (
        <>
          <b>{models.length} model{models.length === 1 ? "" : "s"}</b>
          <small title={models.join(", ")} aria-label={`Models: ${models.join(", ")}`}>
            {shownModels.join(", ")}{models.length > MODEL_LIMIT ? ` +${models.length - MODEL_LIMIT} more` : ""}
          </small>
        </>
      )}
    </td>
  );
}

function AccountRow({ engine, engineName, account }: { engine: Engine; engineName: string; account: AccountUsage }) {
  const accountNotes = account.coverage ?? [];
  const engineNotes = engine.coverage ?? [];
  return (
    <tr data-engine={engine.engine} data-account={account.account}>
      <td>
        <b>{accountLabel(account.account)}</b>
        <small>{engineName} account</small>
      </td>
      <UsageTokenCacheCostCells row={account} />
      <UsageModelsCell models={account.models ?? []} />
      <td>
        {accountNotes.length > 0 ? (
          <>
            <ReadingTag tone="unknown">Coverage</ReadingTag>
            <small title={accountNotes.join(" ")}>
              {accountNotes[0]}{accountNotes.length > 1 ? ` +${accountNotes.length - 1} more` : ""}
            </small>
          </>
        ) : engineNotes.length > 0 ? (
          <>
            <ReadingTag tone="unknown">Engine notes</ReadingTag>
            <small title={engineNotes.join(" ")}>
              {engineNotes.length} engine note{engineNotes.length === 1 ? "" : "s"} · see Coverage &amp; partial history
            </small>
          </>
        ) : (
          <span>—</span>
        )}
      </td>
    </tr>
  );
}

/**
 * Accounts breakdown (usage-accounts): tokens and cost by provider account inside each engine
 * family. Accounts are never combined across engines or currencies; an absent price stays
 * Unpriced or Unavailable, a real zero stays $0.00, and account coverage notes stay per account
 * until folded. Rendered inside the Tokens overview; it is a breakdown, not a fifth reading.
 */
export function UsageAccounts({
  report,
  only,
  nameOf,
}: {
  report: UsageReport;
  only: string | null;
  nameOf(engine: string): string;
}) {
  const [open, setOpen] = useState<ReadonlySet<string>>(() => new Set());
  const engines = report.engines.filter((engine) => engine.status !== "no_history" && (!only || engine.engine === only));
  const withAccounts = engines.filter((engine) => (engine.accounts ?? []).length > 0);
  const allAccounts = withAccounts.flatMap((engine) => engine.accounts ?? []);
  const toggle = (engine: string) =>
    setOpen((previous) => {
      const next = new Set(previous);
      if (next.has(engine)) next.delete(engine);
      else next.add(engine);
      return next;
    });
  return (
    <section className="usage-section" id="usage-accounts" aria-label="Accounts" data-usage-accounts="true">
      <UsageDisclosure
        summary="Accounts"
        meta={withAccounts.length > 0 ? `${allAccounts.length} account${allAccounts.length === 1 ? "" : "s"}` : undefined}
      >
        <p className="usage-reading-sub">
          Tokens and cost by provider account. Each engine family keeps its accounts apart; accounts are never combined across providers or currencies.
        </p>
        {engines.length === 0 || withAccounts.length === 0 ? (
          <p className="usage-note">
            No account breakdown is reported for this scope. Accounts appear when a provider or stored history records them; the token and cost totals above are unchanged.
          </p>
        ) : (
          <>
            {engines.map((engine) => {
              const accounts = [...(engine.accounts ?? [])].sort(
                (a, b) => b.tokens - a.tokens || a.account.localeCompare(b.account),
              );
              const engineName = nameOf(engine.engine);
              const headingId = `usage-accounts-${engine.engine}`;
              const engineTokens = accounts.reduce((sum, account) => sum + account.tokens, 0);
              const modelCount = new Set(accounts.flatMap((account) => account.models ?? [])).size;
              if (accounts.length === 0) {
                return (
                  <div key={engine.engine} className="usage-section" data-engine={engine.engine}>
                    <h3 className="usage-reading-h" id={headingId}>{engineName}</h3>
                    <p className="usage-note">No account breakdown is reported for this engine.</p>
                  </div>
                );
              }
              const expanded = open.has(engine.engine);
              const visible = expanded ? accounts : accounts.slice(0, ACCOUNT_LIMIT);
              const panelId = `usage-accounts-panel-${engine.engine}`;
              return (
                <div key={engine.engine} className="usage-section" data-engine={engine.engine}>
                  <div className="usage-section-head">
                    <h3 className="usage-reading-h" id={headingId}>{engineName}</h3>
                    <span className="usage-share">
                      {formatCount(engineTokens)} tokens · {accounts.length} account{accounts.length === 1 ? "" : "s"} · {modelCount} model{modelCount === 1 ? "" : "s"}
                    </span>
                  </div>
                  <div className="usage-table usage-data-table">
                    <table aria-label={`Accounts for ${engineName}`} id={panelId}>
                      <thead>
                        <tr>
                          <th scope="col">Account</th>
                          <th scope="col">Processed tokens</th>
                          <th scope="col">Cache</th>
                          <th scope="col">Cost</th>
                          <th scope="col">Models</th>
                          <th scope="col">Coverage</th>
                        </tr>
                      </thead>
                      <tbody>
                        {visible.map((account) => (
                          <AccountRow key={account.account} engine={engine} engineName={engineName} account={account} />
                        ))}
                      </tbody>
                    </table>
                  </div>
                  {accounts.length > ACCOUNT_LIMIT ? (
                    <div className="usage-reading-controls">
                      <button
                        type="button"
                        className="usage-tab-link"
                        aria-expanded={expanded}
                        aria-controls={panelId}
                        onClick={() => toggle(engine.engine)}
                      >
                        {expanded ? "Show fewer accounts" : `Show all ${accounts.length} accounts`}
                      </button>
                    </div>
                  ) : null}
                </div>
              );
            })}
          </>
        )}
      </UsageDisclosure>
    </section>
  );
}