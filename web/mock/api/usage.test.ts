// @vitest-environment node
import { expect, it } from "vitest";
import type { AgentUsagePage, UsageReport, UsageRequestPage, UsageSessionPage } from "../../src/api/types.ts";
import type { OrgBillingOverview } from "../../src/generated/OrgBillingOverview.ts";
import type { OrgBillingReconciliationReport } from "../../src/generated/OrgBillingReconciliationReport.ts";
import { createMockApi } from "../api";

const requestPage = (api: ReturnType<typeof createMockApi>, query: string) => {
  const reply = api.handle("GET", `/api/usage/requests${query}`);
  expect(reply.status).toBe(200);
  return reply.body as UsageRequestPage;
};

const sessionPage = (api: ReturnType<typeof createMockApi>, query = "") => {
  const reply = api.handle("GET", `/api/usage/sessions${query}`);
  expect(reply.status).toBe(200);
  return reply.body as UsageSessionPage;
};

it("serves /api/usage/requests as a request page, not the usage report", () => {
  const api = createMockApi();
  const page = requestPage(api, "?days=30");
  expect(Array.isArray(page.requests)).toBe(true);
  expect(page.requests.length).toBeGreaterThan(3);
  expect(page.total).toBe(page.requests.length);
  expect(page.next_before).toBeNull();
  expect(page.coverage.length).toBeGreaterThan(0);
  // The catch-all report shape must not leak into the page: no engines, and each row is a request.
  expect((page as unknown as { engines?: unknown }).engines).toBeUndefined();
  for (const row of page.requests) {
    expect(typeof row.request_key).toBe("string");
    expect(typeof row.harness).toBe("string");
    expect(typeof row.account).toBe("string");
    expect(typeof row.billable).toBe("boolean");
    expect(row.operation).toBe("billable");
    expect(row.total_tokens).toBe((row.prompt_tokens ?? 0) + (row.output_tokens ?? 0));
  }
  // Two Codex accounts share gpt-5.2-codex in the merged fixture, so request rows keep accounts apart.
  const codex = page.requests.filter((row) => row.harness === "codex");
  expect(codex.map((row) => row.model)).toEqual(["gpt-5.2-codex", "gpt-5.2-codex"]);
  expect(new Set(codex.map((row) => row.account))).toEqual(new Set(["codex", "linux-ws"]));

  // /api/usage still answers the report with engines and devices.
  const report = api.handle("GET", "/api/usage?device=all");
  expect(report.status).toBe(200);
  const usage = report.body as UsageReport;
  expect(usage.engines.length).toBeGreaterThan(0);
  expect((usage as unknown as { requests?: unknown }).requests).toBeUndefined();

  // days=1 keeps only today's rows; a bad days value and a non-numeric cursor are refused.
  const today = usage.scanned_at.slice(0, 10);
  const oneDay = requestPage(api, "?days=1");
  expect(oneDay.requests.length).toBeGreaterThan(0);
  expect(oneDay.requests.every((row) => row.day === today)).toBe(true);
  expect(api.handle("GET", "/api/usage/requests?days=zero").status).toBe(400);
  expect(api.handle("GET", "/api/usage/requests?before=later").status).toBe(400);
  // Other usage sub-paths are 404s, never the report served under the wrong name.
  expect(api.handle("GET", "/api/usage/not-a-route").status).toBe(404);
  expect(api.handle("GET", "/api/usage/sessions/extra").status).toBe(404);
  // Scan and refresh still answer their own shapes.
  expect(api.handle("GET", "/api/usage/scan").body).toEqual({ running: false, engines: [] });
  expect(api.handle("POST", "/api/usage/refresh?days=7").status).toBe(200);
});

