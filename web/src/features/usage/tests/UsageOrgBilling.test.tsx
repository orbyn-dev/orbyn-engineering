import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type {
  OrgBillingConnection, OrgBillingOverview, OrgBillingProviderSupport, OrgBillingReconciliationReport, OrgCurrencyAmount,
  OrgReconciliationBucket, OrgReconciliationDay,
} from "../api";
import { UsageBilling } from "../UsageBilling";
import { connectErrorMessage } from "../orgBilling/orgBillingFormat";
import { apiError, createFakeUsageServer, type FakeUsageServer } from "../support/fakeUsageServer";
import { day, engine, model, orgBig as big, orgUsd as usd, usageReport } from "../support/usageTestData";
import { defaultProviderLabel } from "../usageModel";
import { setViewportWidth } from "../../../test-support";

const NOW = Date.parse("2026-12-18T01:00:00Z");
let server: FakeUsageServer;
beforeEach(() => { server = createFakeUsageServer(); });

const bucket = (tokens: number, costs: OrgCurrencyAmount[] = []): OrgReconciliationBucket => ({ tokens: big(tokens), costs_by_currency: costs });
const supported = (provider: string, reason: string, endpoints: string[]): OrgBillingProviderSupport => ({ provider, supported: true, status: "supported", reason, api_endpoints: endpoints });
const unsupported = (provider: string, reason: string): OrgBillingProviderSupport => ({ provider, supported: false, status: "unsupported", reason, api_endpoints: [] });
const providers = (): OrgBillingProviderSupport[] => [
  supported("openai", "OpenAI Organization Usage & Costs API (requires a separate Admin API key).", ["/v1/organization/usage/completions", "/v1/organization/costs"]),
  supported("anthropic", "Anthropic Usage & Cost Analytics API (requires a separate Admin API key).", ["/v1/organizations/usage_report/messages", "/v1/organizations/cost_report"]),
  unsupported("deepseek", "DeepSeek does not expose an organization billing reconciliation API; local measured usage remains separate."),
  unsupported("opencode", "OpenCode does not expose an organization billing reconciliation API."),
  unsupported("antigravity", "Antigravity does not expose an organization billing reconciliation API."),
  unsupported("pi", "Pi does not expose an organization billing reconciliation API."),
  unsupported("cursor", "Cursor uses account dashboard billing reads rather than an organization billing reconciliation API."),
  unsupported("personal", "Personal subscriptions do not expose an organization billing reconciliation API."),
];
const disconnected = (provider = "openai"): OrgBillingConnection => ({ provider, status: "disconnected" });
const connected = (over: Partial<OrgBillingConnection> = {}): OrgBillingConnection => ({
  provider: "openai", status: "connected", org_id: "org-example-atlas", label: "Atlas Example Org", base_url: "https://api.openai.com",
  connected_at: "2026-12-18T09:12:00Z", last_synced_at: "2026-12-18T12:04:00Z", ...over,
});
const overview = (connections = [disconnected("openai"), disconnected("anthropic")], providerList = providers()): OrgBillingOverview => ({ connections, providers: providerList });
const dayRow = (date: string, withinDelay: boolean, local: number, org: number, matched: OrgReconciliationBucket, unmatched: OrgReconciliationBucket, delayed: OrgReconciliationBucket): OrgReconciliationDay => ({
  day: date, within_reporting_delay: withinDelay, local_tokens: big(local), org_tokens: big(org), matched, unmatched_external: unmatched, delayed,
});
const CAVEATS = [
  "Organization billing statements are kept strictly separate from local rate-card estimates and are never summed into local totals.",
  "Organization-wide spend is never allocated to individual bots or agents.",
  "Local measured totals include all local requests for this provider family and may include personal or subscription usage alongside organization API keys.",
  "OpenAI token counts reflect `/v1/organization/usage/completions`, whereas `/v1/organization/costs` covers organization-wide spend across all OpenAI endpoints.",
  "Local usage within the last 24h reporting lag window is marked delayed, not missing.",
];
const report = (over: Partial<OrgBillingReconciliationReport> = {}): OrgBillingReconciliationReport => ({
  provider: "openai", org_id: "org-example-atlas", since: "2026-12-12T00:00:00Z", until: "2026-12-19T00:00:00Z", reconciled_at: "2026-12-18T12:04:00Z",
  local_summary: { tokens: big(12200), request_count: 4, estimated_costs_by_currency: [usd(4.8)], reported_costs_by_currency: [] },
  org_statement: { tokens: big(12400), input_tokens: big(8000), output_tokens: big(3300), cache_read_tokens: big(1100), cache_write_tokens: big(0), costs_by_currency: [usd(5)], usage_pages_fetched: 1, cost_pages_fetched: 1 },
  matched: bucket(11800, [usd(4.7)]), unmatched_external: bucket(600, [usd(0.3)]), delayed: bucket(400, [usd(0.1)]),
  days: [
    dayRow("2026-12-15", false, 2500, 2900, bucket(2500, [usd(1)]), bucket(400, [usd(0.2)]), bucket(0)),
    dayRow("2026-12-16", false, 4500, 4500, bucket(4500, [usd(1.95)]), bucket(0), bucket(0)),
    dayRow("2026-12-17", true, 4000, 4200, bucket(4000, [usd(1.5)]), bucket(200, [usd(0.1)]), bucket(0)),
    dayRow("2026-12-18", true, 1200, 800, bucket(800, [usd(0.25)]), bucket(0), bucket(400, [usd(0.1)])),
  ],
  caveats: CAVEATS, ...over,
});
const billingReport = () => usageReport([engine({
  engine: "claude", models: [model({ model: "claude-sonnet-4-5", estimated_cost: 4.8, cost_currency: "USD", costs_by_currency: [{ currency: "USD", tokens: 12200, estimated_cost: 4.8, reported_cost: null }], days: [day(12200, 4.8)] })],
  days: [day(12200, 4.8)], estimated_cost: 4.8, cost_currency: "USD", costs_by_currency: [{ currency: "USD", tokens: 12200, estimated_cost: 4.8, reported_cost: null }],
})]);
const renderBilling = () => render(<UsageBilling report={billingReport()} days={30} only={null} now={NOW} nameOf={defaultProviderLabel} />);
function expectOrgStatus(label: string) {
  const row = screen.getByRole("row", { name: /Organization reporting/ });
  expect(row.textContent?.match(new RegExp(label, "gi"))).toHaveLength(1);
  expect(within(row).getByText(label)).toBeVisible();
  return row;
}
const orgSection = () => screen.getByRole("region", { name: "Organization reporting" });

