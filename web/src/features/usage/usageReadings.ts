import type { EngineUsage, ModelUsage, UsageRequestPage, UsageRequestRow } from "../../api/types";
import type { UsageDays } from "./usageModel";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] as const;

/** The reporting window as a person reads it: `8–14 Dec 2026`, or `30 Nov – 6 Dec 2026` across a month. */
export function formatWindow(days: UsageDays, now: number): string {
  const end = new Date(now);
  const start = new Date(now);
  start.setUTCDate(start.getUTCDate() - (days - 1));
  const sameYear = start.getUTCFullYear() === end.getUTCFullYear();
  const sameMonth = sameYear && start.getUTCMonth() === end.getUTCMonth();
  const endText = `${end.getUTCDate()} ${MONTHS[end.getUTCMonth()]} ${end.getUTCFullYear()}`;
  if (sameMonth) return `${start.getUTCDate()}–${endText}`;
  const startText = `${start.getUTCDate()} ${MONTHS[start.getUTCMonth()]}${sameYear ? "" : ` ${start.getUTCFullYear()}`}`;
  return `${startText} – ${endText}`;
}

/** A scan timestamp as a local clock time, or the raw value when it cannot be read. */
export function formatClock(iso: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  return at.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
}

/** Money with enough precision for per-request costs: `$0.0022`, `$0.0020`, `$12.00`. */
export function formatCost(value: number | null | undefined, currency = "USD"): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "Unavailable";
  const code = currency.trim().toUpperCase() || "USD";
  const digits = Math.abs(value) >= 0.01 || value === 0 ? 2 : 4;
  try {
    return new Intl.NumberFormat("en-US", {
      style: "currency",
      currency: code,
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
    }).format(value);
  } catch {
    return `${value.toFixed(digits)} ${code}`;
  }
}

/** Cache hit = cache reads ÷ (uncached input + cache reads + cache writes); null when unknown. */
export function cacheHitOf(uncached: number | null, cacheRead: number | null, cacheWrite: number | null): number | null {
  if (uncached === null || cacheRead === null || cacheWrite === null) return null;
  const input = uncached + cacheRead + cacheWrite;
  return input > 0 ? cacheRead / input : null;
}

/** Cache hit as the frame writes it: `60%` for a whole percent, `85.87%` otherwise. */
export function formatHit(share: number | null): string {
  if (share === null) return "Unknown";
  const percent = share * 100;
  return Number.isInteger(percent) ? `${percent}%` : `${percent.toFixed(2)}%`;
}

export interface CostTotal {
  currency: string;
  tokens: number;
  estimated: number | null;
  reported: number | null;
}

/** Token counts as the usage frames write them: `1,200`, `5,800,000` (full integers, no K/M rounding). */
export function formatCount(value: number): string {
  return Math.round(value).toLocaleString("en-US");
}

/** Cost totals by currency, never added across currencies. Models carry their own split. */
export function costByCurrency(models: readonly ModelUsage[]): CostTotal[] {
  const totals = new Map<string, CostTotal>();
  const slot = (currency: string) => {
    const key = currency.trim().toUpperCase() || "USD";
    let entry = totals.get(key);
    if (!entry) {
      entry = { currency: key, tokens: 0, estimated: null, reported: null };
      totals.set(key, entry);
    }
    return entry;
  };
  for (const model of models) {
    const rows = model.costs_by_currency ?? [];
    if (rows.length > 0) {
      for (const row of rows) {
        const entry = slot(row.currency);
        if (typeof row.estimated_cost === "number") entry.estimated = (entry.estimated ?? 0) + row.estimated_cost;
        if (typeof row.reported_cost === "number") entry.reported = (entry.reported ?? 0) + row.reported_cost;
        entry.tokens += row.tokens;
      }
      continue;
    }
    // Older payloads carry one cost and no currency list; treat it as USD.
    const estimated = model.estimated_cost;
    const reported = model.reported_cost ?? null;
    if (estimated === null && reported === null) continue;
    const entry = slot(reported !== null ? model.reported_currency ?? "USD" : model.cost_currency ?? "USD");
    if (estimated !== null) {
      const target = slot(model.cost_currency ?? "USD");
      target.estimated = (target.estimated ?? 0) + estimated;
    }
    if (reported !== null) entry.reported = (entry.reported ?? 0) + reported;
    entry.tokens += model.input_tokens + model.output_tokens + model.cache_read_tokens + model.cache_write_tokens + (model.unknown_tokens ?? 0);
  }
  return [...totals.values()].sort((left, right) => {
    const leftPriced = left.estimated !== null || left.reported !== null;
    const rightPriced = right.estimated !== null || right.reported !== null;
    if (leftPriced !== rightPriced) return leftPriced ? -1 : 1;
    return right.tokens - left.tokens || left.currency.localeCompare(right.currency);
  });
}

export interface SplitField {
  value: number | null;
  unknown: number;
}

export interface RequestEvidence {
  hasRequests: boolean;
  requests: number;
  uncached: SplitField;
  cacheRead: SplitField;
  cacheWrite: SplitField;
  prompt: SplitField;
  reasoning: SplitField;
}

function splitField(rows: readonly UsageRequestRow[], pick: (row: UsageRequestRow) => number | null | undefined): SplitField {
  let value = 0;
  let known = 0;
  let unknown = 0;
  for (const row of rows) {
    const count = pick(row);
    if (count === null || count === undefined) unknown += 1;
    else {
      known += 1;
      value += count;
    }
  }
  return { value: known > 0 ? value : null, unknown };
}

/** What the request rows prove about each counter: a sum of what was reported and how many requests left it unknown. */
export function requestEvidence(requests: UsageRequestPage | null, only: string | null): RequestEvidence {
  const rows = (requests?.requests ?? []).filter((row) => row.operation === "billable" && (!only || row.harness === only));
  return {
    hasRequests: rows.length > 0,
    requests: rows.length,
    uncached: splitField(rows, (row) => row.input_tokens),
    cacheRead: splitField(rows, (row) => row.cache_read_tokens),
    cacheWrite: splitField(rows, (row) => row.cache_write_tokens),
    prompt: splitField(rows, (row) => row.prompt_tokens),
    reasoning: splitField(rows, (row) => row.reasoning_tokens),
  };
}

/** Coverage notes for the selected scope, deduplicated. */
export function coverageNotes(engines: readonly EngineUsage[], requests: UsageRequestPage | null, only: string | null): string[] {
  const notes = new Set<string>();
  for (const engine of engines) {
    if (only && engine.engine !== only) continue;
    for (const note of engine.coverage ?? []) notes.add(note);
  }
  if (!only) for (const note of requests?.coverage ?? []) notes.add(note);
  return [...notes];
}

/** Which currency a request's cost is in, and whether it is measured, estimated or unpriced. */
export function requestPricing(row: UsageRequestRow): { label: string; tone: "reported" | "estimated" | "measured" | "unknown" | "unavailable"; detail: string } {
  switch (row.pricing_source) {
    case "reported":
      return { label: "Reported", tone: "reported", detail: "provider charge" };
    case "rate_card":
      return { label: "Estimated", tone: "estimated", detail: row.rate_version ? `rate card ${row.rate_version}` : "rate card" };
    case "built_in":
      return { label: "Estimated", tone: "estimated", detail: "Orbyn built-in rate card" };
    case "free":
      return { label: "Free", tone: "measured", detail: "no charge" };
    default:
      return { label: "Unpriced", tone: "unavailable", detail: "no rate or reported charge" };
  }
}

export const isReported = (row: UsageRequestRow): boolean => row.reported_cost !== null;