it("serves /api/usage/sessions with measured zero and unknown sessions kept apart", () => {
  const api = createMockApi();
  const page = sessionPage(api, "?days=30");
  expect(page.sessions.length).toBeGreaterThan(3);
  expect(page.coverage.length).toBeGreaterThan(0);
  expect((page as unknown as { engines?: unknown }).engines).toBeUndefined();
  const chief = page.sessions.find((row) => row.thread_id === "mock-session-chief");
  // Synthetic-exact source counts: Chief 6 turns / 141 steps, 8,049,685 tokens, 85.87% cache hit, ~65 tok/s, 34% context.
  expect(chief).toMatchObject({ title: "Chief thread", bot: "Chief of Staff", turns: 6, steps: 141, cumulative_tokens: 8_049_685, cache_hit: 0.8587, measured_zero: false, unknown: false });
  expect(chief?.uncached_input_tokens).toBe(500_000);
  expect(chief?.cache_read_tokens).toBe(6_000_000);
  expect(chief?.output_tokens).toBe(1_500_000);
  expect(chief?.speed_tokens_per_second).toBe(65);
  expect(chief?.context_percent).toBe(34);
  const builder = page.sessions.find((row) => row.thread_id === "mock-session-builder");
  expect(builder).toMatchObject({ title: "Worker attempt 1", turns: 1, steps: 97, account: "codex, linux-ws" });
  expect(builder?.speed_tokens_per_second).toBe(74);
  const zero = page.sessions.find((row) => row.measured_zero);
  expect(zero).toMatchObject({ turns: 0, steps: 0, cumulative_tokens: 0, cache_hit: null, speed_tokens_per_second: null, unknown: false });
  const unknown = page.sessions.find((row) => row.unknown);
  expect(unknown).toMatchObject({ turns: null, steps: null, cumulative_tokens: null, cache_hit: null, measured_zero: false, unknown: true });

  // The composer asks for one thread; known sessions answer with that row, other threads read Unknown.
  const one = sessionPage(api, "?thread=mock-session-builder");
  expect(one.sessions).toHaveLength(1);
  expect(one.sessions[0]).toMatchObject({ thread_id: "mock-session-builder", bot: "U2 · Builder" });
  const other = sessionPage(api, "?thread=t-done");
  expect(other.sessions).toHaveLength(1);
  expect(other.sessions[0]).toMatchObject({ thread_id: "t-done", unknown: true, turns: null, measured_zero: false });
  expect(api.handle("GET", "/api/usage/sessions?days=zero").status).toBe(400);
});

it("carries the reported provider charge into request rows in the reported scenario", () => {
  const api = createMockApi();
  api.reset("providers-usage-reported");
  const page = requestPage(api, "?days=30");
  const codex = page.requests.filter((row) => row.harness === "codex");
  expect(codex.length).toBeGreaterThan(0);
  for (const row of codex) {
    expect(row.reported_cost).toBe(2.1);
    expect(row.reported_currency).toBe("USD");
    expect(row.pricing_source).toBe("reported");
    expect(row.estimated_cost).toBeNull();
  }
  expect(page.requests.filter((row) => row.harness !== "codex").every((row) => row.reported_cost === null)).toBe(true);
});
it("carries account rows on the default usage report, aligned with models and request rows", () => {
  const api = createMockApi();
  const report = api.handle("GET", "/api/usage?device=all").body as UsageReport;
  const claude = report.engines.find((engine) => engine.engine === "claude")!;
  const claudeAccounts = claude.accounts ?? [];
  expect(claudeAccounts.map((row) => row.account).sort()).toEqual(["claude-personal", "claude-work"]);
  const work = claudeAccounts.find((row) => row.account === "claude-work")!;
  const personal = claudeAccounts.find((row) => row.account === "claude-personal")!;
  expect(work).toMatchObject({ tokens: 4_250_000, input_tokens: 120_000, output_tokens: 90_000, cache_read_tokens: 4_000_000, cache_write_tokens: 40_000, models: ["claude-sonnet"], estimated_cost: 4.25 });
  expect(personal).toMatchObject({ tokens: 1_500_000, models: ["claude-opus"], estimated_cost: 5.25 });
  const modelTokens = claude.models.reduce((sum, model) => sum + model.input_tokens + model.output_tokens + model.cache_read_tokens + model.cache_write_tokens, 0);
  expect(claudeAccounts.reduce((sum, row) => sum + row.tokens, 0)).toBe(modelTokens);

  const codex = report.engines.find((engine) => engine.engine === "codex")!;
  expect((codex.accounts ?? []).map((row) => [row.account, row.tokens])).toEqual([["codex", 1_800_000], ["linux-ws", 2_400_000]]);
  expect((codex.accounts ?? []).reduce((sum, row) => sum + row.tokens, 0)).toBe(codex.models.reduce((sum, model) => sum + model.input_tokens + model.output_tokens + model.cache_read_tokens + model.cache_write_tokens, 0));
  const cursor = report.engines.find((engine) => engine.engine === "cursor")!;
  expect(cursor.accounts).toEqual([expect.objectContaining({ account: "cursor", tokens: 650_000, unpriced_tokens: 650_000, estimated_cost: null })]);
  const pi = report.engines.find((engine) => engine.engine === "pi")!;
  expect(pi.accounts).toEqual([expect.objectContaining({ account: "pi", tokens: 450_000, unpriced_tokens: 450_000, estimated_cost: null })]);

  const page = requestPage(api, "?days=30");
  const claudeRows = page.requests.filter((row) => row.harness === "claude");
  expect(new Set(claudeRows.map((row) => `${row.account}:${row.model}`))).toEqual(new Set(["claude-work:claude-sonnet", "claude-personal:claude-opus"]));
});