describe("organization billing: disconnected capability view", () => {
  it("renders supported and unsupported providers from the overview, never offering Connect for unsupported ones", async () => {
    server.setOrgBilling(overview());
    const { container } = renderBilling();
    expect(await screen.findByRole("button", { name: "Connect OpenAI" })).toBeVisible();
    const section = orgSection();
    expect(section).toHaveAttribute("data-org-billing", "disconnected");
    expect(section).toHaveAttribute("data-org-status", "disconnected");
    const openai = section.querySelector('[data-org-provider="openai"]');
    const anthropic = section.querySelector('[data-org-provider="anthropic"]');
    expect(openai).toHaveAttribute("data-org-support", "supported");
    expect(anthropic).toHaveAttribute("data-org-support", "supported");
    for (const text of ["OpenAI Organization Usage & Costs API (requires a separate Admin API key).", "/v1/organization/usage/completions", "/v1/organization/costs"]) expect(openai).toHaveTextContent(text);
    for (const text of ["Anthropic Usage & Cost Analytics API (requires a separate Admin API key).", "/v1/organizations/usage_report/messages", "/v1/organizations/cost_report"]) expect(anthropic).toHaveTextContent(text);
    expect(within(section).getByText("Other providers (6) are not supported for organization billing")).toBeVisible();
    for (const entry of providers().filter((item) => !item.supported)) expect(section).toHaveTextContent(entry.reason);
    expect(container.querySelectorAll("[data-org-connect]")).toHaveLength(2);
    expect(screen.queryByRole("button", { name: /Connect (DeepSeek|Cursor|Personal)/ })).toBeNull();
    expect(expectOrgStatus("Not connected")).toHaveTextContent("Optional. Connect a provider below.");
    expect(server.orgBillingCalls).toHaveLength(1);
    expect(server.orgReconcileCalls).toHaveLength(0);
  });
});

it("distinguishes the initial check from a provider list without any connection option", async () => {
  server.setOrgBilling({ ...overview(), providers: providers().filter((item) => !item.supported) });
  renderBilling();
  expectOrgStatus("Checking…");
  await screen.findByText(/Other providers \(6\)/);
  expect(expectOrgStatus("Not connected")).not.toHaveTextContent("Connect a provider");
  expect(screen.queryByRole("button", { name: /^Connect / })).toBeNull();
});

