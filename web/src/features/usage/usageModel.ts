import type { DeviceUsageSummary, EngineBilledRead, EngineUsage, ModelUsage } from "../../api/types";
import type { TokenCosts } from "../../generated/TokenCosts";
import { readJson, writeJson } from "../../lib/storage";
import { navigate } from "../../product/state/route";

export type UsageMetric = "tokens" | "cost" | "limits" | "billing" | "session";
/** Where the Usage page keeps the person's period, reading and environment. */
export const USAGE_PREFS_KEY = "orbyn.usage.v1";
export const USAGE_PERIODS = [
  { days: 1, label: "Past 24h" },
  { days: 7, label: "7 days" },
  { days: 30, label: "30 days" },
  { days: 90, label: "90 days" },
] as const;
export type UsageDays = (typeof USAGE_PERIODS)[number]["days"];

export const modelTokens = (model: ModelUsage) =>
  model.input_tokens + model.output_tokens + model.cache_read_tokens + model.cache_write_tokens + (model.unknown_tokens ?? 0);

type Prices = Partial<Pick<ModelUsage, "cost_currency" | "reported_currency" | "estimated_cost" | "reported_cost" | "costs_by_currency">>;
type Component = "estimated_cost" | "reported_cost";

const currency = (code?: string) => code?.trim().toUpperCase() || "USD";
const valid = (amount?: number | null): amount is number => typeof amount === "number" && Number.isFinite(amount) && amount >= 0;

function sumKnown(values: Iterable<number | null>): number | null {
  let sum: number | null = null;
  for (const value of values) if (valid(value)) sum = (sum ?? 0) + value;
  return sum;
}

// Older reports omit currency codes. Inherit a code only if the parent is unambiguous.
function unit(row: Prices, key: Component): string | null {
  if (row.costs_by_currency?.length) {
    const units = new Set(row.costs_by_currency.filter((item) => valid(item[key])).map((item) => currency(item.currency)));
    if (units.size > 1) return null;
    if (units.size === 1) return [...units][0]!;
  }
  return currency(key === "estimated_cost" ? row.cost_currency : row.reported_currency);
}

// Keep completely unlabeled legacy reports in USD, but never use that default
// when the same component has conflicting labels. XXX denotes no currency.
function legacyUnit(row: EngineUsage | ModelUsage, key: Component, parent?: EngineUsage) {
  const field = key === "estimated_cost" ? "cost_currency" : "reported_currency";
  if (row[field]?.trim()) return row[field];
  const codes = new Set(row.days.flatMap((day) =>
    valid(day[key]) && day[field]?.trim() ? [currency(day[field])] : []));
  if (codes.has("USD")) {
    if ("models" in row && row.models.some((model) => unit(model, key) !== "USD" ||
      model.days.some((day) => valid(day[key]) && unit(day, key) !== "USD"))) return "XXX";
    if (parent && unit(parent, key) !== "USD") return "XXX";
  }
  if (codes.size > 1) return "XXX";
  if (codes.size === 1) return [...codes][0];
  return parent ? unit(parent, key) ?? "XXX" : undefined;
}

function resolveCurrencies(report: EngineUsage): EngineUsage {
  const engine = {
    ...report,
    cost_currency: legacyUnit(report, "estimated_cost"),
    reported_currency: legacyUnit(report, "reported_cost"),
  };
  return {
    ...engine,
    models: report.models.map((model) => ({
      ...model,
      cost_currency: legacyUnit(model, "estimated_cost", engine),
      reported_currency: legacyUnit(model, "reported_cost", engine),
    })),
  };
}

function usdPart(row: Prices, key: Component, parent?: Prices): number | null {
  if (row.costs_by_currency?.length) {
    return sumKnown(row.costs_by_currency.map((item) => currency(item.currency) === "USD" ? item[key] : null));
  }
  const amount = row[key];
  if (!valid(amount)) return null;
  const code = key === "estimated_cost" ? row.cost_currency : row.reported_currency;
  const resolved = !code?.trim() && parent ? unit(parent, key) : currency(code);
  return resolved === "USD" ? amount : null;
}

function usdCost(row: Prices): number | null {
  return sumKnown([usdPart(row, "estimated_cost"), usdPart(row, "reported_cost")]);
}

