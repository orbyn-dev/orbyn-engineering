import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { OrgBillingConnection, OrgBillingOverview, OrgBillingProviderSupport } from "../api";
import { UsageBilling } from "../UsageBilling";
import { apiError, createFakeUsageServer, type FakeUsageServer } from "../support/fakeUsageServer";
import { day, engine, model, usageReport } from "../support/usageTestData";
import { defaultProviderLabel } from "../usageModel";

const NOW = Date.parse("2026-12-18T01:00:00Z");
let server: FakeUsageServer;
beforeEach(() => { server = createFakeUsageServer(); });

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
const billingReport = () => usageReport([engine({
  engine: "claude", models: [model({ model: "claude-sonnet-4-5", estimated_cost: 4.8, cost_currency: "USD", costs_by_currency: [{ currency: "USD", tokens: 12200, estimated_cost: 4.8, reported_cost: null }], days: [day(12200, 4.8)] })],
  days: [day(12200, 4.8)], estimated_cost: 4.8, cost_currency: "USD", costs_by_currency: [{ currency: "USD", tokens: 12200, estimated_cost: 4.8, reported_cost: null }],
})]);
const renderBilling = () => render(<UsageBilling report={billingReport()} days={30} only={null} now={NOW} nameOf={defaultProviderLabel} onTab={() => undefined} />);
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
    expect(screen.getByRole("row", { name: /Organization reporting/ })).toHaveTextContent("Optional organization billing — not connected. Connect OpenAI or Anthropic below.");
    expect(server.orgBillingCalls).toHaveLength(1);
    expect(server.orgReconcileCalls).toHaveLength(0);
  });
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
    expect(within(dialog).getByLabelText("Base URL")).toHaveAttribute("placeholder", "https://api.openai.com");
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect OpenAI" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Enter a separate Admin API key without spaces or line breaks.");
    expect(server.orgConnectCalls).toHaveLength(0);
    await userEvent.selectOptions(within(dialog).getByLabelText("Provider"), "anthropic");
    dialog = screen.getByRole("dialog", { name: "Connect Anthropic organization billing" });
    expect(within(dialog).getByRole("button", { name: "Connect Anthropic" })).toBeVisible();
    expect(within(dialog).getByLabelText("Base URL")).toHaveAttribute("placeholder", "https://api.anthropic.com");
    expect(dialog).toHaveTextContent("/v1/organizations/usage_report/messages");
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
    expect(screen.getByText("Local measured").closest(".usage-reading-card")).toHaveTextContent("USD estimated $4.80");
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