it("serves usage-u4, usage-u5 and usage-u6 scenarios with the acceptance numbers", () => {
  const api = createMockApi();

  api.reset("usage-u4");
  const u4 = api.handle("GET", "/api/usage").body as UsageReport;
  const u4Codex = u4.engines.find((engine) => engine.engine === "codex")!;
  expect(u4Codex.models[0]?.input_tokens).toBe(160);
  expect(u4Codex.accounts).toEqual([expect.objectContaining({ account: "codex", tokens: 160, input_tokens: 160, unpriced_tokens: 160, models: ["gpt-5-codex"] })]);
  const u4Page = requestPage(api, "");
  expect(u4Page.total).toBe(3);
  expect(u4Page.requests.map((row) => row.operation)).toEqual(["context", "billable", "billable"]);
  expect(u4Page.requests[0]).toMatchObject({ request_id: "ctx-u4", operation: "context", billable: false, total_tokens: null });
  expect(u4Page.requests[1]).toMatchObject({ request_id: "attempt-2", attempt: 1, total_tokens: 20, billable: true });
  expect(u4Page.requests[2]).toMatchObject({ request_id: null, semantics: "cumulative", total_tokens: 140, billable: true });
  expect(u4Page.coverage.join(" ")).toContain("context-occupancy");
  expect((api.handle("POST", "/api/usage/refresh").body as UsageReport).engines[0]?.engine).toBe("codex");

  api.reset("usage-u5");
  const u5 = api.handle("GET", "/api/usage").body as UsageReport;
  const u5Claude = u5.engines.find((engine) => engine.engine === "claude")!;
  expect(u5Claude.accounts?.map((row) => [row.account, row.tokens, row.models])).toEqual([
    ["claude-work", 600, ["claude-sonnet-4-5"]],
    ["claude-personal", 400, ["claude-opus-4-1"]],
  ]);
  const u5Page = requestPage(api, "");
  expect(u5Page.total).toBe(2);
  expect(u5Page.requests.map((row) => [row.request_id, row.account, row.model])).toEqual([
    ["m-2", "claude-personal", "claude-opus-4-1"],
    ["m-1", "claude-work", "claude-sonnet-4-5"],
  ]);

  api.reset("usage-u6");
  const u6 = api.handle("GET", "/api/usage").body as UsageReport;
  const u6Claude = u6.engines.find((engine) => engine.engine === "claude")!;
  expect(u6Claude.accounts).toEqual([expect.objectContaining({ account: "claude-work", tokens: 1050 })]);
  expect(u6Claude.contributions).toEqual([expect.objectContaining({ tokens: 300, relation: "included_in_parent", parent_key: "claude:claude-work:-:parent-u6:a0" })]);
  expect((u6Claude.coverage ?? []).join(" ")).toContain("included in its parent");
  expect((u6Claude.coverage ?? []).join(" ")).toContain("unreconciled");
  const u6Page = requestPage(api, "");
  expect(u6Page.total).toBe(3);
  expect(u6Page.requests.map((row) => [row.request_id, row.billable, row.overlap, row.total_tokens])).toEqual([
    ["worker-u6b", true, "unreconciled", 50],
    ["worker-u6", false, "included_in_parent", 300],
    ["parent-u6", true, "includes_children", 1000],
  ]);
  expect(u6Page.coverage.join(" ")).toContain("unreconciled");
});