export function hasOtherCurrency(row: Prices): boolean {
  if (row.costs_by_currency?.length) {
    return row.costs_by_currency.some((item) => currency(item.currency) !== "USD" &&
      (valid(item.estimated_cost) || valid(item.reported_cost)));
  }
  return (valid(row.estimated_cost) && currency(row.cost_currency) !== "USD") ||
    (valid(row.reported_cost) && currency(row.reported_currency) !== "USD");
}

function usdSplitAvailable(model: ModelUsage): boolean {
  return unit(model, "estimated_cost") === "USD";
}

/** Daily totals can omit a mixed-currency component. Use dated model rows
 * for that component only, without counting the engine rollup twice. */
function dailyUsd(engine: EngineUsage): Map<string, number> {
  const estimates = new Map<string, number>();
  const charges = new Map<string, number>();
  for (const model of engine.models) {
    for (const day of model.days) {
      const estimate = usdPart(day, "estimated_cost", model);
      const charge = usdPart(day, "reported_cost", model);
      if (estimate !== null) estimates.set(day.date, (estimates.get(day.date) ?? 0) + estimate);
      if (charge !== null) charges.set(day.date, (charges.get(day.date) ?? 0) + charge);
    }
  }
  // Legacy daily rows may lack codes even when the models identify foreign amounts.
  const inheritEstimate = Boolean(engine.cost_currency?.trim() || engine.costs_by_currency?.some((item) => valid(item.estimated_cost)))
    || engine.models.every((model) => unit(model, "estimated_cost") === "USD");
  const inheritCharge = Boolean(engine.reported_currency?.trim() || engine.costs_by_currency?.some((item) => valid(item.reported_cost)))
    || engine.models.every((model) => unit(model, "reported_cost") === "USD");
  for (const day of engine.days) {
    const estimate = day.cost_currency?.trim() || inheritEstimate ? usdPart(day, "estimated_cost", engine) : null;
    const charge = day.reported_currency?.trim() || inheritCharge ? usdPart(day, "reported_cost", engine) : null;
    if (estimate !== null) estimates.set(day.date, estimate);
    if (charge !== null) charges.set(day.date, charge);
  }
  for (const [date, charge] of charges) estimates.set(date, (estimates.get(date) ?? 0) + charge);
  return estimates;
}

/** USD estimates and reported charges cover disjoint requests. */
export function modelCost(model: ModelUsage): number | null {
  return usdCost(model);
}

const isUnpriced = (model: ModelUsage) =>
  model.unpriced_tokens > 0 || (modelCost(model) === null && !hasOtherCurrency(model));

/** Cached input as a share of all input, or null with no input. */
export function cacheHit(model: ModelUsage): number | null {
  const input = model.input_tokens + model.cache_read_tokens + model.cache_write_tokens;
  return input > 0 ? model.cache_read_tokens / input : null;
}

/** Dollars per million priced tokens, or null when nothing is priced. */
export function costPerMillion(model: ModelUsage): number | null {
  if (hasOtherCurrency(model)) return null;
  const priced = modelTokens(model) - model.unpriced_tokens;
  const cost = modelCost(model);
  return cost === null || priced <= 0 ? null : (cost / priced) * 1e6;
}

/** One value per period day, zero where the model was idle. */
export function modelTrend(model: ModelUsage, dates: readonly string[]): number[] {
  const byDay = new Map(model.days.map((day) => [day.date, day.tokens]));
  return dates.map((date) => byDay.get(date) ?? 0);
}

export interface ModelRow extends ModelUsage {
  engine: string;
  tokens: number;
}

export interface EngineTotals {
  engine: string;
  tokens: number;
  /** Known USD subtotal, absent when no dollar price is available. */
  cost: number | null;
  /** Billed amount in cents reported by the engine's account API, when available. */
  billedCents: number | null;
  /** The account-billing read behind billedCents; null when the engine reports no read window. */
  billedRead: EngineBilledRead | null;
  /** True when the read does not cover the selected window, so billedCents is only known events. */
  billedPartial: boolean;
  unpriced: boolean;
  models: ModelRow[];
  daily: Map<string, number>;
  /** The priced part of each day; a day with nothing priced is absent. */
  dailyCost: Map<string, number>;
}

export const TIER_LABELS: Record<string, string> = {
  standard: "Standard",
  fast: "Fast",
  priority: "Priority",
  batch: "Batch",
  flex: "Flex",
  other: "Other",
};

