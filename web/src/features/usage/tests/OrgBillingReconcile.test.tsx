import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { OrgBillingConnection, OrgBillingProviderSupport, OrgBillingReconciliationReport } from "../api";
import type { OrgBillingController } from "../orgBilling/useOrgBilling";
import { ConnectedOrg } from "../orgBilling/OrgBillingReconcile";

const big = (value: number) => value as unknown as bigint;
const connection: OrgBillingConnection = { provider: "openai", status: "connected", org_id: "org-atlas", label: "Atlas Example Org", connected_at: "2026-12-18T09:12:00Z", last_synced_at: "2026-12-18T12:04:00Z" };
const providers: OrgBillingProviderSupport[] = [{ provider: "openai", supported: true, status: "supported", reason: "OpenAI org API", api_endpoints: ["/v1/organization/usage/completions"] }];
const bucket = (tokens: number, amount: number | null) => ({ tokens: big(tokens), costs_by_currency: amount === null ? [] : [{ currency: "USD", amount }] });
const report: OrgBillingReconciliationReport = {
  provider: "openai", since: "2026-12-12T00:00:00Z", until: "2026-12-19T00:00:00Z", reconciled_at: "2026-12-18T12:04:00Z",
  local_summary: { tokens: big(200), request_count: 2, estimated_costs_by_currency: [{ currency: "USD", amount: 1.2 }], reported_costs_by_currency: [] },
  org_statement: { tokens: big(260), input_tokens: big(150), output_tokens: big(100), cache_read_tokens: big(10), cache_write_tokens: big(0), costs_by_currency: [{ currency: "USD", amount: 5 }], usage_pages_fetched: 1, cost_pages_fetched: 1 },
  matched: bucket(200, 2), unmatched_external: bucket(60, 0.3), delayed: bucket(0, null),
  days: [
    { day: "2026-12-17", within_reporting_delay: true, local_tokens: big(200), org_tokens: big(260), matched: bucket(200, 2), unmatched_external: bucket(60, 0.3), delayed: bucket(0, null) },
    { day: "2026-12-16", within_reporting_delay: false, local_tokens: big(5000), org_tokens: big(4000), matched: bucket(4000, 4), unmatched_external: bucket(0, null), delayed: bucket(0, null) },
    { day: "2026-12-15", within_reporting_delay: false, local_tokens: big(0), org_tokens: big(0), matched: bucket(0, null), unmatched_external: bucket(0, 1.25), delayed: bucket(0, null) },
  ],
  caveats: ["OpenAI token counts reflect `/v1/organization/usage/completions`."],
};
const controller = (over: Partial<OrgBillingController> = {}): OrgBillingController => ({
  overview: { connections: [connection], providers }, loading: false, failure: null, connections: [connection], providers,
  reports: { openai: report }, reconcileErrors: {}, reconciling: [], load: async () => undefined,
  connect: async () => connection, disconnect: async () => undefined, reconcile: async () => undefined, ...over,
});
const renderOrg = (over: Partial<OrgBillingController> = {}) => render(
  <ConnectedOrg connection={connection} org={controller(over)} providers={providers} onUpdateKey={vi.fn()} onDisconnect={vi.fn()} />,
);