const agentPage = (api: ReturnType<typeof createMockApi>, query = ""): AgentUsagePage => {
  const reply = api.handle("GET", `/api/usage/agents${query}`);
  expect(reply.status).toBe(200);
  return reply.body as AgentUsagePage;
};

it("serves /api/usage/agents: default rows reconcile to the report total, rich scenario and filters are explicit", () => {
  const api = createMockApi();
  const page = agentPage(api);
  expect(page.agents.map((row) => [row.agent, row.tokens, row.steps, row.turns, row.threads])).toEqual([
    ["Chief of Staff", 5_750_000, 2, 2, 1],
    ["U2 · Builder", 4_200_000, 2, 2, 1],
    ["U4 · Researcher", 1_550_000, 2, 2, 1],
    [null, 1_550_000, 2, null, null],
  ]);
  expect(page.agents.reduce((sum, row) => sum + row.tokens, 0)).toBe(13_050_000);
  const report = api.handle("GET", "/api/usage").body as UsageReport;
  expect(report.engines.reduce((sum, engine) => sum + engine.days.reduce((total, entry) => total + Number(entry.tokens), 0), 0)).toBe(13_050_000);
  expect(page.agents[0]?.costs_by_currency).toEqual([{ currency: "USD", tokens: 5_750_000, estimated_cost: 9.5, reported_cost: null }]);
  expect(page.agents[2]?.unpriced_tokens).toBe(450_000);
  expect(page.agents[3]?.coverage[0]).toContain("no run or thread attribution");
  expect(page.coverage.join(" ")).toContain("never folded into a bot");

  // Engine filter narrows rows and drops the unattributed note when no unattributed row remains.
  expect(agentPage(api, "?engine=claude").agents.map((row) => row.agent)).toEqual(["Chief of Staff"]);
  expect(agentPage(api, "?engine=codex").agents.map((row) => row.agent)).toEqual(["U2 · Builder"]);
  expect(agentPage(api, "?engine=codex").coverage.join(" ")).not.toContain("no bot identity");

  // The rich scenario carries EUR, $0.00, Unavailable, unknown tokens, no models and six coverage notes.
  api.reset("usage-agents");
  const rich = agentPage(api);
  expect(rich.agents.map((row) => row.agent)).toEqual(["Chief of Staff", "U2 · Builder", "U4 · Researcher", "U1 · Triage", "U5 · Reviewer", null]);
  const notes = new Set([...rich.coverage, ...rich.agents.flatMap((row) => row.coverage)]);
  expect(notes.size).toBe(6);
  expect(rich.agents[1]?.costs_by_currency).toEqual([{ currency: "EUR", tokens: 500_000, estimated_cost: 0.42, reported_cost: null }]);
  expect(rich.agents[3]).toMatchObject({ reported_cost: 0, estimated_cost: 0, unpriced_tokens: 0 });
  expect(rich.agents[4]).toMatchObject({ estimated_cost: null, reported_cost: null, unpriced_tokens: 0, models: ["gpt-5.2-codex"] });
  expect(rich.agents[2]).toMatchObject({ unknown_tokens: 50_000, unpriced_tokens: 50_000, models: [] });

  // Scenarios without agent fixtures answer empty with a coverage note instead of default rows.
  for (const scenario of ["usage-u4", "usage-u5", "usage-u6", "providers-usage-reported"] as const) {
    api.reset(scenario);
    const empty = agentPage(api);
    expect(empty.agents).toEqual([]);
    expect(empty.coverage.join(" ")).toContain("No agent rows are mocked for this scenario");
  }

  expect(api.handle("GET", "/api/usage/agents?days=0").status).toBe(400);
});

