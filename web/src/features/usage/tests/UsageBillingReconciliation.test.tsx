import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { EngineBilledRead, LimitsOverview, UsageReport } from "../../../api/types";
import { UsageBilling } from "../UsageBilling";
import { LimitsView } from "../UsageLimits";
import { UsagePage } from "../UsagePage";
import { UsageTokensOverview } from "../UsageTokensOverview";
import { UsageView } from "../UsageView";
import { defaultProviderLabel, usageTotals } from "../usageModel";
import { createFakeUsageServer } from "../support/fakeUsageServer";
import { day, engine, model, usageReport } from "../support/usageTestData";

const NOW = Date.parse("2026-12-18T01:00:00Z");
const LIMITS_TITLE = "Provider limits report (current billing period); separate from the Account statement reading";

beforeEach(() => {
  createFakeUsageServer();
});

const read = (complete: boolean, since = "2026-12-13T00:00:00Z", until = "2026-12-18T00:00:00Z"): EngineBilledRead => ({
  since,
  until,
  fetched_at: until,
  complete,
});

const localEngine = () =>
  engine({
    engine: "claude",
    models: [
      model({
        model: "claude-sonnet-4-5",
        estimated_cost: 0.002,
        cost_currency: "USD",
        pricing_source: "rate_card",
        unpriced_tokens: 0,
        days: [day(1200, 0.002)],
      }),
    ],
    days: [day(1200, 0.002)],
    estimated_cost: 0.002,
    cost_currency: "USD",
    costs_by_currency: [{ currency: "USD", tokens: 1200, estimated_cost: 0.002, reported_cost: null }],
  });

const cursorEngine = (billed_cents?: number, billed_read?: EngineBilledRead) =>
  engine({
    engine: "cursor",
    status: "scanned",
    files_scanned: 0,
    files_skipped: 0,
    history_path: null,
    models: [],
    days: [],
    ...(billed_cents === undefined ? {} : { billed_cents }),
    ...(billed_read === undefined ? {} : { billed_read }),
  });

const limitsOverview = (billed_cents?: number): LimitsOverview => ({
  pooled: [],
  engines: [
    {
      engine: "cursor",
      checked_at: new Date().toISOString(),
      limits: {},
      plan: "Pro",
      ...(billed_cents === undefined ? {} : { billed_cents }),
      windows: [{ id: "totalPercentUsed", label: "Overall", used_percent: 48, window_minutes: 43200, resets_at: new Date(Date.now() + 5 * 24 * 3600_000).toISOString() }],
    },
  ],
  unavailable: [],
});

const billingRow = (label: RegExp) => screen.getByRole("row", { name: label });

const renderBilling = (report: UsageReport) =>
  render(
    <UsageBilling report={report} days={30} only={null} now={NOW} nameOf={defaultProviderLabel} />,
  );

const renderOverview = (report: UsageReport) =>
  render(<UsageView report={report} metric="cost" days={30} only={null} nameOf={defaultProviderLabel} onSaved={() => undefined} />);

