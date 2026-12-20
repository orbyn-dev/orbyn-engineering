import { describe, expect, it } from "vitest";
import { api, type OrgBillingOverview } from "../api";
import { createFakeUsageServer } from "../support/fakeUsageServer";

const overview: OrgBillingOverview = {
  connections: [{ provider: "openai", status: "disconnected" }],
  providers: [{ provider: "openai", supported: true, status: "supported", reason: "OpenAI org API", api_endpoints: ["/v1/organization/usage/completions"] }],
};

describe("org billing API endpoints", () => {
  it("reads the overview, connects, disconnects and reconciles through their routes", async () => {
    const server = createFakeUsageServer();
    server.setOrgBilling(overview);
    server.onOrgBillingConnect((provider, body) => ({ provider, status: "connected", label: body.label }));
    server.onOrgBillingDisconnect((provider) => ({ provider, disconnected: true }));
    server.onOrgBillingReconcile((provider) => ({
      provider, since: "2026-12-12T00:00:00Z", until: "2026-12-19T00:00:00Z", reconciled_at: "2026-12-18T12:04:00Z",
      local_summary: { tokens: 0 as unknown as bigint, request_count: 0, estimated_costs_by_currency: [], reported_costs_by_currency: [] },
      org_statement: { tokens: 0 as unknown as bigint, input_tokens: 0 as unknown as bigint, output_tokens: 0 as unknown as bigint, cache_read_tokens: 0 as unknown as bigint, cache_write_tokens: 0 as unknown as bigint, costs_by_currency: [], usage_pages_fetched: 0, cost_pages_fetched: 0 },
      matched: { tokens: 0 as unknown as bigint, costs_by_currency: [] },
      unmatched_external: { tokens: 0 as unknown as bigint, costs_by_currency: [] },
      delayed: { tokens: 0 as unknown as bigint, costs_by_currency: [] },
      days: [], caveats: [],
    }));
    expect(await api.orgBilling()).toEqual(overview);
    expect(server.orgBillingCalls).toHaveLength(1);
    expect(await api.orgBillingConnect("openai", { admin_api_key: "sk-admin-test", label: "Atlas Example Org" }))
      .toMatchObject({ provider: "openai", status: "connected", label: "Atlas Example Org" });
    expect(server.orgConnectCalls).toEqual([{ provider: "openai", body: { admin_api_key: "sk-admin-test", label: "Atlas Example Org" } }]);
    expect(await api.orgBillingDisconnect("openai")).toEqual({ provider: "openai", disconnected: true });
    expect(server.orgDisconnectCalls).toEqual(["openai"]);
    const report = await api.orgBillingReconcile("openai", "2026-12-12", "2026-12-19");
    expect(report.reconciled_at).toBe("2026-12-18T12:04:00Z");
    expect(server.orgReconcileCalls.map((call) => call.provider)).toEqual(["openai"]);
  });

  it("keeps the server error code on a failed org billing call", async () => {
    const server = createFakeUsageServer();
    server.setOrgBilling(overview);
    server.onOrgBillingConnect(() => new Response(JSON.stringify({ code: "invalid_key", message: "bad key" }), { status: 400, headers: { "Content-Type": "application/json" } }));
    await expect(api.orgBillingConnect("openai", { admin_api_key: "bad" })).rejects.toMatchObject({ code: "invalid_key", status: 400 });
  });
});