describe("organization billing: connect dialog", () => {
  it("preselects the provider, follows provider copy, sends key plus metadata, and opens the connected view", async () => {
    server.setOrgBilling(overview());
    server.onOrgBillingConnect((provider) => connected({ provider }));
    server.onOrgBillingReconcile(() => apiError("store_error", "metadata store failed", 500));
    renderBilling();
    await userEvent.click(await screen.findByRole("button", { name: "Connect OpenAI" }));
    let dialog = screen.getByRole("dialog", { name: "Connect OpenAI organization billing" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toHaveAttribute("data-org-connect-dialog");
    expect(dialog).toHaveAttribute("data-org-provider", "openai");
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(within(dialog).getByText("Optional details").closest("details")).not.toHaveAttribute("open");
    expect(within(dialog).getByLabelText("Provider")).toHaveValue("openai");
    const key = within(dialog).getByLabelText("Admin API key");
    expect(key).toHaveAttribute("type", "password");
    expect(key).toBeRequired();
    expect(dialog).toHaveTextContent("OpenAI-Organization");
    expect(dialog).toHaveTextContent("system keychain");
    expect(dialog).toHaveTextContent("separate from model keys");
    expect(dialog).toHaveTextContent("never shows it again");
    expect(within(dialog).getByLabelText("Base URL")).toHaveAttribute("placeholder", "https://api.openai.com");
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect OpenAI" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Enter a separate Admin API key without spaces or line breaks.");
    expect(server.orgConnectCalls).toHaveLength(0);
    await userEvent.selectOptions(within(dialog).getByLabelText("Provider"), "anthropic");
    dialog = screen.getByRole("dialog", { name: "Connect Anthropic organization billing" });
    expect(within(dialog).getByRole("button", { name: "Connect Anthropic" })).toBeVisible();
    expect(within(dialog).getByLabelText("Base URL")).toHaveAttribute("placeholder", "https://api.anthropic.com");
    expect(dialog).toHaveTextContent("/v1/organizations/usage_report/messages");
    expect(dialog).not.toHaveTextContent("OpenAI-Organization");
    expect(dialog).toHaveTextContent("Orbyn saves this ID with the connection and doesn’t send it to Anthropic.");
    await userEvent.selectOptions(within(dialog).getByLabelText("Provider"), "openai");
    await userEvent.type(within(dialog).getByLabelText("Admin API key"), "sk-test-admin-key");
    await userEvent.click(within(dialog).getByText("Optional details"));
    expect(within(dialog).getByText("Optional details").closest("details")).toHaveAttribute("open");
    await userEvent.type(within(dialog).getByLabelText("Organization ID"), "org-example-atlas");
    await userEvent.type(within(dialog).getByLabelText("Label"), "Atlas Example Org");
    await userEvent.type(within(dialog).getByLabelText("Base URL"), "http://localhost:8787");
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(server.orgConnectCalls).toHaveLength(0);
    await userEvent.click(screen.getByRole("button", { name: "Connect OpenAI" }));
    dialog = screen.getByRole("dialog", { name: "Connect OpenAI organization billing" });
    await userEvent.type(within(dialog).getByLabelText("Admin API key"), "sk-test-admin-key");
    await userEvent.click(within(dialog).getByText("Optional details"));
    await userEvent.type(within(dialog).getByLabelText("Organization ID"), "org-example-atlas");
    await userEvent.type(within(dialog).getByLabelText("Label"), "Atlas Example Org");
    await userEvent.type(within(dialog).getByLabelText("Base URL"), "http://localhost:8787");
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect OpenAI" }));
    await waitFor(() => expect(server.orgConnectCalls).toHaveLength(1));
    expect(server.orgConnectCalls[0]).toEqual({ provider: "openai", body: { admin_api_key: "sk-test-admin-key", org_id: "org-example-atlas", label: "Atlas Example Org", base_url: "http://localhost:8787" } });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(orgSection()).toHaveAttribute("data-org-billing", "connected"));
    expect(orgSection()).toHaveTextContent("Atlas Example Org · org-example-atlas · Connected 18 Dec 2026 · 09:12 UTC · Last synced 12:04 UTC");
    expect(screen.getByRole("row", { name: /Organization reporting/ })).toHaveTextContent("Connected");
    await waitFor(() => expect(server.orgReconcileCalls.map((call) => call.provider)).toEqual(["openai"]));
  });

});

