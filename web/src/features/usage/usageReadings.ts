import type { EngineUsage, ModelUsage, UsageRequestPage, UsageRequestRow, UsageSessionPage, UsageSessionRow } from "../../api/types";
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

/** The account read window behind a Cursor statement: `13–18 Dec 2026`, or `28 Dec 2026 – 2 Jan 2027` across a year. */
export function formatReadWindow(sinceIso: string, untilIso: string): string {
  const start = new Date(sinceIso);
  const end = new Date(untilIso);
  if (Number.isNaN(start.getTime()) || Number.isNaN(end.getTime())) return `${sinceIso} – ${untilIso}`;
  const sameYear = start.getUTCFullYear() === end.getUTCFullYear();
  const sameMonth = sameYear && start.getUTCMonth() === end.getUTCMonth();
  const endText = `${end.getUTCDate()} ${MONTHS[end.getUTCMonth()]} ${end.getUTCFullYear()}`;
  if (sameMonth) return `${start.getUTCDate()}–${endText}`;
  if (sameYear) return `${start.getUTCDate()} ${MONTHS[start.getUTCMonth()]} – ${endText}`;
  return `${start.getUTCDate()} ${MONTHS[start.getUTCMonth()]} ${start.getUTCFullYear()} – ${endText}`;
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
  if (uncached === null || cacheRead === null) return null;
  const input = uncached + cacheRead + (cacheWrite ?? 0);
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
  cacheHit: SplitField;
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

const countOrNull = (value: unknown): boolean => value === null || (typeof value === "number" && Number.isFinite(value));

function isRequestRow(value: unknown): value is UsageRequestRow {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
  const row = value as Record<string, unknown>;
  return (
    typeof row.request_key === "string" &&
    typeof row.harness === "string" &&
    typeof row.account === "string" &&
    typeof row.operation === "string" &&
    typeof row.pricing_source === "string" &&
    typeof row.semantics === "string" &&
    typeof row.evidence === "string" &&
    typeof row.activity === "string" &&
    typeof row.overlap === "string" &&
    typeof row.at === "string" &&
    typeof row.day === "string" &&
    typeof row.tier === "string" &&
    typeof row.billable === "boolean" &&
    typeof row.reasoning_in_output === "boolean" &&
    countOrNull(row.input_tokens) &&
    countOrNull(row.output_tokens) &&
    countOrNull(row.cache_read_tokens) &&
    countOrNull(row.cache_write_tokens) &&
    countOrNull(row.prompt_tokens) &&
    countOrNull(row.reasoning_tokens) &&
    countOrNull(row.total_tokens) &&
    countOrNull(row.reported_cost) &&
    countOrNull(row.estimated_cost)
  );
}

export type RequestPageReading =
  | { kind: "absent" }
  | { kind: "malformed" }
  | { kind: "page"; page: UsageRequestPage };

/**
 * Reads a request page defensively. An absent page (a peer scope or a pending read) and a
 * wrong-shaped answer (a report where a page was expected) are different states: the first is
 * an honest empty reading, the second must say the service answered with another shape.
 */
export function readRequestPage(value: unknown): RequestPageReading {
  if (value === null || value === undefined) return { kind: "absent" };
  if (typeof value !== "object" || Array.isArray(value)) return { kind: "malformed" };
  const page = value as Record<string, unknown>;
  const rows = page.requests;
  const total = page.total;
  const nextBefore = page.next_before === undefined ? null : page.next_before;
  const coverage = page.coverage === undefined ? [] : page.coverage;
  if (
    !Array.isArray(rows) ||
    !rows.every(isRequestRow) ||
    typeof total !== "number" ||
    !Number.isFinite(total) ||
    (nextBefore !== null && (typeof nextBefore !== "number" || !Number.isFinite(nextBefore))) ||
    !Array.isArray(coverage) ||
    coverage.some((note) => typeof note !== "string")
  ) {
    return { kind: "malformed" };
  }
  return { kind: "page", page: { requests: rows, total, next_before: nextBefore as number | null, coverage: coverage as string[] } };
}

function isSessionRow(value: unknown): value is UsageSessionRow {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
  const row = value as Record<string, unknown>;
  return (
    typeof row.thread_id === "string" &&
    typeof row.project_id === "string" &&
    typeof row.title === "string" &&
    typeof row.engine === "string" &&
    typeof row.account === "string" &&
    typeof row.last_at === "string" &&
    typeof row.measured_zero === "boolean" &&
    typeof row.unknown === "boolean" &&
    typeof row.unknown_requests === "number" &&
    countOrNull(row.turns) &&
    countOrNull(row.steps) &&
    countOrNull(row.cumulative_tokens) &&
    countOrNull(row.cache_hit) &&
    countOrNull(row.speed_tokens_per_second) &&
    countOrNull(row.context_percent) &&
    countOrNull(row.context_used_tokens) &&
    countOrNull(row.context_window_tokens)
  );
}

/** Reads a session page defensively; a wrong-shaped answer reads `null` rather than throwing. */
export function readSessionPage(value: unknown): UsageSessionPage | null {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return null;
  const page = value as Record<string, unknown>;
  const sessions = page.sessions;
  const coverage = page.coverage === undefined ? [] : page.coverage;
  if (
    !Array.isArray(sessions) ||
    !sessions.every(isSessionRow) ||
    !Array.isArray(coverage) ||
    coverage.some((note) => typeof note !== "string")
  ) {
    return null;
  }
  return { sessions, coverage: coverage as string[] };
}

/** Resolve the input for each request before summing across providers. */
export function requestInput(row: UsageRequestRow): number | null {
  return row.prompt_tokens ??
    (row.input_tokens === null ? null : row.input_tokens + (row.cache_read_tokens ?? 0) + (row.cache_write_tokens ?? 0));
}

/** What the request rows prove about each counter: a sum of what was reported and how many requests left it unknown. */
export function requestEvidence(requests: unknown, only: string | null): RequestEvidence {
  const reading = readRequestPage(requests);
  const page = reading.kind === "page" ? reading.page : null;
  const rows = (page?.requests ?? []).filter((row) => row.operation === "billable" && (!only || row.harness === only));
  // Only paired readings can contribute to either side of the cache ratio.
  let unknown = 0;
  let reads = 0;
  let input = 0;
  for (const row of rows) {
    const prompt = requestInput(row);
    if (prompt === null || row.cache_read_tokens === null) {
      unknown += 1;
      continue;
    }
    reads += row.cache_read_tokens;
    input += prompt;
  }
  return {
    hasRequests: rows.length > 0,
    requests: rows.length,
    uncached: splitField(rows, (row) => row.input_tokens),
    cacheRead: splitField(rows, (row) => row.cache_read_tokens),
    cacheWrite: splitField(rows, (row) => row.cache_write_tokens),
    prompt: splitField(rows, requestInput),
    cacheHit: { value: input > 0 ? reads / input : null, unknown },
    reasoning: splitField(rows, (row) => row.reasoning_tokens),
  };
}

/** Coverage notes for the selected scope, deduplicated. */
export function coverageNotes(engines: readonly EngineUsage[], requests: unknown, only: string | null): string[] {
  const notes = new Set<string>();
  for (const engine of engines) {
    if (only && engine.engine !== only) continue;
    for (const note of engine.coverage ?? []) notes.add(note);
  }
  const page = readRequestPage(requests);
  if (!only && page.kind === "page") for (const note of page.page.coverage) notes.add(note);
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