export interface TierTotal {
  tier: string;
  tokens: number;
  /** Null when no model in this tier has a price for it. */
  cost: number | null;
  unpricedTokens: number;
}

const zeroCosts = (): TokenCosts => ({ input: 0, output: 0, cache_read: 0, cache_write: 0 });

/** Sums the priced part by token type and the tiers history records. */
export function costBreakdown(models: readonly ModelUsage[]): { split: TokenCosts | null; tiers: TierTotal[] } {
  let split: TokenCosts | null = null;
  const tiers = new Map<string, TierTotal>();
  for (const model of models) {
    if (model.cost_split && usdSplitAvailable(model)) {
      split ??= zeroCosts();
      split.input += model.cost_split.input;
      split.output += model.cost_split.output;
      split.cache_read += model.cost_split.cache_read;
      split.cache_write += model.cost_split.cache_write;
    }
    for (const tier of model.tiers) {
      const known = tiers.get(tier.tier) ?? { tier: tier.tier, tokens: 0, cost: null, unpricedTokens: 0 };
      known.tokens += tier.tokens;
      const tierEstimated = usdPart(tier, "estimated_cost", model);
      const tierReported = usdPart(tier, "reported_cost", model);
      if (tierEstimated !== null || tierReported !== null) {
        known.cost = (known.cost ?? 0) + (tierEstimated ?? 0) + (tierReported ?? 0);
      } else if (tier.estimated_cost == null && tier.reported_cost == null && !hasOtherCurrency(model)) {
        known.unpricedTokens += tier.tokens;
      }
      tiers.set(tier.tier, known);
    }
  }
  return { split, tiers: [...tiers.values()].sort((a, b) => b.tokens - a.tokens) };
}

export interface UsageTotals {
  engines: EngineTotals[];
  tokens: number;
  cost: number | null;
  /** Total billed amount in cents reported by engines that provide account billing, or null when none report it. */
  billedCents: number | null;
  /** True when any account-billing read does not cover the selected window. */
  billedPartial: boolean;
  unpriced: boolean;
  input: number;
  output: number;
  cached: number;
  cacheWrites: number;
  /** Every day in the period, oldest first. */
  dates: string[];
  /** The priced part of the cost by token type, or null when nothing is priced. */
  costSplit: TokenCosts | null;
  tiers: TierTotal[];
}

export function periodDates(days: number, today: Date): string[] {
  const dates: string[] = [];
  for (let back = days - 1; back >= 0; back -= 1) {
    const day = new Date(Date.UTC(today.getUTCFullYear(), today.getUTCMonth(), today.getUTCDate() - back));
    dates.push(day.toISOString().slice(0, 10));
  }
  return dates;
}

export function usageTotals(reports: readonly EngineUsage[], days: number, today: Date): UsageTotals {
  const engines = reports
    .filter((report) => report.status !== "no_history")
    .map(resolveCurrencies)
    .map((report): EngineTotals => {
      const models = report.models
        .map((model) => ({ ...model, engine: report.engine, tokens: modelTokens(model) }))
        .sort((a, b) => b.tokens - a.tokens);
      const prices = models.map(modelCost);
      const billedCents =
        typeof report.billed_cents === "number" && Number.isFinite(report.billed_cents) && report.billed_cents >= 0
          ? report.billed_cents
          : null;
      const billedRead = report.billed_read ?? null;
      return {
        engine: report.engine,
        tokens: models.reduce((sum, model) => sum + model.tokens, 0),
        cost: report.costs_by_currency?.length ? usdCost(report) : sumKnown(prices),
        billedCents,
        billedRead,
        billedPartial: billedRead?.complete === false,
        unpriced: models.some(isUnpriced),
        models,
        daily: new Map(report.days.map((day) => [day.date, day.tokens])),
        dailyCost: dailyUsd(report),
      };
    })
    .filter((engine) => engine.tokens > 0 || engine.billedCents !== null || engine.billedRead !== null)
    .sort((a, b) => b.tokens - a.tokens);
  const models = engines.flatMap((engine) => engine.models);
  const costs = engines.flatMap((engine) => (engine.cost === null ? [] : [engine.cost]));
  const billed = engines.flatMap((engine) => (engine.billedCents === null ? [] : [engine.billedCents]));
  const breakdown = costBreakdown(models);
  return {
    engines,
    tokens: engines.reduce((sum, engine) => sum + engine.tokens, 0),
    cost: costs.length > 0 ? costs.reduce((sum, cost) => sum + cost, 0) : null,
    billedCents: billed.length > 0 ? billed.reduce((sum, cents) => sum + cents, 0) : null,
    billedPartial: engines.some((engine) => engine.billedPartial),
    unpriced: engines.some((engine) => engine.unpriced),
    input: models.reduce((sum, model) => sum + model.input_tokens, 0),
    output: models.reduce((sum, model) => sum + model.output_tokens, 0),
    cached: models.reduce((sum, model) => sum + model.cache_read_tokens, 0),
    cacheWrites: models.reduce((sum, model) => sum + model.cache_write_tokens, 0),
    dates: periodDates(days, today),
    costSplit: breakdown.split,
    tiers: breakdown.tiers,
  };
}

