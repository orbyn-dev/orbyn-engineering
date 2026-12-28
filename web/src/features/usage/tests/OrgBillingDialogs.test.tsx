import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { api, type OrgBillingOverview, type OrgBillingProviderSupport } from "../api";
import { apiError, createFakeUsageServer, deferredResponse, type FakeUsageServer } from "../support/fakeUsageServer";
import { OrgBilling } from "../orgBilling/OrgBilling";
import { useOrgBilling } from "../orgBilling/useOrgBilling";
import { ConnectOrgBillingDialog, DisconnectOrgBillingDialog } from "../orgBilling/OrgBillingDialogs";

let server: FakeUsageServer;
beforeEach(() => { server = createFakeUsageServer(); });
const providers: OrgBillingProviderSupport[] = [
  { provider: "openai", supported: true, status: "supported", reason: "OpenAI Organization Usage & Costs API (requires a separate Admin API key).", api_endpoints: ["/v1/organization/usage/completions", "/v1/organization/costs"] },
  { provider: "anthropic", supported: true, status: "supported", reason: "Anthropic Usage & Cost Analytics API (requires a separate Admin API key).", api_endpoints: ["/v1/organizations/usage_report/messages", "/v1/organizations/cost_report"] },
  { provider: "deepseek", supported: false, status: "unsupported", reason: "No org API.", api_endpoints: [] },
];
const connection = { provider: "openai", status: "connected", org_id: "org-atlas", label: "Atlas Example Org" };

