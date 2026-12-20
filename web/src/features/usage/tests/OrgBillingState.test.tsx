import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { api, type OrgBillingConnection, type OrgBillingOverview, type OrgBillingProviderSupport, type OrgBillingReconciliationReport, type OrgCurrencyAmount } from "../api";
import { apiError, createFakeUsageServer, type FakeUsageServer } from "../support/fakeUsageServer";
import {
  connectErrorMessage, formatUtcDate, formatUtcDayWindow, formatUtcTime, orgAttentionMessage, orgMoney, orgProviderLabel, orgStatementCard,
} from "../orgBilling/orgBillingFormat";
import { useOrgBilling } from "../orgBilling/useOrgBilling";

let server: FakeUsageServer;
beforeEach(() => { server = createFakeUsageServer(); });
const big = (value: number) => value as unknown as bigint;
const usd = (amount: number, currency = "USD"): OrgCurrencyAmount => ({ currency, amount });
const provider = (id: string): OrgBillingProviderSupport => ({ provider: id, supported: true, status: "supported", reason: `${id} org API`, api_endpoints: [`/v1/${id}/usage`] });
const connected = (over: Partial<OrgBillingConnection> = {}): OrgBillingConnection => ({ provider: "openai", status: "connected", org_id: "org-atlas", label: "Atlas Example Org", ...over });
const overview = (connections: OrgBillingConnection[] = []): OrgBillingOverview => ({ connections, providers: [provider("openai"), provider("anthropic")] });
const report = (): OrgBillingReconciliationReport => ({
  provider: "openai", since: "2026-12-12T00:00:00Z", until: "2026-12-19T00:00:00Z", reconciled_at: "2026-12-18T12:04:00Z",
  local_summary: { tokens: big(100), request_count: 1, estimated_costs_by_currency: [], reported_costs_by_currency: [] },
  org_statement: { tokens: big(100), input_tokens: big(60), output_tokens: big(40), cache_read_tokens: big(0), cache_write_tokens: big(0), costs_by_currency: [usd(1)], usage_pages_fetched: 1, cost_pages_fetched: 1 },
  matched: { tokens: big(100), costs_by_currency: [usd(1)] }, unmatched_external: { tokens: big(0), costs_by_currency: [] }, delayed: { tokens: big(0), costs_by_currency: [] },
  days: [], caveats: [],
});

describe("org billing formatting", () => {
  it("keeps currencies separate and formats UTC dates, times and windows", () => {
    expect(orgProviderLabel("openai")).toBe("OpenAI");
    expect(orgProviderLabel("custom")).toBe("Custom");
    expect(orgMoney([])).toBe("—");
    expect(orgMoney([usd(5), usd(2.5, "eur")])).toBe("$5.00 USD · €2.50 EUR");
    expect(orgStatementCard([usd(5)])).toEqual({ value: "$5.00", note: "USD · org-wide; never added to local estimates" });
    expect(formatUtcDate("2026-12-18T09:12:00Z")).toBe("18 Dec 2026");
    expect(formatUtcTime("2026-12-18T09:12:00Z")).toBe("09:12 UTC");
    expect(formatUtcDayWindow("2026-12-12T00:00:00Z", "2026-12-19T00:00:00Z")).toBe("12–18 Dec 2026");
    expect(orgAttentionMessage({ status: "corrupt_metadata", message: "ignored" })).toBe("Stored organization billing metadata is corrupt; reconnect or disconnect to reset.");
    expect(orgAttentionMessage({ status: "missing_key" })).toMatch(/missing/);
    expect(orgAttentionMessage({ status: "binding_mismatch" })).toMatch(/does not match/);
  });

  it("maps connect errors to the dialog copy", async () => {
    server.setOrgBilling(overview());
    server.onOrgBillingConnect(() => apiError("invalid_key", "the admin API key is invalid", 400));
    const failure = await api.orgBillingConnect("openai", { admin_api_key: "bad key" }).catch((caught) => caught);
    expect(connectErrorMessage(failure, "openai", overview().providers)).toBe("Enter a separate Admin API key without spaces or line breaks.");
  });
});

describe("org billing controller", () => {
  it("loads the overview, reconciles connected providers and exposes reports", async () => {
    server.setOrgBilling(overview([connected()]));
    server.onOrgBillingReconcile(() => report());
    const { result } = renderHook(() => useOrgBilling());
    await waitFor(() => expect(result.current.overview?.connections[0]?.status).toBe("connected"));
    await waitFor(() => expect(server.orgReconcileCalls).toHaveLength(1));
    await waitFor(() => expect(result.current.reports.openai?.reconciled_at).toBe("2026-12-18T12:04:00Z"));
    expect(result.current.providers.map((entry) => entry.provider)).toEqual(["openai", "anthropic"]);
  });

  it("connects, reconciles and disconnects a provider", async () => {
    server.setOrgBilling(overview());
    server.onOrgBillingConnect((id) => connected({ provider: id }));
    server.onOrgBillingReconcile(() => report());
    server.onOrgBillingDisconnect((id) => ({ provider: id, disconnected: true }));
    const { result } = renderHook(() => useOrgBilling());
    await waitFor(() => expect(result.current.overview).not.toBeNull());
    await act(async () => { await result.current.connect("openai", { admin_api_key: "sk-admin-test" }); });
    await waitFor(() => expect(result.current.reports.openai).toBeDefined());
    expect(result.current.connections.find((entry) => entry.provider === "openai")?.status).toBe("connected");
    await act(async () => { await result.current.disconnect("openai"); });
    expect(result.current.connections.find((entry) => entry.provider === "openai")?.status).toBe("disconnected");
    expect(result.current.reports.openai).toBeUndefined();
  });

  it("keeps the last report on failure and switches to attention or disconnected on status errors", async () => {
    let calls = 0;
    server.setOrgBilling(overview([connected()]));
    server.onOrgBillingReconcile(() => {
      calls += 1;
      if (calls === 1) return report();
      if (calls === 2) return apiError("org_billing_rate_limited", "slow down", 429);
      if (calls === 3) return apiError("key_binding_mismatch", "binding changed", 409);
      return apiError("not_connected", "not connected", 404);
    });
    const { result } = renderHook(() => useOrgBilling());
    await waitFor(() => expect(result.current.reports.openai).toBeDefined());
    await act(async () => { await result.current.reconcile("openai"); });
    expect(result.current.reports.openai).toBeDefined();
    expect(result.current.reconcileErrors.openai?.code).toBe("org_billing_rate_limited");
    await act(async () => { await result.current.reconcile("openai"); });
    expect(result.current.connections.find((entry) => entry.provider === "openai")?.status).toBe("binding_mismatch");
    await act(async () => { await result.current.reconcile("openai"); });
    expect(result.current.connections.find((entry) => entry.provider === "openai")?.status).toBe("disconnected");
  });
});
