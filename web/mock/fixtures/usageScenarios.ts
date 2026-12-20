import type { EngineUsage, ModelUsage, UsageReport, UsageRequestPage, UsageRequestRow } from "../../src/api/types.ts";
import type { OrgBillingConnection } from "../../src/generated/OrgBillingConnection.ts";
import type { OrgBillingProviderSupport } from "../../src/generated/OrgBillingProviderSupport.ts";
import type { OrgBillingReconciliationReport } from "../../src/generated/OrgBillingReconciliationReport.ts";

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

const orgBig = (value: number) => value as unknown as bigint;

export const orgBillingProviders = (): OrgBillingProviderSupport[] => [
  { provider: "openai", supported: true, status: "supported", reason: "OpenAI Organization Usage & Costs API (requires a separate Admin API key).", api_endpoints: ["/v1/organization/usage/completions", "/v1/organization/costs"] },
  { provider: "anthropic", supported: true, status: "supported", reason: "Anthropic Usage & Cost Analytics API (requires a separate Admin API key).", api_endpoints: ["/v1/organizations/usage_report/messages", "/v1/organizations/cost_report"] },
  { provider: "deepseek", supported: false, status: "unsupported", reason: "DeepSeek does not expose an organization billing reconciliation API; local measured usage remains separate.", api_endpoints: [] },
  { provider: "opencode", supported: false, status: "unsupported", reason: "OpenCode does not expose an organization billing reconciliation API.", api_endpoints: [] },
  { provider: "antigravity", supported: false, status: "unsupported", reason: "Antigravity does not expose an organization billing reconciliation API.", api_endpoints: [] },
  { provider: "pi", supported: false, status: "unsupported", reason: "Pi does not expose an organization billing reconciliation API.", api_endpoints: [] },
  { provider: "cursor", supported: false, status: "unsupported", reason: "Cursor uses account dashboard billing reads rather than an organization billing reconciliation API.", api_endpoints: [] },
  { provider: "personal", supported: false, status: "unsupported", reason: "Personal subscriptions do not expose an organization billing reconciliation API.", api_endpoints: [] },
];

export const orgBillingConnectionsForScenario = (scenario: string): OrgBillingConnection[] => {
  const disconnected = (provider: string): OrgBillingConnection => ({ provider, status: "disconnected" });
  if (scenario === "usage-org-billing") {
    return [
      { provider: "openai", status: "connected", org_id: "org-example-atlas", label: "Atlas Example Org", base_url: "https://api.openai.com", connected_at: "2026-12-18T09:12:00Z", last_synced_at: "2026-12-18T12:04:00Z" },
      disconnected("anthropic"),
    ];
  }
  return [disconnected("openai"), disconnected("anthropic")];
};

export const orgBillingReport = (provider: string, orgId?: string): OrgBillingReconciliationReport => {
  const bucket = (tokens: number, amount: number | null) => ({ tokens: orgBig(tokens), costs_by_currency: amount === null ? [] : [{ currency: "USD", amount }] });
  return {
    provider, ...(orgId ? { org_id: orgId } : {}), since: "2026-12-12T00:00:00Z", until: "2026-12-19T00:00:00Z", reconciled_at: "2026-12-18T12:04:00Z",
    local_summary: { tokens: orgBig(12200), request_count: 4, estimated_costs_by_currency: [{ currency: "USD", amount: 4.8 }], reported_costs_by_currency: [] },
    org_statement: { tokens: orgBig(12400), input_tokens: orgBig(8000), output_tokens: orgBig(3300), cache_read_tokens: orgBig(1100), cache_write_tokens: orgBig(0), costs_by_currency: [{ currency: "USD", amount: 5 }], usage_pages_fetched: 1, cost_pages_fetched: 1 },
    matched: bucket(11800, 4.7), unmatched_external: bucket(600, 0.3), delayed: bucket(400, 0.1),
    days: [
      { day: "2026-12-15", within_reporting_delay: false, local_tokens: orgBig(2500), org_tokens: orgBig(2900), matched: bucket(2500, 1), unmatched_external: bucket(400, 0.2), delayed: bucket(0, null) },
      { day: "2026-12-16", within_reporting_delay: false, local_tokens: orgBig(4500), org_tokens: orgBig(4500), matched: bucket(4500, 1.95), unmatched_external: bucket(0, null), delayed: bucket(0, null) },
      { day: "2026-12-17", within_reporting_delay: true, local_tokens: orgBig(4000), org_tokens: orgBig(4200), matched: bucket(4000, 1.5), unmatched_external: bucket(200, 0.1), delayed: bucket(0, null) },
      { day: "2026-12-18", within_reporting_delay: true, local_tokens: orgBig(1200), org_tokens: orgBig(800), matched: bucket(800, 0.25), unmatched_external: bucket(0, null), delayed: bucket(400, 0.1) },
    ],
    caveats: [
      "Organization billing statements are kept strictly separate from local rate-card estimates and are never summed into local totals.",
      "Organization-wide spend is never allocated to individual bots or agents.",
      "Local measured totals include all local requests for this provider family and may include personal or subscription usage alongside organization API keys.",
      "OpenAI token counts reflect `/v1/organization/usage/completions`, whereas `/v1/organization/costs` covers organization-wide spend across all OpenAI endpoints.",
      "Local usage within the last 24h reporting lag window is marked delayed, not missing.",
    ],
  };
};
