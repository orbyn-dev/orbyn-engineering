// @vitest-environment node
import { expect, it } from "vitest";
import type { UsageReport, UsageRequestPage, UsageSessionPage } from "../../src/api/types.ts";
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
  expect(chief).toMatchObject({ title: "Chief thread", bot: "Chief of Staff", turns: 6, steps: 12, measured_zero: false, unknown: false });
  expect(chief?.cumulative_tokens).toBeGreaterThan(0);
  expect(chief?.cache_hit).toBeGreaterThan(0);
  expect(chief?.speed_tokens_per_second).toBe(65);
  expect(chief?.context_percent).toBe(34);
  const builder = page.sessions.find((row) => row.thread_id === "mock-session-builder");
  expect(builder).toMatchObject({ title: "Worker attempt 1", turns: 1, account: "codex, linux-ws" });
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