export interface SpendProviderSummary {
  id: string;
  tokens: number;
  /** Total priced spend (reported + estimated) in the period, or null when unpriced. */
  cost: number | null;
  unpriced: boolean;
}

export interface UsageSpendSummary {
  /** Known USD subtotal across active engines in the period. */
  periodCost: number | null;
  /** Known USD subtotal for today (UTC), absent when unavailable. */
  dailyCost: number | null;
  otherCurrencies: boolean;
  /** Total tokens across active engines in the period. */
  totalTokens: number;
  /** Per-engine spend summary ordered by tokens descending. */
  byProvider: SpendProviderSummary[];
}

/** USD spend for the selected report. Prefer the provider currency split,
 * then model rows, falling back to daily or engine-only legacy reports. */
export function usageSpendSummary(
  reports: readonly EngineUsage[],
  _days: number,
  today: Date = new Date(),
): UsageSpendSummary {
  const todayKey = today.toISOString().slice(0, 10);
  const byProvider: SpendProviderSummary[] = [];
  const todayCosts: number[] = [];
  let otherCurrencies = false;

  for (const raw of reports) {
    if (raw.status === "no_history") continue;
    const report = resolveCurrencies(raw);
    const { models, days } = report;
    const daily = dailyUsd(report);
    const todayCost = daily.get(todayKey);
    if (todayCost !== undefined) todayCosts.push(todayCost);
    const tokens = models.reduce((sum, model) => sum + modelTokens(model), 0)
      || days.reduce((sum, day) => sum + day.tokens, 0);
    const foreign = hasOtherCurrency(report) || models.some(hasOtherCurrency) || days.some(hasOtherCurrency);
    otherCurrencies ||= foreign;
    const modelUsd = sumKnown(models.map(modelCost));
    const cost = report.costs_by_currency?.length ? usdCost(report)
      : modelUsd ?? (models.some(hasOtherCurrency) ? null : sumKnown(daily.values()) ?? usdCost(report));
    if (tokens > 0 || cost !== null || foreign) {
      const unpriced = (cost === null && !foreign) || models.some(isUnpriced);
      byProvider.push({ id: report.engine, tokens, cost, unpriced });
    }
  }

  byProvider.sort((a, b) => b.tokens - a.tokens);
  return {
    periodCost: sumKnown(byProvider.map((entry) => entry.cost)),
    dailyCost: sumKnown(todayCosts),
    totalTokens: byProvider.reduce((sum, entry) => sum + entry.tokens, 0),
    otherCurrencies,
    byProvider,
  };
}

export const formatUsd = (value: number) =>
  value.toLocaleString("en-US", { style: "currency", currency: "USD" });

/** Formats account-reported billed cents as "$12.40 billed", or null when absent/invalid. */
export function formatBilledCents(cents: number | null | undefined): string | null {
  if (typeof cents !== "number" || !Number.isFinite(cents) || cents < 0) return null;
  return `${formatUsd(cents / 100)} billed`;
}

export const formatPercent = (share: number) => `${(share * 100).toFixed(1)}%`;

/** Rounded axis steps above the largest value. */
export function axisTicks(max: number): number[] {
  if (max <= 0) return [0];
  const rough = max / 4;
  const power = 10 ** Math.floor(Math.log10(rough));
  const step = [1, 2, 2.5, 5, 10].map((unit) => unit * power).find((value) => value >= rough) ?? rough;
  const ticks: number[] = [];
  for (let value = 0; value < max + step; value += step) ticks.push(value);
  return ticks;
}