describe("connect organization billing dialog", () => {
  it("preselects the provider, follows provider copy, sends key and metadata, and closes", async () => {
    server.setOrgBilling({ connections: [], providers });
    server.onOrgBillingConnect((provider, body) => ({ provider, status: "connected", label: body.label }));
    const onClose = vi.fn();
    render(<ConnectOrgBillingDialog providers={providers} initialProvider="openai" onClose={onClose} onConnect={(provider, body) => api.orgBillingConnect(provider, body)} />);
    let dialog = screen.getByRole("dialog", { name: "Connect OpenAI organization billing" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toHaveAttribute("data-org-connect-dialog");
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(within(dialog).getByText("Optional details").closest("details")).not.toHaveAttribute("open");
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect OpenAI" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Enter a separate Admin API key without spaces or line breaks.");
    expect(server.orgConnectCalls).toHaveLength(0);
    await userEvent.selectOptions(within(dialog).getByLabelText("Provider"), "anthropic");
    dialog = screen.getByRole("dialog", { name: "Connect Anthropic organization billing" });
    expect(within(dialog).getByLabelText("Base URL")).toHaveAttribute("placeholder", "https://api.anthropic.com");
    expect(dialog).toHaveTextContent("/v1/organizations/usage_report/messages");
    await userEvent.selectOptions(within(dialog).getByLabelText("Provider"), "openai");
    await userEvent.type(within(dialog).getByLabelText("Admin API key"), "sk-test-admin-key");
    await userEvent.click(within(dialog).getByText("Optional details"));
    await userEvent.type(within(dialog).getByLabelText("Organization ID"), "org-atlas");
    await userEvent.type(within(dialog).getByLabelText("Label"), "Atlas Example Org");
    await userEvent.type(within(dialog).getByLabelText("Base URL"), "http://localhost:8787");
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect OpenAI" }));
    await waitFor(() => expect(server.orgConnectCalls).toHaveLength(1));
    expect(server.orgConnectCalls[0]).toEqual({ provider: "openai", body: { admin_api_key: "sk-test-admin-key", org_id: "org-atlas", label: "Atlas Example Org", base_url: "http://localhost:8787" } });
    await waitFor(() => expect(onClose).toHaveBeenCalled());
  });

  it("requires a fresh key and drops the previous endpoint and organization on every provider switch", async () => {
    const user = userEvent.setup();
    const onConnect = vi.fn().mockResolvedValue({ provider: "anthropic", status: "connected" });
    render(<ConnectOrgBillingDialog providers={providers} initialProvider="openai" onClose={vi.fn()} onConnect={onConnect} />);
    const fields = ["Admin API key", "Organization ID", "Label", "Base URL"];
    await user.click(screen.getByText("Optional details"));
    for (const [index, value] of ["fixture-a", "org-a", "Atlas", "https://billing.example.test"].entries()) {
      fireEvent.change(screen.getByLabelText(fields[index]!), { target: { value } });
    }
    await user.selectOptions(screen.getByLabelText("Provider"), "anthropic");
    for (const name of fields) expect(screen.getByLabelText(name)).toHaveValue("");
    const connect = screen.getByRole("button", { name: "Connect Anthropic" });
    await user.click(connect);
    expect(onConnect).not.toHaveBeenCalled();
    await user.type(screen.getByLabelText("Admin API key"), "fixture-b");
    await user.click(connect);
    expect(onConnect).toHaveBeenCalledExactlyOnceWith("anthropic", { admin_api_key: "fixture-b" });
  });

  it("shows connect errors inline and keeps entered values", async () => {
    server.setOrgBilling({ connections: [], providers });
    server.onOrgBillingConnect(() => apiError("invalid_input", "invalid organization billing base URL: bad scheme", 400));
    const onClose = vi.fn();
    render(<ConnectOrgBillingDialog providers={providers} initialProvider="openai" onClose={onClose} onConnect={(provider, body) => api.orgBillingConnect(provider, body)} />);
    const dialog = screen.getByRole("dialog", { name: "Connect OpenAI organization billing" });
    await userEvent.type(within(dialog).getByLabelText("Admin API key"), "sk-test-admin-key");
    await userEvent.click(within(dialog).getByRole("button", { name: "Connect OpenAI" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Base URL must be https://, or http:// only for localhost or loopback hosts. No embedded credentials, query or fragment.");
    expect(within(dialog).getByLabelText("Admin API key")).toHaveValue("sk-test-admin-key");
    expect(dialog).toBeVisible();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("accepts existing metadata and closes on cancel or Escape without saving", async () => {
    const onClose = vi.fn();
    const onConnect = vi.fn();
    render(<ConnectOrgBillingDialog providers={providers} initialProvider="openai" existing={connection} onClose={onClose} onConnect={onConnect} />);
    const dialog = screen.getByRole("dialog", { name: "Connect OpenAI organization billing" });
    expect(within(dialog).getByLabelText("Organization ID")).toHaveValue("org-atlas");
    expect(within(dialog).getByLabelText("Label")).toHaveValue("Atlas Example Org");
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    render(<ConnectOrgBillingDialog providers={providers} initialProvider="openai" onClose={onClose} onConnect={onConnect} />);
    const second = screen.getAllByRole("dialog")[1]!;
    fireEvent(second, new Event("cancel", { cancelable: true }));
    expect(onClose).toHaveBeenCalledTimes(2);
    expect(onConnect).not.toHaveBeenCalled();
  });
});

describe("disconnect organization billing dialog", () => {
  it("focuses Cancel, confirms once, and keeps the dialog open with an error on failure", async () => {
    const onClose = vi.fn();
    const onConfirm = vi.fn().mockRejectedValueOnce(new Error("the keychain refused access for now")).mockResolvedValueOnce(undefined);
    render(<DisconnectOrgBillingDialog connection={connection} onClose={onClose} onConfirm={onConfirm} />);
    const dialog = screen.getByRole("dialog", { name: "Disconnect OpenAI organization billing?" });
    expect(dialog).toHaveAttribute("data-org-disconnect-dialog");
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(dialog).toHaveTextContent("Remove the Admin API key for Atlas Example Org from the system keychain and delete this connection.");
    await userEvent.click(within(dialog).getByRole("button", { name: "Disconnect" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("the keychain refused access for now");
    expect(onClose).not.toHaveBeenCalled();
    await userEvent.click(within(dialog).getByRole("button", { name: "Disconnect" }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(onConfirm).toHaveBeenCalledTimes(2);
  });
});

function BillingWithController() {
  const org = useOrgBilling();
  return <><button onClick={() => void org.load()}>Refresh overview</button><OrgBilling org={org} /></>;
}

it.each(["Disconnect", "Reconnect"])("retires a stale %s dialog when a delayed retry replaces the organization", async (action) => {
  const retry = deferredResponse<OrgBillingOverview>();
  const original = { ...connection, status: "keychain_blocked" };
  server.setOrgBilling({ connections: [original], providers });
  render(<BillingWithController />);
  const button = await screen.findByRole("button", { name: "Retry" });
  server.onOrgBilling(() => retry.promise);
  await userEvent.click(button);
  await userEvent.click(screen.getByRole("button", { name: action }));
  const dialog = screen.getByRole("dialog");
  expect(dialog).toBeVisible();
  const replacement = { ...original, org_id: "org-beta", label: "Beta Example Org" };
  retry.resolve({ connections: [replacement], providers });
  await waitFor(() => expect(dialog).not.toBeInTheDocument());
  expect(server.orgDisconnectCalls).toHaveLength(0);
  expect(server.orgConnectCalls).toHaveLength(0);
  await userEvent.click(screen.getByRole("button", { name: action }));
  const reopened = screen.getByRole("dialog");
  if (action === "Disconnect") expect(reopened).toHaveTextContent("Beta Example Org");
  else expect(within(reopened).getByLabelText("Organization ID")).toHaveValue("org-beta");
});

it("retires initial setup when the provider connects during an overview refresh", async () => {
  const retry = deferredResponse<OrgBillingOverview>();
  server.setOrgBilling({ connections: [], providers });
  render(<BillingWithController />);
  const button = await screen.findByRole("button", { name: "Connect OpenAI" });
  server.onOrgBilling(() => retry.promise);
  server.onOrgBillingReconcile(() => apiError("org_billing_rate_limited", "Retry later", 429));
  await userEvent.click(screen.getByRole("button", { name: "Refresh overview" }));
  await userEvent.click(button);
  const dialog = screen.getByRole("dialog");
  retry.resolve({ connections: [connection], providers });
  await waitFor(() => expect(dialog).not.toBeInTheDocument());
  expect(await screen.findByRole("button", { name: "Disconnect" })).toBeVisible();
  expect(server.orgConnectCalls).toHaveLength(0);
});

it("keeps the same confirmation across a sync-only refresh", async () => {
  const retry = deferredResponse<OrgBillingOverview>();
  const original = { ...connection, status: "keychain_blocked" };
  server.setOrgBilling({ connections: [original], providers });
  render(<BillingWithController />);
  const button = await screen.findByRole("button", { name: "Retry" });
  server.onOrgBilling(() => retry.promise);
  await userEvent.click(button);
  await userEvent.click(screen.getByRole("button", { name: "Disconnect" }));
  const dialog = screen.getByRole("dialog");
  await act(async () => {
    retry.resolve({ connections: [{ ...original, last_synced_at: "2026-12-18T12:04:00Z" }], providers });
    await retry.promise;
  });
  expect(dialog).toBeVisible();
});