describe("account billing reconciliation: Cursor statement vs local estimates and organization reporting", () => {
  it("keeps separate estimates, reported charges and currencies in the local window", async () => {
    const local = localEngine();
    local.models = [model({ costs_by_currency: [
      { currency: "USD", tokens: 200, reported_cost: 1, estimated_cost: null },
      { currency: "USD", tokens: 500, reported_cost: null, estimated_cost: 9 },
      { currency: "EUR", tokens: 500, reported_cost: 3, estimated_cost: null },
    ] })];
    renderBilling(usageReport([local]));
    await waitFor(() => expect(screen.getByRole("region", { name: "Organization reporting" })).toHaveAttribute("data-org-status", "disconnected"));
    const row = billingRow(/Local measured requests/);
    expect(row).toHaveTextContent("USD reported $1.00");
    expect(row).toHaveTextContent("USD estimated $9.00");
    expect(row).toHaveTextContent("EUR reported €3.00");
    expect(row).toHaveTextContent("From this device, local history and imported devices. A reported charge replaces the estimate for the same request. Each currency is shown separately.");
    expect(row).not.toHaveTextContent("may overlap");
  });

  it("shows Unavailable, never $0, and explains unpriced tokens when local costs have no rate card or reported charge", async () => {
    const local = engine({
      engine: "claude",
      models: [model({ model: "atlas-custom-1", estimated_cost: null, costs_by_currency: [], unpriced_tokens: 1200 })],
      days: [day(1200, null)],
    });
    renderBilling(usageReport([local]));
    await waitFor(() => expect(screen.getByRole("region", { name: "Organization reporting" })).toHaveAttribute("data-org-status", "disconnected"));
    const row = billingRow(/Local measured requests/);
    const amount = within(row).getAllByRole("cell")[1];
    expect(amount).toHaveTextContent("Unavailable");
    expect(amount).toHaveTextContent("1,200 tokens");
    expect(amount).not.toHaveTextContent("$0.00");
    expect(row).toHaveTextContent("From this device, local history and imported devices. No rate card or reported charge in this window; costs read Unavailable and unpriced tokens are never $0.00.");
    expect(row).not.toHaveTextContent("may overlap");
    expect(screen.queryByText("No local cost data")).toBeNull();
  });

  it("renders a connected Cursor read with zero spend as a measured $0.00 statement, not Not connected", async () => {
    const report = usageReport([localEngine(), cursorEngine(0, read(true))]);
    renderBilling(report);
    const statementRow = billingRow(/Grok Build \(Cursor\) account statement/);
    expect(statementRow).toHaveTextContent("$0.00");
    expect(statementRow).not.toHaveTextContent("Not connected");
    expect(statementRow).toHaveTextContent("Account read 13–18 Dec 2026.");
    expect(billingRow(/Local measured requests/)).toHaveTextContent("$0.0020");
    expect(screen.getByText("Reported")).toBeVisible();
    expect(screen.getByText(/Provider and organization statements are shown separately and never added to local estimates\./)).toBeVisible();
    expect(screen.getByRole("row", { name: /Organization reporting/ })).toBeVisible();
    // A read that found no spend is still not an organization total or a claim about org rows.
    await userEvent.click(screen.getByText("About account billing"));
    expect(screen.queryByText(/Unmatched external use and delayed data stay in their own rows\./)).toBeNull();
    expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
    expect(screen.queryByText("Organization total")).toBeNull();
  });

  it("shows a partial read with known events as partial, never as a complete total", async () => {
    const report = usageReport([localEngine(), cursorEngine(500, read(false))]);
    renderBilling(report);
    const statementRow = billingRow(/Grok Build \(Cursor\) account statement \(partial\)/);
    expect(statementRow).toHaveTextContent("$5.00");
    expect(statementRow).toHaveTextContent("Read 13–18 Dec 2026; selected window 19 Nov – 18 Dec 2026.");
    expect(statementRow).not.toHaveTextContent("Not connected");
    expect(billingRow(/Local measured requests/)).toHaveTextContent("$0.0020");
    expect(screen.getByText("Partial")).toBeVisible();
    expect(screen.queryByText("Not complete")).toBeNull();
    expect(screen.getByRole("row", { name: /Organization reporting/ })).toBeVisible();
    await userEvent.click(screen.getByText("About account billing"));
    expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
  });

  it("shows a partial read with zero known events as Partial read / Not complete, never $0.00", async () => {
    const report = usageReport([localEngine(), cursorEngine(0, read(false))]);
    renderBilling(report);
    const statementRow = billingRow(/Grok Build \(Cursor\) account statement \(partial\)/);
    expect(statementRow).toHaveTextContent("Not complete");
    expect(statementRow).not.toHaveTextContent("$0.00");
    expect(screen.queryByText("$0.00")).toBeNull();
    await userEvent.click(screen.getByText("About account billing"));
    expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
  });

  it("keeps an absent statement Not connected and never turns it into a measured zero", async () => {
    const report = usageReport([localEngine()]);
    renderBilling(report);
    const statementRow = billingRow(/Account statement/);
    expect(statementRow).toHaveTextContent("Not connected");
    expect(statementRow).toHaveTextContent("Not reported");
    expect(statementRow).not.toHaveTextContent("$0.00");
    const table = screen.getByRole("table", { name: "Billing sources" });
    expect(await within(table).findByRole("row", { name: /Organization reporting.*Not connected/ })).toBeVisible();
    await userEvent.click(screen.getByText("About account billing"));
    expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
    expect(screen.queryByText(/Unmatched external use and delayed data stay in their own rows\./)).toBeNull();
  });

  it("keeps limits billed_cents zero and absent apart and labels the limits path separately", () => {
    const { rerender } = render(<LimitsView data={limitsOverview(0)} nameOf={defaultProviderLabel} />);
    expect(screen.getByText("$0.00 billed")).toBeInTheDocument();
    expect(screen.getByTitle(LIMITS_TITLE)).toBeInTheDocument();
    rerender(<LimitsView data={limitsOverview()} nameOf={defaultProviderLabel} />);
    expect(screen.queryByText("$0.00 billed")).not.toBeInTheDocument();
    expect(screen.queryByText(/billed/)).not.toBeInTheDocument();
  });

  it("keeps the limits RPC billed amount and the report account statement as separate paths, never added", () => {
    const { unmount } = render(<LimitsView data={limitsOverview(1240)} nameOf={defaultProviderLabel} />);
    expect(screen.getByText("$12.40 billed")).toBeInTheDocument();
    expect(screen.getByTitle(LIMITS_TITLE)).toBeInTheDocument();
    unmount();
    const report = usageReport([localEngine(), cursorEngine(500, read(true))]);
    const billing = renderBilling(report);
    expect(billingRow(/Grok Build \(Cursor\) account statement/)).toHaveTextContent("$5.00");
    expect(screen.queryByText("$12.40 billed")).toBeNull();
    expect(screen.queryByText("$17.40")).toBeNull();
    billing.unmount();
    renderOverview(report);
    expect(screen.getByText("Account statement")).toBeVisible();
    expect(screen.getAllByText(/\$5\.00/).length).toBeGreaterThan(0);
    expect(screen.queryByText(/\$17\.40/)).toBeNull();
    expect(screen.queryByText("Account billed")).toBeNull();
  });

  it("shows Account statement $0.00 for a complete measured zero but no tile when absent", () => {
    const zero = usageReport([localEngine(), cursorEngine(0, read(true))]);
    const totals = usageTotals(zero.engines, 30, new Date(NOW));
    expect(totals.billedCents).toBe(0);
    expect(totals.billedPartial).toBe(false);
    const { rerender } = renderOverview(zero);
    expect(screen.getByText("Account statement")).toBeVisible();
    expect(screen.getAllByText("$0.00").length).toBeGreaterThan(0);
    expect(screen.queryByText("Account billed")).toBeNull();
    rerender(<UsageView report={usageReport([localEngine()])} metric="cost" days={30} only={null} nameOf={defaultProviderLabel} onSaved={() => undefined} />);
    expect(screen.queryByText("Account statement")).toBeNull();
  });

  it("shows Account statement Partial read for a partial zero and partial known amount in UsageView", () => {
    const partialZero = usageReport([localEngine(), cursorEngine(0, read(false))]);
    const zeroTotals = usageTotals(partialZero.engines, 30, new Date(NOW));
    expect(zeroTotals.billedPartial).toBe(true);
    const { rerender } = renderOverview(partialZero);
    expect(screen.getByText("Account statement")).toBeVisible();
    expect(screen.getByText("Partial read")).toBeVisible();
    expect(screen.getByText("Partial read; reported events only")).toBeVisible();
    rerender(<UsageView report={usageReport([localEngine(), cursorEngine(500, read(false))])} metric="cost" days={30} only={null} nameOf={defaultProviderLabel} onSaved={() => undefined} />);
    expect(screen.getByText(/\$5\.00 billed · partial/)).toBeVisible();
    expect(screen.getByText("Partial read; reported events only")).toBeVisible();
  });
});