export interface Share {
  engine: string;
  value: number;
  share: number;
}

export const CANONICAL_USAGE_PROVIDERS = [
  { id: "claude", label: "Claude" },
  { id: "codex", label: "Codex" },
  { id: "muse", label: "Muse" },
  { id: "pi", label: "Pi" },
  { id: "opencode", label: "OpenCode" },
  { id: "cursor", label: "Grok Build (Cursor)" },
  { id: "kiro", label: "Kiro" },
  { id: "fx", label: "FX" },
  { id: "acp", label: "ACP" },
  { id: "antigravity", label: "Antigravity" },
  { id: "grok", label: "Grok" },
  { id: "gemini", label: "Gemini" },
] as const;

export const USAGE_CHART_COLORS = [
  "var(--color-text)",
  "var(--tint-1)",
  "var(--tint-3)",
  "var(--tint-2)",
  "var(--tint-4)",
  "var(--tint-5)",
  "var(--tint-0)",
  "var(--color-textSoft)",
  "var(--ansi-blue)",
  "var(--ansi-green)",
  "var(--color-muted)",
  "var(--color-faint)",
] as const;

const CANONICAL_PROVIDER_LABELS = new Map<string, string>(
  CANONICAL_USAGE_PROVIDERS.map((provider) => [provider.id, provider.label]),
);

export function defaultProviderLabel(id: string): string {
  return CANONICAL_PROVIDER_LABELS.get(id) ?? id;
}

export function orderedProviderIds(engines: readonly EngineUsage[]): string[] {
  const extras = new Set<string>();
  for (const engine of engines) {
    if (!CANONICAL_PROVIDER_LABELS.has(engine.engine)) extras.add(engine.engine);
  }
  return [
    ...CANONICAL_USAGE_PROVIDERS.map((provider) => provider.id),
    ...[...extras].sort(),
  ];
}

export function formatOsLabel(os: string): string {
  switch (os) {
    case "macos":
      return "macOS";
    case "windows":
      return "Windows";
    case "linux":
      return "Linux";
    default:
      return "Unknown";
  }
}

export function formatSyncAge(scannedAt: string, now: number): string {
  const parsed = Date.parse(scannedAt);
  if (Number.isNaN(parsed)) return scannedAt;
  const diff = Math.max(0, now - parsed);
  if (diff < 60_000) return "Just now";
  if (diff < 3_600_000) return `${Math.floor(diff / 60_000)}m ago`;
  if (diff < 48 * 3_600_000) {
    const hours = Math.floor(diff / 3_600_000);
    return `${hours} hour${hours === 1 ? "" : "s"} ago`;
  }
  const days = Math.floor(diff / (24 * 3_600_000));
  return `${days} day${days === 1 ? "" : "s"} ago`;
}

/** Each device's share [0..1] of total_tokens or priced total_cost. */
export function deviceShares(devices: readonly DeviceUsageSummary[], metric: "cost" | "tokens"): Map<string, number> {
  const values = devices.map((device) => ({
    id: device.device_id,
    value: metric === "cost" ? (device.total_cost ?? 0) : device.total_tokens,
  }));
  const total = values.reduce((sum, entry) => sum + entry.value, 0);
  return new Map(values.map((entry) => [entry.id, total > 0 ? entry.value / total : 0]));
}

/** Each engine's part of the tokens, or of the priced cost. Unpriced engines drop out of a cost share. */
export function engineShares(engines: readonly EngineTotals[], metric: "cost" | "tokens"): Share[] {
  const values = engines.map((engine) => ({
    engine: engine.engine,
    value: metric === "cost" ? (engine.cost ?? 0) : engine.tokens,
  }));
  const total = values.reduce((sum, entry) => sum + entry.value, 0);
  return values.filter((entry) => entry.value > 0).map((entry) => ({ ...entry, share: total > 0 ? entry.value / total : 0 }));
}

/** Opens the Usage page on its Session reading (the composer's Usage link). */
export function openUsageSession(): void {
  const saved = readJson<Record<string, unknown>>(USAGE_PREFS_KEY) ?? {};
  writeJson(USAGE_PREFS_KEY, { ...saved, metric: "session" });
  navigate({ name: "usage" });
}