import type { EngineUsage, ModelUsage, UsageReport, UsageRequestPage, UsageRequestRow } from "../../src/api/types.ts";

type AccountUsage = NonNullable<EngineUsage["accounts"]>[number];

// ---------------------------------------------------------------- Round-19 scenario fixtures
// `usage-u4`, `usage-u5`, `usage-u6` mirror the Rust acceptance numbers in
// crates/orbynd/tests/settings_security/usage_accuracy.rs so QA and the rendered UI exercise
// the same totals, context reading, account split, import dedupe and parent/worker overlap.

type ScenarioModelInput = Partial<ModelUsage> & Pick<ModelUsage, "model" | "input_tokens" | "unpriced_tokens">;
const scenarioModel = (day: string, over: ScenarioModelInput): ModelUsage => {
  const tokens = over.input_tokens + (over.output_tokens ?? 0) + (over.cache_read_tokens ?? 0) + (over.cache_write_tokens ?? 0);
  return {
    output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, estimated_cost: null, cost_split: null,
    tiers: [{ tier: "standard", tokens, estimated_cost: over.estimated_cost ?? null }],
    days: [{ date: day, tokens, estimated_cost: over.estimated_cost ?? null }],
    ...over,
  };
};

type ScenarioAccountInput = Partial<AccountUsage> & Pick<AccountUsage, "account" | "tokens" | "input_tokens" | "models">;
const scenarioAccount = (over: ScenarioAccountInput): AccountUsage => ({
  output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, reasoning_tokens: 0, unknown_tokens: 0,
  unpriced_tokens: 0, estimated_cost: null, reported_cost: null, cost_currency: null, reported_currency: null,
  costs_by_currency: [], coverage: [], ...over,
});

const scenarioEngine = (over: Partial<EngineUsage> & Pick<EngineUsage, "engine" | "models" | "days">): EngineUsage => ({
  status: "scanned", files_scanned: 1, files_skipped: 0, history_path: null, accounts: [], ...over,
});

type ScenarioRowInput = Partial<UsageRequestRow> & Pick<UsageRequestRow, "id" | "request_key" | "request_id" | "account" | "harness" | "model" | "input_tokens" | "total_tokens" | "operation" | "billable">;
const scenarioRow = (day: string, over: ScenarioRowInput): UsageRequestRow => ({
  workspace: null, backend: null, endpoint: null, runtime_version: null, session: "mock-session", run: null, bot: null,
  attempt: 0, sequence: 0, at: `${day}T01:00:00Z`, day, evidence: "provider_response", activity: "user",
  tier: "standard", output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, prompt_tokens: over.total_tokens,
  reasoning_tokens: 0, reasoning_in_output: true, semantics: "increment", reported_cost: null, reported_currency: null,
  estimated_cost: null, cost_currency: null, pricing_source: "unpriced", rate_version: null, parent_key: null, overlap: "none",
  ...over,
});

const u4Coverage = "A context-occupancy reading (70 tokens of 200,000) is recorded for reference and never adds billable tokens.";
const u6Coverage = [
  "One worker request is included in its parent and is shown once, not added again.",
  "A worker request overlaps a parent without explicit reconciliation; both remain counted and the overlap is unreconciled.",
];
const u6ParentKey = "claude:claude-work:-:parent-u6:a0";
const u6WorkerKey = "claude:claude-work:-:worker-u6:a0";