describe("UX-370: UsageTokensOverview Estimated cost and Account statement summary cards", () => {
  const overviewNode = (report: UsageReport, onSelectTab?: (tab: "cost" | "billing") => void) => (
    <UsageTokensOverview report={report} requests={null} days={30} only={null} now={NOW} nameOf={defaultProviderLabel} onSelectTab={onSelectTab} />
  );
  const summary = () => screen.getByRole("region", { name: "Cost and billing summary" });

  it("shows empty, free, priced, unpriced, mixed, reported+unpriced, and multi-currency cost summaries honestly", () => {
    const { rerender } = render(overviewNode(usageReport([])));
    expect(summary()).toHaveTextContent("Estimated costUnavailableNo model usage in this range");
    expect(summary()).toHaveTextContent("Account statementNot reportedNo provider statement in this range");

    rerender(overviewNode(usageReport([engine({ models: [model({ estimated_cost: null, pricing_source: "free", costs_by_currency: [], unpriced_tokens: 0 })] })])));
    expect(summary()).toHaveTextContent("FreeFree tier or local models");

    rerender(overviewNode(usageReport([localEngine()])));
    expect(summary()).toHaveTextContent("Estimated cost$0.0020API rate-card estimate");

    rerender(overviewNode(usageReport([engine({ models: [model({ estimated_cost: null, costs_by_currency: [], unpriced_tokens: 1200 })] })])));
    expect(summary()).toHaveTextContent("UnpricedPricing unavailable for these models");
    expect(summary()).not.toHaveTextContent("$0.00");

    rerender(overviewNode(usageReport([engine({
      models: [
        model({ estimated_cost: 1.5, cost_currency: "USD", pricing_source: "rate_card", unpriced_tokens: 0, costs_by_currency: [{ currency: "USD", tokens: 1000, estimated_cost: 1.5, reported_cost: null }] }),
        model({ model: "custom", estimated_cost: null, costs_by_currency: [], unpriced_tokens: 400 }),
      ],
    })])));
    expect(summary()).toHaveTextContent("$1.50API rate-card estimate · some usage is unpriced");

    rerender(overviewNode(usageReport([engine({
      models: [
        model({ estimated_cost: null, reported_cost: 2, pricing_source: "reported", unpriced_tokens: 0, costs_by_currency: [{ currency: "USD", tokens: 800, estimated_cost: null, reported_cost: 2 }, { currency: "EUR", tokens: 400, estimated_cost: null, reported_cost: 3 }] }),
        model({ model: "custom", estimated_cost: null, costs_by_currency: [], unpriced_tokens: 300 }),
      ],
    })])));
    expect(summary()).toHaveTextContent("$2.00 · €3.00Reported by provider · some usage is unpriced");

    rerender(overviewNode(usageReport([engine({
      models: [model({ estimated_cost: 1, reported_cost: 2, pricing_source: "mixed", unpriced_tokens: 0, costs_by_currency: [{ currency: "USD", tokens: 1200, estimated_cost: 1, reported_cost: 2 }] })],
    })])));
    expect(summary()).toHaveTextContent("$3.00Reported and estimated");
  });

  it("shows reported, partial, and partial-zero account statements honestly without adding to local estimate", () => {
    const { rerender } = render(overviewNode(usageReport([localEngine(), cursorEngine(500, read(true))])));
    expect(summary()).toHaveTextContent("$0.0020");
    expect(summary()).toHaveTextContent("$5.00Reported by Grok Build (Cursor)");

    rerender(overviewNode(usageReport([localEngine(), cursorEngine(500, read(false))])));
    expect(summary()).toHaveTextContent("$5.00");
    expect(summary()).toHaveTextContent("Grok Build (Cursor) · Partial read · reported events only");

    rerender(overviewNode(usageReport([localEngine(), cursorEngine(0, read(false))])));
    const statementCard = within(summary()).getByText("Account statement").closest(".usage-reading-card") as HTMLElement;
    expect(statementCard).toHaveTextContent("Partial readGrok Build (Cursor) · Reported events only; full statement unavailable");
    expect(statementCard).not.toHaveTextContent("$0.00");
  });

  it("switches to Cost and Account billing tabs when clicking card links on UsagePage", async () => {
    const user = userEvent.setup();
    const server = createFakeUsageServer();
    server.setUsage(usageReport([localEngine(), cursorEngine(500, read(true))]));
    render(<UsagePage />);
    const region = await screen.findByRole("region", { name: "Cost and billing summary" });
    await user.click(within(region).getByRole("button", { name: "Cost details" }));
    expect(screen.getByRole("tab", { name: "Cost" })).toHaveAttribute("aria-selected", "true");
    await user.click(screen.getByRole("tab", { name: "Tokens" }));
    await user.click(within(await screen.findByRole("region", { name: "Cost and billing summary" })).getByRole("button", { name: "Account billing" }));
    expect(screen.getByRole("tab", { name: "Account billing" })).toHaveAttribute("aria-selected", "true");
  });
});