describe("connected organization reconciliation", () => {
  it.each([
    { estimates: [], expected: "EUR reported €2.50" },
    { estimates: [{ currency: "USD", amount: 1.2 }], expected: "EUR reported €2.50 · USD estimated $1.20" },
  ])("keeps local reported charges separate from estimates and the organization statement: $expected", async ({ estimates, expected }) => {
    const openai = {
      ...report,
      local_summary: {
        ...report.local_summary,
        reported_costs_by_currency: [{ currency: "EUR", amount: 2.5 }],
        estimated_costs_by_currency: estimates,
      },
    };
    renderOrg({ reports: { openai } });
    await userEvent.click(screen.getByText("Reconciliation breakdown & caveats"));
    expect(screen.getByText(expected, { selector: ".org-facts em" })).toBeVisible();
    expect(screen.getByText("$5.00 USD", { selector: ".org-facts b" })).toBeVisible();
  });

  it("draws separate facts, buckets, UTC days, caveats and inline errors", () => {
    const { rerender } = renderOrg();
    const section = screen.getByRole("region", { name: "Organization reporting" });
    expect(section).toHaveAttribute("data-org-billing", "connected");
    expect(section).toHaveAttribute("data-org-provider", "openai");
    expect(within(section).getByText("$5.00 USD", { selector: ".org-facts b" })).toBeInTheDocument();
    expect(section.querySelector("[data-org-bucket=matched]")).toHaveTextContent("200 tokens");
    expect(section.querySelector("[data-org-bucket=unmatched_external]")).toHaveTextContent("$0.30 USD");
    const table = within(section).getByRole("table", { name: "Organization reconciliation by UTC day" });
    const rows = Array.from(table.querySelectorAll("tbody tr"));
    expect(rows.map((row) => row.getAttribute("data-org-day"))).toEqual(["2026-12-17", "2026-12-16", "2026-12-15"]);
    expect(rows[0]).toHaveAttribute("data-within-delay", "true");
    const delayedCells = rows[0]!.querySelectorAll("td");
    expect(delayedCells[1]).toHaveTextContent("200 tokens");
    expect(delayedCells[1]).not.toHaveTextContent("$");
    expect(delayedCells[2]).toHaveTextContent("260 tokens");
    expect(delayedCells[2]).not.toHaveTextContent("$");
    expect(delayedCells[3]).toHaveTextContent("200 tokens");
    expect(delayedCells[3]).toHaveTextContent("$2.00 USD");
    const settledCells = rows[1]!.querySelectorAll("td");
    expect(settledCells[1]).toHaveTextContent("5,000 tokens");
    expect(settledCells[1]).not.toHaveTextContent("$");
    expect(settledCells[2]).toHaveTextContent("4,000 tokens");
    expect(settledCells[2]).not.toHaveTextContent("$");
    const costCells = rows[2]!.querySelectorAll("td");
    expect(costCells[4]).toHaveTextContent("$1.25 USD");
    expect(costCells[4]).not.toHaveTextContent("No external use");
    expect(within(section).getByText("/v1/organization/usage/completions").tagName).toBe("CODE");
    expect(screen.queryByText("$0.00")).toBeNull();
    rerender(<ConnectedOrg connection={connection} org={controller({ reconcileErrors: { openai: { code: "org_billing_rate_limited", message: "slow down" } } })} providers={providers} onUpdateKey={vi.fn()} onDisconnect={vi.fn()} />);
    expect(within(screen.getByRole("region", { name: "Organization reporting" })).getByRole("alert")).toHaveTextContent("The provider asked Orbyn to slow down. Try again in a minute.");
  });

  it("keeps cost-only buckets visible instead of showing an empty dash", () => {
    const costOnly: OrgBillingReconciliationReport = {
      ...report,
      matched: bucket(0, 0),
      unmatched_external: bucket(0, 0.75),
      delayed: bucket(0, 0.05),
      days: [],
    };
    render(
      <ConnectedOrg connection={connection} org={controller({ reports: { openai: costOnly } })} providers={providers} onUpdateKey={vi.fn()} onDisconnect={vi.fn()} />,
    );
    const unmatched = screen.getByRole("region", { name: "Organization reporting" }).querySelector("[data-org-bucket=unmatched_external]");
    const delayed = screen.getByRole("region", { name: "Organization reporting" }).querySelector("[data-org-bucket=delayed]");
    expect(unmatched?.querySelector("b")).toHaveTextContent("$0.75 USD");
    expect(unmatched).toHaveTextContent("In the organization statement, not in local rows; external use or teammates");
    expect(delayed?.querySelector("b")).toHaveTextContent("$0.05 USD");
    expect(screen.getByRole("region", { name: "Organization reporting" }).querySelector("[data-org-bucket=matched]")?.querySelector("b")).toHaveTextContent("—");
    expect(screen.queryByText("$0.00")).toBeNull();
  });
});