export const usageScenarioReport = (scenario: string, nowIso: string): UsageReport | null => {
  const day = nowIso.slice(0, 10);
  if (scenario === "usage-u4") {
    const codex = scenarioModel(day, { model: "gpt-5-codex", input_tokens: 160, unpriced_tokens: 160 });
    return {
      host_id: "mock", scanned_at: nowIso,
      engines: [scenarioEngine({
        engine: "codex", models: [codex], days: codex.days, unpriced_tokens: 160,
        accounts: [scenarioAccount({ account: "codex", tokens: 160, input_tokens: 160, unpriced_tokens: 160, models: ["gpt-5-codex"] })],
      })],
    };
  }
  if (scenario === "usage-u5") {
    const sonnet = scenarioModel(day, { model: "claude-sonnet-4-5", input_tokens: 600, unpriced_tokens: 600 });
    const opus = scenarioModel(day, { model: "claude-opus-4-1", input_tokens: 400, unpriced_tokens: 400 });
    return {
      host_id: "mock", scanned_at: nowIso,
      engines: [scenarioEngine({
        engine: "claude", models: [sonnet, opus], days: [{ date: day, tokens: 1000, estimated_cost: null }], unpriced_tokens: 1000,
        accounts: [
          scenarioAccount({ account: "claude-work", tokens: 600, input_tokens: 600, unpriced_tokens: 600, models: ["claude-sonnet-4-5"] }),
          scenarioAccount({ account: "claude-personal", tokens: 400, input_tokens: 400, unpriced_tokens: 400, models: ["claude-opus-4-1"] }),
        ],
      })],
    };
  }
  if (scenario === "usage-u6") {
    const sonnet = scenarioModel(day, { model: "claude-sonnet-4-5", input_tokens: 1050, unpriced_tokens: 1050 });
    return {
      host_id: "mock", scanned_at: nowIso,
      engines: [scenarioEngine({
        engine: "claude", models: [sonnet], days: sonnet.days, unpriced_tokens: 1050, coverage: u6Coverage,
        accounts: [scenarioAccount({ account: "claude-work", tokens: 1050, input_tokens: 1050, unpriced_tokens: 1050, models: ["claude-sonnet-4-5"] })],
        contributions: [{ request_key: u6WorkerKey, parent_key: u6ParentKey, account: "claude-work", model: "claude-sonnet-4-5", tokens: 300, relation: "included_in_parent" }],
      })],
    };
  }
  return null;
};

export const usageScenarioRequestPage = (scenario: string, nowIso: string): UsageRequestPage | null => {
  const day = nowIso.slice(0, 10);
  if (scenario === "usage-u4") {
    return {
      requests: [
        scenarioRow(day, { id: 3, request_key: "codex:codex:-:ctx-u4:a0", request_id: "ctx-u4", account: "codex", harness: "codex", model: "gpt-5-codex", input_tokens: 0, total_tokens: null, operation: "context", billable: false, at: `${day}T01:00:02Z` }),
        scenarioRow(day, { id: 2, request_key: "codex:codex:-:attempt-2:a0", request_id: "attempt-2", account: "codex", harness: "codex", model: "gpt-5-codex", attempt: 1, sequence: 3, input_tokens: 20, total_tokens: 20, operation: "billable", billable: true, at: `${day}T01:00:01Z` }),
        scenarioRow(day, { id: 1, request_key: "codex:codex:-:-:a0", request_id: null, account: "codex", harness: "codex", model: "gpt-5-codex", input_tokens: 140, total_tokens: 140, semantics: "cumulative", operation: "billable", billable: true, at: `${day}T01:00:00Z` }),
      ],
      total: 3, next_before: null, coverage: [u4Coverage],
    };
  }
  if (scenario === "usage-u5") {
    return {
      requests: [
        scenarioRow(day, { id: 2, request_key: "claude:claude-personal:-:m-2:a0", request_id: "m-2", account: "claude-personal", harness: "claude", model: "claude-opus-4-1", input_tokens: 400, total_tokens: 400, operation: "billable", billable: true, at: `${day}T01:00:01Z` }),
        scenarioRow(day, { id: 1, request_key: "claude:claude-work:-:m-1:a0", request_id: "m-1", account: "claude-work", harness: "claude", model: "claude-sonnet-4-5", input_tokens: 600, total_tokens: 600, operation: "billable", billable: true, at: `${day}T01:00:00Z` }),
      ],
      total: 2, next_before: null, coverage: [],
    };
  }
  if (scenario === "usage-u6") {
    return {
      requests: [
        scenarioRow(day, { id: 3, request_key: "claude:claude-work:-:worker-u6b:a0", request_id: "worker-u6b", account: "claude-work", harness: "claude", model: "claude-sonnet-4-5", input_tokens: 50, total_tokens: 50, operation: "billable", billable: true, overlap: "unreconciled", parent_key: u6ParentKey, at: `${day}T01:00:02Z` }),
        scenarioRow(day, { id: 2, request_key: u6WorkerKey, request_id: "worker-u6", account: "claude-work", harness: "claude", model: "claude-sonnet-4-5", input_tokens: 300, total_tokens: 300, operation: "billable", billable: false, overlap: "included_in_parent", parent_key: u6ParentKey, at: `${day}T01:00:01Z` }),
        scenarioRow(day, { id: 1, request_key: u6ParentKey, request_id: "parent-u6", account: "claude-work", harness: "claude", model: "claude-sonnet-4-5", input_tokens: 1000, total_tokens: 1000, operation: "billable", billable: true, overlap: "includes_children", at: `${day}T01:00:00Z` }),
      ],
      total: 3, next_before: null, coverage: u6Coverage,
    };
  }
  return null;
};