it("serves org billing overview, connect, reconcile and disconnect, and the connected scenario", () => {
  const api = createMockApi();
  const initial = api.handle("GET", "/api/usage/billing/org");
  expect(initial.status).toBe(200);
  const overview = initial.body as OrgBillingOverview;
  expect(overview.connections.map((entry) => [entry.provider, entry.status])).toEqual([["openai", "disconnected"], ["anthropic", "disconnected"]]);
  expect(overview.providers.filter((entry) => entry.supported).map((entry) => entry.provider)).toEqual(["openai", "anthropic"]);
  expect(overview.providers).toHaveLength(8);
  expect(api.handle("GET", "/api/usage/billing/org/openai/reconcile").status).toBe(404);
  expect(api.handle("PUT", "/api/usage/billing/org/deepseek", { admin_api_key: "sk-admin-test" })).toMatchObject({ status: 400, body: { code: "unsupported_provider" } });
  expect(api.handle("PUT", "/api/usage/billing/org/openai", { admin_api_key: "bad key" })).toMatchObject({ status: 400, body: { code: "invalid_key" } });
  expect(api.handle("PUT", "/api/usage/billing/org/openai", { admin_api_key: "sk-admin-test", base_url: "http://example.com" })).toMatchObject({ status: 400, body: { code: "invalid_input" } });
  const connected = api.handle("PUT", "/api/usage/billing/org/openai", { admin_api_key: "sk-admin-test", org_id: "org-mock", label: "Mock Org", base_url: "http://localhost:8787/" });
  expect(connected.status).toBe(200);
  expect(connected.body).toMatchObject({ provider: "openai", status: "connected", org_id: "org-mock", label: "Mock Org", base_url: "http://localhost:8787" });
  expect(JSON.stringify(connected.body)).not.toContain("sk-admin-test");
  const afterConnect = api.handle("GET", "/api/usage/billing/org").body as OrgBillingOverview;
  expect(afterConnect.connections.find((entry) => entry.provider === "openai")).toMatchObject({ status: "connected", label: "Mock Org" });
  const reconciled = api.handle("GET", "/api/usage/billing/org/openai/reconcile?since=2026-12-12&until=2026-12-19");
  expect(reconciled.status).toBe(200);
  const report = reconciled.body as OrgBillingReconciliationReport;
  expect(report).toMatchObject({ provider: "openai", org_id: "org-mock", since: "2026-12-12T00:00:00Z", until: "2026-12-19T00:00:00Z" });
  expect(report.org_statement.tokens).toBe(12400);
  expect(report.days.map((day) => day.day)).toEqual(["2026-12-15", "2026-12-16", "2026-12-17", "2026-12-18"]);
  expect(api.handle("DELETE", "/api/usage/billing/org/openai")).toEqual({ status: 200, body: { provider: "openai", disconnected: true } });
  expect(api.handle("GET", "/api/usage/billing/org/openai/reconcile").status).toBe(404);

  api.reset("usage-org-billing");
  const scenario = api.handle("GET", "/api/usage/billing/org").body as OrgBillingOverview;
  expect(scenario.connections.find((entry) => entry.provider === "openai")).toMatchObject({ status: "connected", label: "Atlas Example Org", org_id: "org-example-atlas" });
  const scenarioReport = api.handle("GET", "/api/usage/billing/org/openai/reconcile").body as OrgBillingReconciliationReport;
  expect(scenarioReport.org_statement.costs_by_currency).toEqual([{ currency: "USD", amount: 5 }]);
  expect(scenarioReport.days).toHaveLength(4);
  expect(scenarioReport.caveats).toHaveLength(5);
});