describe("organization billing: attention, overview failure and disconnect", () => {
  it("confirms disconnect with a focused Cancel, deletes on confirm, and returns to disconnected without touching local history", async () => {
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => apiError("store_error", "metadata store failed", 500));
    server.onOrgBillingDisconnect((provider) => ({ provider, disconnected: true }));
    renderBilling();
    await waitFor(() => expect(orgSection()).toHaveAttribute("data-org-billing", "connected"));
    await userEvent.click(within(orgSection()).getByRole("button", { name: "Disconnect" }));
    let dialog = screen.getByRole("dialog", { name: "Disconnect OpenAI organization billing?" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toHaveAttribute("data-org-disconnect-dialog");
    expect(dialog).toHaveAttribute("data-org-provider", "openai");
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    for (const text of ["Remove the Admin API key for Atlas Example Org from the system keychain and delete this connection. Organization statements and reconciliation stop updating.", "Local measured usage, estimates and imported history stay on this device.", "Chat and model connections are not affected.", "You can reconnect at any time with a new Admin API key.", "If the keychain refuses to delete the key, the connection stays listed so you can retry. Nothing is forgotten quietly."]) expect(dialog).toHaveTextContent(text);
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(server.orgDisconnectCalls).toHaveLength(0);
    expect(orgSection()).toHaveAttribute("data-org-billing", "connected");
    await userEvent.click(within(orgSection()).getByRole("button", { name: "Disconnect" }));
    dialog = screen.getByRole("dialog", { name: "Disconnect OpenAI organization billing?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Disconnect" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.orgDisconnectCalls).toEqual(["openai"]);
    expect(await within(orgSection()).findByRole("button", { name: "Connect OpenAI" })).toBeVisible();
    expect(orgSection()).toHaveAttribute("data-org-billing", "disconnected");
    expect(screen.getByRole("row", { name: /Organization reporting/ })).toHaveTextContent("Not connected");
    expect(screen.queryByText("Organization statement")).toBeNull();
    expect(screen.getByRole("row", { name: /Local measured requests/ })).toHaveTextContent("USD estimated $4.80");
  });

  it("keeps the connection listed with an error when disconnect fails, then allows retry", async () => {
    let failed = false;
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => apiError("store_error", "metadata store failed", 500));
    server.onOrgBillingDisconnect((provider) => {
      if (!failed) { failed = true; return apiError("keychain_blocked", "the keychain refused access for now", 409); }
      return { provider, disconnected: true };
    });
    renderBilling();
    await waitFor(() => expect(orgSection()).toHaveAttribute("data-org-billing", "connected"));
    await userEvent.click(within(orgSection()).getByRole("button", { name: "Disconnect" }));
    const dialog = screen.getByRole("dialog", { name: "Disconnect OpenAI organization billing?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Disconnect" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("the keychain refused access for now");
    expect(orgSection()).toHaveAttribute("data-org-billing", "connected");
    expect(within(dialog).getByRole("button", { name: "Disconnect" })).toBeVisible();
    await userEvent.click(within(dialog).getByRole("button", { name: "Disconnect" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await screen.findByRole("button", { name: "Connect OpenAI" })).toBeVisible();
    expect(orgSection()).toHaveAttribute("data-org-billing", "disconnected");
    expect(server.orgDisconnectCalls).toEqual(["openai", "openai"]);
  });

});

describe("organization billing: connect dialog details", () => {
  it.each([
    ["invalid_key", 400, "the admin API key is invalid", "Enter a separate Admin API key without spaces or line breaks."],
    ["invalid_input", 400, "invalid organization billing base URL: plain http:// is only allowed for loopback hosts", "Base URL must be https://, or http:// only for localhost or loopback hosts. No embedded credentials, query or fragment."],
    ["invalid_input", 400, "invalid organization billing input: org_id contains invalid header or control characters", "Organization ID contains invalid header characters. Use a plain value without line breaks."],
    ["unsupported_provider", 400, "not supported", "OpenAI Organization Usage & Costs API (requires a separate Admin API key)."],
    ["keychain_unavailable", 503, "there is no usable keychain on this computer", "There is no usable keychain on this computer. Nothing was saved."],
    ["keychain_blocked", 409, "the keychain refused access for now", "The system keychain refused access for now. Unlock it or allow Orbyn access, then try again. Nothing was saved."],
    ["keychain_access_denied", 409, "macOS refused this build access", "macOS refused this build access to the saved Admin API key. Re-enter and save the key, or allow Orbyn in Keychain Access, then try again. Nothing was saved."],
    ["keychain_failed", 500, "the keychain failed", "The system keychain failed to write the Admin API key. Nothing was saved."],
    ["store_error", 500, "failed to read or write organization billing metadata", "Organization billing metadata could not be saved. The new keychain entry was rolled back; the previous connection is intact."],
] as const)("shows the connect %s error inline and keeps entered values", async (code, status, message, expected) => {
    server.setOrgBilling(overview());
    server.onOrgBillingConnect(() => apiError(code, message, status));
    renderBilling();
    await userEvent.click(await screen.findByRole("button", { name: "Connect OpenAI" }));
    const dialog = screen.getByRole("dialog", { name: "Connect OpenAI organization billing" });
    await userEvent.type(within(dialog).getByLabelText("Admin API key"), "sk-test-admin-key");
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect OpenAI" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(expected);
    expect(within(dialog).getByLabelText("Admin API key")).toHaveValue("sk-test-admin-key");
    expect(screen.getByRole("dialog", { name: "Connect OpenAI organization billing" })).toBeVisible();
    expect(server.orgConnectCalls).toHaveLength(1);
    expect(server.orgReconcileCalls).toHaveLength(0);
  });

  it("scrubs the submitted Admin API key from fallback connect error messages", async () => {
    const secret = "sk-admin-scrub+key/π";
    const b64NoPad = btoa(String.fromCharCode(...new TextEncoder().encode(secret))).replace(/=+$/, "");
    server.setOrgBilling(overview());
    server.onOrgBillingConnect(() => apiError("invalid_input", `Bad value ${secret} (${b64NoPad})`, 400));
    renderBilling();
    await userEvent.click(await screen.findByRole("button", { name: "Connect OpenAI" }));
    const dialog = screen.getByRole("dialog", { name: "Connect OpenAI organization billing" });
    await userEvent.type(within(dialog).getByLabelText("Admin API key"), secret);
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect OpenAI" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Bad value [removed] ([removed])");
    expect(within(dialog).getByRole("alert").textContent).not.toContain(secret);
    expect(within(dialog).getByRole("alert").textContent).not.toContain(b64NoPad);

    server.onOrgBillingConnect(() => apiError("unexpected_code", `Server boom ${encodeURIComponent(secret)}`, 500));
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect OpenAI" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Server boom [removed]");
    expect(within(dialog).getByRole("alert").textContent).not.toContain(encodeURIComponent(secret));
    expect(connectErrorMessage(new Error(`Boom ${secret}`), "openai", providers(), secret)).toBe("Boom [removed]");
  });

  it("reopens with existing metadata for Update Admin API key and cancels without saving", async () => {
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => apiError("org_billing_forbidden", "forbidden", 502));
    renderBilling();
    await userEvent.click(await screen.findByRole("button", { name: "Update Admin API key" }));
    const dialog = screen.getByRole("dialog", { name: "Connect OpenAI organization billing" });
    expect(within(dialog).getByLabelText("Provider")).toHaveValue("openai");
    expect(within(dialog).getByLabelText("Organization ID")).toHaveValue("org-example-atlas");
    expect(within(dialog).getByLabelText("Label")).toHaveValue("Atlas Example Org");
    expect(within(dialog).getByLabelText("Base URL")).toHaveValue("https://api.openai.com");
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(server.orgConnectCalls).toHaveLength(0);
    expect(orgSection()).toHaveAttribute("data-org-billing", "connected");
  });
});

describe("organization billing: connected reconciliation", () => {
  it("shows separate facts, buckets, UTC-day table, caveats and hooks, never adding the organization total to local estimates", async () => {
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => report());
    renderBilling();
    expect(await screen.findByText("By UTC day")).toBeVisible();
    await waitFor(() => expect(server.orgReconcileCalls.map((call) => call.provider)).toEqual(["openai"]));
    const section = orgSection();
    expect(section).toHaveAttribute("data-org-billing", "connected");
    expect(section).toHaveAttribute("data-org-status", "connected");
    expect(section).toHaveAttribute("data-org-provider", "openai");
    expect(section).toHaveAttribute("data-org-org-id", "org-example-atlas");
    expect(section).toHaveAttribute("data-org-label", "Atlas Example Org");
    expect(section.querySelector(".org-sub")).toHaveTextContent("Atlas Example Org · org-example-atlas · Connected 18 Dec 2026 · 09:12 UTC · Last synced 12:04 UTC · Admin API key stored in the system keychain under Orbyn’s org-billing namespace.");
    expect(within(section).getByText(/Window 12–18 Dec 2026 UTC · Reconciled 12:04 UTC/)).toBeVisible();
    await userEvent.click(within(section).getByText("Reconciliation breakdown & caveats"));
    for (const text of ["12,400", "Input 8,000 · output 3,300 · cache read 1,100 · cache write 0", "12,200 tokens · 4 requests", "USD estimated $4.80", "1 usage · 1 cost"]) expect(within(section).getByText(text)).toBeVisible();
    expect(within(section).getByText("$5.00 USD", { selector: ".org-facts b" })).toBeVisible();
    const matched = section.querySelector('[data-org-bucket="matched"]');
    const unmatched = section.querySelector('[data-org-bucket="unmatched_external"]');
    const delayed = section.querySelector('[data-org-bucket="delayed"]');
    for (const text of ["Matched", "11,800 tokens", "$4.70 USD · Local and organization records agree"]) expect(matched).toHaveTextContent(text);
    for (const text of ["Unmatched external", "600 tokens", "$0.30 USD · In the organization statement, not in local rows; external use or teammates"]) expect(unmatched).toHaveTextContent(text);
    for (const text of ["Delayed", "400 tokens", "$0.10 USD · Local usage within the 24h lag window; not missing"]) expect(delayed).toHaveTextContent(text);
    const table = within(section).getByRole("table", { name: "Organization reconciliation by UTC day" });
    const rows = Array.from(table.querySelectorAll("tbody tr"));
    expect(rows.map((row) => row.getAttribute("data-org-day"))).toEqual(["2026-12-18", "2026-12-17", "2026-12-16", "2026-12-15"]);
    expect(rows[0]).toHaveAttribute("data-within-delay", "true");
    for (const text of ["18 Dec 2026", "Within 24h lag", "1,200 tokens", "800 tokens", "—", "No external use", "400 tokens", "$0.10 USD"]) expect(rows[0]).toHaveTextContent(text);
    const firstCells = rows[0]!.querySelectorAll("td");
    expect(firstCells[1]).not.toHaveTextContent("$");
    expect(firstCells[2]).not.toHaveTextContent("$");
    expect(firstCells[3]).toHaveTextContent("$0.25 USD");
    for (const text of ["17 Dec 2026", "Within 24h lag", "4,000 tokens", "4,200 tokens", "200 tokens", "$0.10 USD", "—", "No delayed use"]) expect(rows[1]).toHaveTextContent(text);
    const secondCells = rows[1]!.querySelectorAll("td");
    expect(secondCells[1]).not.toHaveTextContent("$");
    expect(secondCells[2]).not.toHaveTextContent("$");
    expect(secondCells[3]).toHaveTextContent("$1.50 USD");
    expect(rows[2]).toHaveAttribute("data-within-delay", "false");
    expect(rows[2]).toHaveTextContent("16 Dec 2026");
    expect(rows[2]).not.toHaveTextContent("Within 24h lag");
    const thirdCells = rows[2]!.querySelectorAll("td");
    expect(thirdCells[1]).toHaveTextContent("4,500 tokens");
    expect(thirdCells[1]).not.toHaveTextContent("$");
    expect(thirdCells[2]).not.toHaveTextContent("$");
    expect(thirdCells[3]).toHaveTextContent("$1.95 USD");
    expect(rows[3]).toHaveTextContent("15 Dec 2026");
    const fourthCells = rows[3]!.querySelectorAll("td");
    expect(fourthCells[1]).toHaveTextContent("2,500 tokens");
    expect(fourthCells[1]).not.toHaveTextContent("$");
    expect(fourthCells[2]).toHaveTextContent("2,900 tokens");
    expect(fourthCells[2]).not.toHaveTextContent("$");
    expect(fourthCells[3]).toHaveTextContent("$1.00 USD");
    expect(fourthCells[4]).toHaveTextContent("$0.20 USD");
    expect(within(section).getByText("Caveats")).toBeVisible();
    for (const caveat of CAVEATS.filter((text) => !text.includes("`"))) expect(within(section).getByText(caveat)).toBeVisible();
    expect(within(section).getByText("/v1/organization/usage/completions").tagName).toBe("CODE");
    expect(within(section).getByText("/v1/organization/costs").tagName).toBe("CODE");
    const row = screen.getByRole("row", { name: /Organization reporting/ });
    expect(row).toHaveTextContent("$5.00 USD");
    expect(row).toHaveTextContent("12,400 tokens");
    expect(expectOrgStatus("Connected")).toHaveTextContent("Atlas Example Org · OpenAI.");
    expect(screen.getByText(/Provider and organization statements are shown separately and never added to local estimates\./)).toBeVisible();
    expect(screen.queryByText("$9.80")).toBeNull();
    await userEvent.click(screen.getByText("About account billing"));
    expect(screen.getByText(/Disconnect removes the stored Admin API key and connection metadata; local measured usage, estimates and chat stay\./)).toBeVisible();
    await userEvent.click(within(section).getByRole("button", { name: "Reconcile again" }));
    await waitFor(() => expect(server.orgReconcileCalls).toHaveLength(2));
  });

  it("shows cost-only buckets and does not derive per-day local costs on a settled local-above-org day", async () => {
    const custom = report({
      matched: bucket(0, [usd(0)]),
      unmatched_external: bucket(0, [usd(1.25)]),
      days: [dayRow("2026-12-16", false, 5000, 4000, bucket(4000, [usd(4)]), bucket(0), bucket(0))],
    });
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => custom);
    renderBilling();
    expect(await screen.findByText("By UTC day")).toBeVisible();
    const section = orgSection();
    const unmatched = section.querySelector('[data-org-bucket="unmatched_external"]');
    expect(unmatched?.querySelector("b")).toHaveTextContent("$1.25 USD");
    const row = section.querySelector('[data-org-day="2026-12-16"]')!;
    const cells = row.querySelectorAll("td");
    expect(cells[1]).toHaveTextContent("5,000 tokens");
    expect(cells[1]).not.toHaveTextContent("$");
    expect(cells[2]).toHaveTextContent("4,000 tokens");
    expect(cells[2]).not.toHaveTextContent("$");
    expect(cells[3]).toHaveTextContent("$4.00 USD");
    expect(section).not.toHaveTextContent("$0.00");
  });

  it("uses stacked UTC-day cards at 420px and reads empty buckets as —, never $0.00", async () => {
    setViewportWidth(420);
    const empty = report({
      local_summary: { tokens: big(0), request_count: 0, estimated_costs_by_currency: [], reported_costs_by_currency: [] },
      org_statement: { tokens: big(0), input_tokens: big(0), output_tokens: big(0), cache_read_tokens: big(0), cache_write_tokens: big(0), costs_by_currency: [], usage_pages_fetched: 0, cost_pages_fetched: 0 },
      matched: bucket(0), unmatched_external: bucket(0, [usd(0)]), delayed: bucket(0),
      days: [dayRow("2026-12-18", true, 0, 0, bucket(0, [usd(0)]), bucket(0, [usd(0)]), bucket(0))], caveats: [],
    });
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => empty);
    renderBilling();
    expect(await screen.findByText("By UTC day")).toBeVisible();
    const section = orgSection();
    expect(within(section).queryByRole("table")).toBeNull();
    const cards = section.querySelectorAll(".org-day-card");
    expect(cards).toHaveLength(1);
    expect(cards[0]).toHaveAttribute("data-org-day", "2026-12-18");
    expect(cards[0]).toHaveAttribute("data-within-delay", "true");
    for (const text of ["—", "No external use", "No delayed use"]) expect(cards[0]).toHaveTextContent(text);
    const unmatched = section.querySelector('[data-org-bucket="unmatched_external"]');
    expect(unmatched).toHaveTextContent("—");
    expect(unmatched).toHaveTextContent("In the organization statement, not in local rows; external use or teammates");
    expect(section).not.toHaveTextContent("$0.00");
    expect(screen.getByRole("row", { name: /Organization reporting/ })).toHaveTextContent("—");
  });

  it("keeps the last report and timestamps on a later reconcile failure, then recovers on Retry", async () => {
    let calls = 0;
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => {
      calls += 1;
      if (calls === 2) return apiError("org_billing_rate_limited", "slow down", 429);
      return report(calls >= 3 ? { reconciled_at: "2026-12-18T12:10:00Z" } : {});
    });
    renderBilling();
    expect(await screen.findByText("By UTC day")).toBeVisible();
    const section = orgSection();
    await userEvent.click(within(section).getByRole("button", { name: "Reconcile again" }));
    const alert = await within(section).findByRole("alert");
    expect(alert).toHaveTextContent("The provider asked Orbyn to slow down. Try again in a minute.");
    expect(within(section).getByText(/Window 12–18 Dec 2026 UTC · Reconciled 12:04 UTC/)).toBeVisible();
    await userEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(within(section).getByText(/Window 12–18 Dec 2026 UTC · Reconciled 12:10 UTC/)).toBeVisible());
    expect(within(section).queryByRole("alert")).toBeNull();
  });

  it("shows only connection facts and the inline error for a first-load failure, offering Update Admin API key", async () => {
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => apiError("org_billing_auth_failed", "rejected", 502));
    renderBilling();
    const alert = await screen.findByRole("alert");
    const section = orgSection();
    expect(alert).toHaveTextContent("The provider rejected this Admin API key.");
    expect(within(alert).getByRole("button", { name: "Update Admin API key" })).toBeVisible();
    expect(within(section).queryByText("Organization tokens")).toBeNull();
    expect(within(section).queryByText("By UTC day")).toBeNull();
    expect(within(section).queryByRole("table")).toBeNull();
    expect(section).not.toHaveTextContent("$0.00");
    expect(section.querySelector(".org-sub")).toHaveTextContent("Atlas Example Org");
    expect(screen.queryByText("Organization statement")).toBeNull();
    const row = screen.getByRole("row", { name: /Organization reporting/ });
    expect(expectOrgStatus("Connected")).not.toHaveTextContent("statement shown below");
    expect(row).not.toHaveTextContent("$0.00");
  });

  it.each([
    ["org_billing_forbidden", 502, "forbidden", "This Admin API key does not have organization usage and cost read permissions.", "Update Admin API key"],
    ["org_billing_upstream_error", 502, "upstream", "The provider did not answer. Check the base URL and try again.", "Retry"],
    ["invalid_input", 400, "invalid organization billing base URL: bad scheme", "The base URL is invalid. Update the Admin API key with a valid base URL and try again.", "Update Admin API key"],
    ["invalid_input", 400, "invalid reconciliation time window: bad range", "The reconciliation window is invalid. Try again with a valid UTC window.", "Retry"],
    ["store_error", 500, "metadata store failed", "Organization billing metadata could not be saved. Try again.", "Retry"],
] as const)("maps reconcile %s to an inline message and action without inventing a statement", async (code, status, message, expected, action) => {
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => apiError(code, message, status));
    renderBilling();
    const alert = await screen.findByRole("alert");
    const section = orgSection();
    expect(alert).toHaveTextContent(expected);
    expect(within(alert).getByRole("button", { name: action })).toBeVisible();
    expect(within(section).queryByText("Organization tokens")).toBeNull();
    expect(section).not.toHaveTextContent("$0.00");
  });

  it("shows only the capability reason when reconcile rejects an unsupported provider", async () => {
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => apiError("unsupported_provider", "unsupported", 400));
    renderBilling();
    const alert = await screen.findByRole("alert");
    const section = orgSection();
    expect(alert).toHaveTextContent("OpenAI Organization Usage & Costs API (requires a separate Admin API key).");
    expect(within(alert).queryByRole("button")).toBeNull();
    expect(within(section).queryByText("Organization tokens")).toBeNull();
  });

  it("clears back to the disconnected state on not_connected", async () => {
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => apiError("not_connected", "Organization billing is not connected for provider `openai`.", 404));
    const { container } = renderBilling();
    await waitFor(() => expect(container.querySelector('section[aria-label="Organization reporting"]')).toHaveAttribute("data-org-status", "disconnected"));
    const section = orgSection();
    expect(section).toHaveAttribute("data-org-billing", "disconnected");
    expect(within(section).getByRole("button", { name: "Connect OpenAI" })).toBeVisible();
    expect(screen.getByRole("row", { name: /Organization reporting/ })).toHaveTextContent("Not connected");
    expect(screen.queryByText("Organization statement")).toBeNull();
  });

  it.each([
    ["key_binding_mismatch", 409, "binding_mismatch"], ["keychain_unavailable", 503, "keychain_unavailable"],
    ["keychain_blocked", 409, "keychain_blocked"], ["keychain_access_denied", 409, "keychain_access_denied"], ["keychain_failed", 500, "keychain_failed"],
] as const)("switches to Needs attention on %s without claiming a statement", async (code, status, expectedStatus) => {
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => apiError(code, "needs attention", status));
    renderBilling();
    await waitFor(() => expect(orgSection()).toHaveAttribute("data-org-status", expectedStatus));
    const section = orgSection();
    expect(section).toHaveTextContent("Needs attention");
    expect(within(section).getByRole("button", { name: "Reconnect" })).toBeVisible();
    expect(within(section).getByRole("button", { name: "Disconnect" })).toBeVisible();
    expect(within(section).queryByText("Organization tokens")).toBeNull();
    expectOrgStatus("Needs attention");
    if (code !== "key_binding_mismatch") {
      const before = server.orgBillingCalls.length;
      await userEvent.click(within(section).getByRole("button", { name: "Retry" }));
      await waitFor(() => expect(server.orgBillingCalls.length).toBe(before + 1));
    }
  });

  it("shows stored-keychain attention statuses from the overview without a statement", async () => {
    server.setOrgBilling(overview([{ provider: "anthropic", status: "corrupt_metadata", message: "Stored organization billing metadata is corrupt; reconnect or disconnect to reset." }]));
    const { container } = renderBilling();
    await waitFor(() => expect(container.querySelector('section[aria-label="Organization reporting"]')).toHaveAttribute("data-org-status", "corrupt_metadata"));
    const section = orgSection();
    expect(within(section).getAllByText("Stored organization billing metadata is corrupt; reconnect or disconnect to reset.").length).toBeGreaterThan(0);
    expect(section).toHaveAttribute("data-org-provider", "anthropic");
    expect(within(section).getByRole("button", { name: "Reconnect" })).toBeVisible();
    expect(within(section).getByRole("button", { name: "Disconnect" })).toBeVisible();
    expect(within(section).queryByRole("button", { name: "Retry" })).toBeNull();
    expect(server.orgReconcileCalls).toHaveLength(0);
  });

  it("shows distinct recovery guidance and Retry for keychain_access_denied overview status", async () => {
    server.setOrgBilling(overview([{ provider: "openai", status: "keychain_access_denied" }]));
    const { container } = renderBilling();
    await waitFor(() => expect(container.querySelector('section[aria-label="Organization reporting"]')).toHaveAttribute("data-org-status", "keychain_access_denied"));
    const section = orgSection();
    expect(within(section).getByText(/macOS refused this build access to the saved Admin API key/)).toBeVisible();
    expect(within(section).getByRole("button", { name: "Retry" })).toBeVisible();
    expect(within(section).getByRole("button", { name: "Reconnect" })).toBeVisible();
    expect(within(section).getByRole("button", { name: "Disconnect" })).toBeVisible();
  });
});


