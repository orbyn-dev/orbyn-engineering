import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { EngineBilledRead, LimitsOverview, UsageReport } from "../../../api/types";
import { UsageBilling } from "../UsageBilling";
import { LimitsView } from "../UsageLimits";
import { UsageView } from "../UsageView";
import { defaultProviderLabel, usageTotals } from "../usageModel";
import { day, engine, model, usageReport } from "../support/usageTestData";

const NOW = Date.parse("2026-12-18T01:00:00Z");
const LIMITS_TITLE = "Provider limits report (current billing period); separate from the Account statement reading";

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

const card = (label: string) => {
  const node = screen
    .getAllByText(label)
    .map((element) => element.closest(".usage-reading-card"))
    .find((element): element is HTMLElement => element instanceof HTMLElement);
  if (!node) throw new Error(`no reading card ${label}`);
  return node;
};

const renderBilling = (report: UsageReport) =>
  render(
    <UsageBilling report={report} days={30} only={null} now={NOW} nameOf={defaultProviderLabel} onTab={() => undefined} />,
  );

const renderOverview = (report: UsageReport) =>
  render(<UsageView report={report} metric="cost" days={30} only={null} nameOf={defaultProviderLabel} onSaved={() => undefined} />);

describe("account billing reconciliation: Cursor statement vs local estimates and organization reporting", () => {
  it("keeps separate estimates, reported charges and currencies in the local window", () => {
    const local = localEngine();
    local.models = [model({ costs_by_currency: [
      { currency: "USD", tokens: 200, reported_cost: 1, estimated_cost: null },
      { currency: "USD", tokens: 500, reported_cost: null, estimated_cost: 9 },
      { currency: "EUR", tokens: 500, reported_cost: 3, estimated_cost: null },
    ] })];
    renderBilling(usageReport([local]));
    const row = screen.getByText("Local measured requests").closest("tr");
    for (const entry of [card("Local measured"), row]) {
      expect(entry).toHaveTextContent("USD reported $1.00");
      expect(entry).toHaveTextContent("USD estimated $9.00");
      expect(entry).toHaveTextContent("EUR reported €3.00");
    }
    expect(row).toHaveTextContent("From this device, local history and imported devices. A reported charge replaces the estimate for the same request and is never added. Each currency is shown separately.");
    expect(row).not.toHaveTextContent("may overlap");
  });

  it("shows Unavailable, never $0, and explains unpriced tokens when local costs have no rate card or reported charge", () => {
    const local = engine({
      engine: "claude",
      models: [model({ model: "atlas-custom-1", estimated_cost: null, costs_by_currency: [], unpriced_tokens: 1200 })],
      days: [day(1200, null)],
    });
    renderBilling(usageReport([local]));
    const localCard = card("Local measured");
    expect(localCard).toHaveTextContent("Unavailable");
    expect(localCard).not.toHaveTextContent("No local cost data");
    expect(localCard).not.toHaveTextContent("$0.00");
    const row = screen.getByText("Local measured requests").closest("tr");
    if (!row) throw new Error("no Local measured requests row");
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
    expect(card("Account billing")).toHaveTextContent("$0.00");
    expect(card("Account billing")).not.toHaveTextContent("Not connected");
    expect(card("Local measured")).toHaveTextContent("$0.0020");
    expect(screen.getByText("Reported")).toBeVisible();
    expect(card("Account billing")).toHaveTextContent("Account read 13–18 Dec 2026; never added to local estimates");
    expect(screen.getByText("Organization reporting")).toBeVisible();
    expect(screen.getByText(/Grok Build \(Cursor\) account statement/)).toBeVisible();
    // A read that found no spend is still not an organization total or a claim about org rows.
    await userEvent.click(screen.getByText("About account billing"));
    expect(screen.queryByText(/Unmatched external use and delayed data stay in their own rows\./)).toBeNull();
    expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
    expect(screen.queryByText("Organization total")).toBeNull();
  });

  it("shows a partial read with known events as partial, never as a complete total", async () => {
    const report = usageReport([localEngine(), cursorEngine(500, read(false))]);
    renderBilling(report);
    expect(card("Account billing")).toHaveTextContent("$5.00");
    expect(card("Account billing")).toHaveTextContent("Partial read (13–18 Dec 2026); reported events known so far; never added to local estimates");
    expect(card("Account billing")).not.toHaveTextContent("Not connected");
    expect(card("Local measured")).toHaveTextContent("$0.0020");
    expect(screen.getByText("Grok Build (Cursor) account statement (partial)")).toBeVisible();
    expect(screen.getByText(/Read 13–18 Dec 2026; selected window 19 Nov – 18 Dec 2026\. Reported events are partial and never added to local estimates\./)).toBeVisible();
    expect(screen.getByText("Partial")).toBeVisible();
    expect(screen.queryByText("Not complete")).toBeNull();
    expect(screen.getByText("Organization reporting")).toBeVisible();
    await userEvent.click(screen.getByText("About account billing"));
    expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
  });

  it("shows a partial read with zero known events as Partial read / Not complete, never $0.00", async () => {
    const report = usageReport([localEngine(), cursorEngine(0, read(false))]);
    renderBilling(report);
    expect(card("Account billing")).toHaveTextContent("Partial read");
    expect(card("Account billing")).toHaveTextContent("No reported events in the account read window (13–18 Dec 2026); a complete zero is not claimed");
    expect(card("Account billing")).not.toHaveTextContent("$0.00");
    expect(screen.getByText("Not complete")).toBeVisible();
    expect(screen.getByText("Grok Build (Cursor) account statement (partial)")).toBeVisible();
    expect(screen.queryByText("$0.00")).toBeNull();
    await userEvent.click(screen.getByText("About account billing"));
    expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
  });

  it("keeps an absent statement Not connected and never turns it into a measured zero", async () => {
    const report = usageReport([localEngine()]);
    renderBilling(report);
    expect(card("Account billing")).toHaveTextContent("Not connected");
    expect(card("Account billing")).not.toHaveTextContent("$0.00");
    expect(screen.getByText("Organization reporting")).toBeVisible();
    const table = screen.getByRole("table");
    expect(within(table).getByText("Account statement")).toBeVisible();
    expect(within(table).getByText("Not reported")).toBeVisible();
    expect(within(table).getByText(/Optional organization billing — not connected\./)).toBeVisible();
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
    expect(card("Account billing")).toHaveTextContent("$5.00");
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

  it("shows both reported and estimated local costs in a mixed window without hiding estimates", () => {
    const base = localEngine();
    const mixed = {
      ...base,
      models: [
        {
          ...base.models[0]!,
          model: "provider-reported-model",
          estimated_cost: null,
          reported_cost: 1.25,
          reported_currency: "USD",
          costs_by_currency: [{ currency: "USD", tokens: 1000, estimated_cost: null, reported_cost: 1.25 }],
        },
        {
          ...base.models[0]!,
          model: "rate-card-estimated-model",
          estimated_cost: 0.45,
          cost_currency: "USD",
          costs_by_currency: [{ currency: "USD", tokens: 500, estimated_cost: 0.45, reported_cost: null }],
        },
      ],
    };
    renderBilling(usageReport([mixed]));
    expect(card("Local measured")).toHaveTextContent("$1.25 reported + $0.45 estimated");
    expect(screen.getAllByText(/\$1\.25 reported \+ \$0\.45 estimated/)).toHaveLength(2);
    expect(
      screen.getByText(/Includes both provider-reported charges.*and rate-card estimates/),
    ).toBeVisible();
  });
});