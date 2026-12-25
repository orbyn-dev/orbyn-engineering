import type { UsageReport, UsageRequestPage, UsageRequestRow, UsageSessionPage, UsageSessionRow } from "../../../api/types";
import type { OrgCurrencyAmount } from "../api";

export const today = new Date().toISOString().slice(0, 10);
export const at = `${today}T01:00:00Z`;

export type Engine = UsageReport["engines"][number];
export type Model = Engine["models"][number];
export type Account = NonNullable<Engine["accounts"]>[number];

export const model = (over: Partial<Model> = {}): Model => ({
  model: "local-model",
  input_tokens: 400,
  output_tokens: 200,
  cache_read_tokens: 600,
  cache_write_tokens: 0,
  estimated_cost: null,
  cost_split: null,
  tiers: [{ tier: "standard", tokens: 1200, estimated_cost: null }],
  unpriced_tokens: 1200,
  days: [],
  ...over,
});

export const account = (over: Partial<Account> = {}): Account => ({
  account: "default",
  tokens: 0,
  input_tokens: 0,
  output_tokens: 0,
  cache_read_tokens: 0,
  cache_write_tokens: 0,
  reasoning_tokens: 0,
  unknown_tokens: 0,
  unpriced_tokens: 0,
  estimated_cost: null,
  reported_cost: null,
  cost_currency: null,
  reported_currency: null,
  costs_by_currency: [],
  models: [],
  coverage: [],
  ...over,
});

export const usd = (estimated: number | null, reported: number | null = null, tokens = 0) =>
  ({ currency: "USD", tokens, estimated_cost: estimated, reported_cost: reported });

export const engine = (over: Partial<Engine> = {}): Engine => ({
  engine: "claude",
  status: "scanned",
  files_scanned: 1,
  files_skipped: 0,
  history_path: null,
  models: [],
  days: [],
  ...over,
});

export const day = (tokens: number, estimated: number | null = null, reported: number | null = null) => ({
  date: today,
  tokens,
  estimated_cost: estimated,
  ...(reported === null ? {} : { reported_cost: reported }),
});

export const usageReport = (engines: Engine[]): UsageReport => ({
  host_id: "local",
  scanned_at: at,
  engines,
  devices: [{ device_id: "local", device_name: "This Mac", os: "macos", is_self: true, scanned_at: at, total_tokens: 0, total_cost: null, engines: [] }],
});

export const requestRow = (over: Partial<UsageRequestRow> = {}): UsageRequestRow => ({
  id: 1,
  request_key: "claude:claude-work:-:req-1:a0",
  workspace: null,
  account: "claude-work",
  harness: "claude",
  backend: null,
  endpoint: null,
  runtime_version: null,
  session: null,
  run: null,
  bot: null,
  attempt: 0,
  request_id: "req-1",
  sequence: 0,
  at,
  day: today,
  evidence: "stream_final",
  activity: "user",
  model: "local-model",
  tier: "standard",
  input_tokens: 400,
  output_tokens: 200,
  cache_read_tokens: 600,
  cache_write_tokens: 0,
  prompt_tokens: 1000,
  reasoning_tokens: 50,
  reasoning_in_output: true,
  total_tokens: 1200,
  semantics: "increment",
  operation: "billable",
  reported_cost: null,
  reported_currency: null,
  estimated_cost: null,
  cost_currency: null,
  pricing_source: "rate_card",
  rate_version: "undated",
  parent_key: null,
  overlap: "none",
  billable: true,
  ...over,
});

export const page = (rows: UsageRequestRow[], over: Partial<UsageRequestPage> = {}): UsageRequestPage => ({
  requests: rows,
  total: rows.length,
  next_before: null,
  coverage: [],
  ...over,
});

export const sessionRow = (over: Partial<UsageSessionRow> = {}): UsageSessionRow => ({
  thread_id: "t-chief",
  project_id: "p",
  title: "Chief thread",
  bot: "Chief of Staff",
  engine: "claude",
  account: "claude",
  session: "sess-1",
  turns: 6,
  steps: 141,
  cumulative_tokens: 8_049_685,
  uncached_input_tokens: 500_000,
  cache_read_tokens: 6_000_000,
  cache_write_tokens: 0,
  output_tokens: 1_500_000,
  cache_hit: 0.8587,
  unknown_requests: 0,
  speed_tokens_per_second: 65,
  context_used_tokens: 43_520,
  context_window_tokens: 128_000,
  context_percent: 34,
  last_at: at,
  measured_zero: false,
  unknown: false,
  ...over,
});

export const sessionPage = (sessions: UsageSessionRow[], coverage: string[] = []): UsageSessionPage => ({
  sessions,
  coverage,
});

export const orgBig = (value: number) => value as unknown as bigint;
export const orgUsd = (amount: number, currency = "USD"): OrgCurrencyAmount => ({ currency, amount });