describe("organization billing: disconnect status and overview failure", () => {
  it("reports a disconnect response that leaves the connection active", async () => {
    server.setOrgBilling(overview([connected(), disconnected("anthropic")]));
    server.onOrgBillingReconcile(() => report());
    server.onOrgBillingDisconnect((provider) => ({ provider, disconnected: false }));
    renderBilling();
    expect(await screen.findByText("By UTC day")).toBeVisible();
    await userEvent.click(within(orgSection()).getByRole("button", { name: "Disconnect" }));
    const dialog = screen.getByRole("dialog", { name: "Disconnect OpenAI organization billing?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Disconnect" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Organization billing is still connected. Try again.");
    expect(orgSection()).toHaveAttribute("data-org-billing", "connected");
  });
});

describe("organization billing: overview failure", () => {
  it("explains a failed overview, retries, and does not claim Not connected", async () => {
    server.setOrgBilling(apiError("store_error", "Failed to read organization billing metadata.", 500));
    renderBilling();
    expect(await screen.findByText("Couldn’t load organization billing")).toBeVisible();
    expectOrgStatus("Unavailable");
    expect(screen.queryByText(/organization reporting is not connected/)).toBeNull();
    server.setOrgBilling(overview());
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: "Connect OpenAI" })).toBeVisible();
    expect(screen.getByRole("row", { name: /Organization reporting/ })).toHaveTextContent("Not connected");
  });
});
