import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { api, type OrgBillingConnection, type OrgBillingOverview, type OrgBillingProviderSupport, type OrgBillingReconciliationReport } from "../api";
import { apiError, createFakeUsageServer, deferredResponse, type FakeUsageServer } from "../support/fakeUsageServer";
import { orgBig as big, orgUsd as usd } from "../support/usageTestData";
import {
  connectErrorMessage, formatUtcDate, formatUtcDayWindow, formatUtcTime, orgAttentionMessage, orgMoney, orgProviderLabel,
} from "../orgBilling/orgBillingFormat";
import { useOrgBilling } from "../orgBilling/useOrgBilling";

let server: FakeUsageServer;
beforeEach(() => { server = createFakeUsageServer(); });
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

describe("organization billing request ownership", () => {
  it.each(["success", "org_billing_connection_changed", "not_connected", "key_binding_mismatch", "org_billing_rate_limited"])(
    "ignores a late %s and keeps the replacement request pending after reconnect",
    async (outcome) => {
      const old = deferredResponse<OrgBillingReconciliationReport>();
      const fresh = deferredResponse<OrgBillingReconciliationReport>();
      const replacement = connected({ org_id: "org-beta", label: "Beta" });
      server.setOrgBilling(overview([connected()]));
      server.onOrgBillingReconcile(() => old.promise);
      server.onOrgBillingConnect(() => replacement);
      const { result } = renderHook(() => useOrgBilling());
      await waitFor(() => expect(result.current.reconciling).toEqual(["openai"]));
      await act(async () => { await result.current.disconnect("openai"); });
      expect(result.current.reconciling).toEqual([]);
      server.onOrgBillingReconcile(() => fresh.promise);
      await act(async () => { await result.current.connect("openai", { admin_api_key: "test-key" }); });
      expect(server.orgReconcileCalls).toHaveLength(2);
      await act(async () => {
        if (outcome === "success") old.resolve(report());
        else old.fail(outcome, "previous organization", 409);
      });
      expect(result.current.connections).toEqual([replacement]);
      expect(result.current.reconciling).toEqual(["openai"]);
      expect(result.current.reports).toEqual({});
      expect(result.current.reconcileErrors).toEqual({});
      await act(async () => { await result.current.reconcile("openai"); });
      expect(server.orgReconcileCalls).toHaveLength(2);
      const current = report();
      current.org_statement.tokens = big(250);
      await act(async () => { fresh.resolve(current); });
      await waitFor(() => expect(result.current.reports.openai?.org_statement.tokens).toBe(big(250)));
      expect(result.current.reconciling).toEqual([]);
    },
  );

  it("keeps replacement totals when a refresh from the previous connection finishes last", async () => {
    server.setOrgBilling(overview([connected()]));
    server.onOrgBillingReconcile(() => report());
    const { result } = renderHook(() => useOrgBilling());
    await waitFor(() => expect(result.current.reports.openai).toBeDefined());
    const old = deferredResponse<OrgBillingReconciliationReport>();
    server.onOrgBillingReconcile(() => old.promise);
    let refresh!: Promise<void>;
    act(() => { refresh = result.current.reconcile("openai"); });
    await waitFor(() => expect(server.orgReconcileCalls).toHaveLength(2));
    const fresh = report();
    fresh.org_statement.tokens = big(300);
    server.onOrgBillingReconcile(() => fresh);
    server.onOrgBillingConnect(() => connected({ org_id: "org-beta" }));
    await act(async () => { await result.current.connect("openai", { admin_api_key: "test-key" }); });
    await waitFor(() => expect(result.current.reports.openai?.org_statement.tokens).toBe(big(300)));
    await act(async () => { old.resolve(report()); await refresh; });
    expect(result.current.reports.openai?.org_statement.tokens).toBe(big(300));
    expect(result.current.reconciling).toEqual([]);
  });

  it("refreshes a changed organization without replacing an unrelated provider's report", async () => {
    const other = connected({ provider: "anthropic" });
    server.setOrgBilling(overview([connected(), other]));
    server.onOrgBillingReconcile((provider) => ({ ...report(), provider }));
    const { result } = renderHook(() => useOrgBilling());
    await waitFor(() => expect(Object.keys(result.current.reports)).toHaveLength(2));
    const previous = result.current.reports.anthropic;
    const pending = deferredResponse<OrgBillingReconciliationReport>();
    server.onOrgBillingReconcile(() => pending.promise);
    server.setOrgBilling(overview([connected({ org_id: "org-beta" }), other]));
    await act(async () => { await result.current.load(); });
    expect(result.current.reports.openai).toBeUndefined();
    expect(result.current.reports.anthropic).toBe(previous);
    expect(result.current.reconciling).toEqual(["openai"]);
    await act(async () => { pending.resolve(report()); });
  });

  it.each([
    ["not_connected", "disconnected"],
    ["keychain_blocked", "keychain_blocked"],
  ])("keeps a newer %s result when another provider refreshes the overview", async (code, status) => {
    const other = connected({ provider: "anthropic" });
    server.setOrgBilling(overview([connected(), { ...other, status: "keychain_blocked" }]));
    server.onOrgBillingReconcile((provider) => ({ ...report(), provider }));
    const { result } = renderHook(() => useOrgBilling());
    await waitFor(() => expect(result.current.reports.openai).toBeDefined());

    const old = deferredResponse<OrgBillingOverview>();
    server.onOrgBilling(() => old.promise);
    let refresh!: Promise<void>;
    act(() => { refresh = result.current.load(); });
    server.onOrgBillingReconcile(() => apiError(code, "connection unavailable", 409));
    await act(async () => { await result.current.reconcile("openai"); });
    expect(result.current.connections[0]?.status).toBe(status);

    server.onOrgBillingReconcile((provider) => ({ ...report(), provider }));
    await act(async () => { old.resolve(overview([connected(), other])); await refresh; });
    await waitFor(() => expect(result.current.reports.anthropic).toBeDefined());
    expect(result.current.connections[0]?.status).toBe(status);
    expect(result.current.reports.openai).toBeUndefined();
    expect(server.orgReconcileCalls).toHaveLength(3);

    server.onOrgBilling(() => overview([connected(), other]));
    await act(async () => { await result.current.load(); });
    await waitFor(() => expect(result.current.reports.openai).toBeDefined());
    expect(server.orgReconcileCalls).toHaveLength(4);
  });

  it("does not restore an old overview after updating the key on the same account", async () => {
    const old = deferredResponse<OrgBillingOverview>();
    const updated = connected({ connected_at: "2026-12-19T12:00:00Z" });
    server.setOrgBilling(overview([connected()]));
    server.onOrgBillingReconcile(() => report());
    server.onOrgBillingConnect(() => updated);
    const { result } = renderHook(() => useOrgBilling());
    await waitFor(() => expect(result.current.reports.openai).toBeDefined());
    server.onOrgBilling(() => old.promise);
    let refresh!: Promise<void>;
    act(() => { refresh = result.current.load(); });
    await act(async () => { await result.current.connect("openai", { admin_api_key: "test-key" }); });
    await act(async () => { old.resolve(overview([connected()])); await refresh; });
    expect(result.current.connections).toEqual([updated]);
    expect(result.current.loading).toBe(false);
    expect(server.orgReconcileCalls).toHaveLength(2);
  });
});

it("withholds another organization's report until the overview confirms the new connection", async () => {
  server.setOrgBilling(overview([connected()]));
  server.onOrgBillingReconcile(() => ({ ...report(), org_id: "org-atlas" }));
  const { result } = renderHook(() => useOrgBilling());
  await waitFor(() => expect(result.current.reports.openai?.org_id).toBe("org-atlas"));
  server.onOrgBillingReconcile(() => ({ ...report(), org_id: "org-beta" }));
  await act(async () => { await result.current.reconcile("openai"); });
  expect(result.current.reports.openai).toBeUndefined();
  expect(result.current.reconcileErrors.openai?.code).toBe("organization_changed");
  expect(result.current.reconciling).toEqual([]);
  expect(server.orgReconcileCalls).toHaveLength(2);
  // Both Retry and Reconcile again call the public controller action.
  await act(async () => { await result.current.reconcile("openai"); });
  expect(server.orgBillingCalls).toHaveLength(2);
  expect(server.orgReconcileCalls).toHaveLength(2);
  expect(result.current.reconcileErrors.openai?.code).toBe("organization_changed");
  server.setOrgBilling(overview([connected({ org_id: "org-beta", label: "Beta" })]));
  await act(async () => { await result.current.reconcile("openai"); });
  expect(server.orgBillingCalls).toHaveLength(3);
  await waitFor(() => expect(result.current.reports.openai?.org_id).toBe("org-beta"));
  expect(result.current.reconcileErrors.openai).toBeUndefined();
  expect(server.orgReconcileCalls).toHaveLength(3);
});

it("accepts a reported organization when the connection omits its optional ID", async () => {
  server.setOrgBilling(overview([{ provider: "openai", status: "connected" }]));
  server.onOrgBillingReconcile(() => ({ ...report(), org_id: "org-atlas" }));
  const { result } = renderHook(() => useOrgBilling());
  await waitFor(() => expect(result.current.reports.openai?.org_id).toBe("org-atlas"));
});

it.each(["rotated", "disconnected"])("discards old totals and refreshes the %s connection before retrying", async (change) => {
  const current = connected({ connected_at: "2026-12-01T00:00:00Z" });
  server.setOrgBilling(overview([current]));
  server.onOrgBillingReconcile(() => report());
  const { result } = renderHook(() => useOrgBilling());
  await waitFor(() => expect(result.current.reports.openai).toBeDefined());
  server.onOrgBillingReconcile(() => apiError("org_billing_connection_changed", "Connection changed", 409));
  await act(async () => { await result.current.reconcile("openai"); });
  expect(result.current.reports.openai).toBeUndefined();
  expect(result.current.reconcileErrors.openai?.code).toBe("org_billing_connection_changed");
  expect(server.orgReconcileCalls).toHaveLength(2);

  server.setOrgBilling(apiError("store_error", "Unavailable", 500));
  await act(async () => { await result.current.reconcile("openai"); });
  expect(result.current.failure?.code).toBe("store_error");
  expect(result.current.reports.openai).toBeUndefined();
  expect(result.current.reconcileErrors.openai?.code).toBe("org_billing_connection_changed");
  expect(server.orgReconcileCalls).toHaveLength(2);

  // Key rotation can leave every public field, including connected_at, unchanged.
  const replacement = change === "rotated" ? current : { provider: "openai", status: "disconnected" };
  server.setOrgBilling(overview([replacement]));
  server.onOrgBillingReconcile(() => {
    const fresh = report();
    fresh.org_statement.tokens = big(250);
    return fresh;
  });
  await act(async () => { await result.current.reconcile("openai"); });
  expect(server.orgBillingCalls).toHaveLength(3);
  expect(result.current.failure).toBeNull();
  expect(result.current.connections).toEqual([replacement]);
  expect(result.current.reconcileErrors.openai).toBeUndefined();
  if (change === "rotated") {
    await waitFor(() => expect(result.current.reports.openai?.org_statement.tokens).toBe(big(250)));
    expect(server.orgReconcileCalls).toHaveLength(3);
  } else {
    expect(result.current.reports.openai).toBeUndefined();
    expect(server.orgReconcileCalls).toHaveLength(2);
  }
});
