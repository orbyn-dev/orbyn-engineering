import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { LimitsOverview, UsageReport } from "../../../api/types";
import { UsageBilling } from "../UsageBilling";
import { LimitsView } from "../UsageLimits";
import { UsageView } from "../UsageView";
import { defaultProviderLabel, usageTotals } from "../usageModel";
import { day, engine, model, usageReport } from "../support/usageTestData";

const NOW = Date.parse("2026-12-18T01:00:00Z");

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

const cursorEngine = (billed_cents?: number) =>
  engine({
    engine: "cursor",
    status: "scanned",
    files_scanned: 0,
    files_skipped: 0,
    history_path: null,
    models: [],
    days: [],
    ...(billed_cents === undefined ? {} : { billed_cents }),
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

describe("account billing reconciliation: Cursor statement vs local estimates and organization reporting", () => {
  it("renders a connected Cursor read with zero spend as a measured $0.00 statement, not Not connected", () => {
    const report = usageReport([localEngine(), cursorEngine(0)]);
    renderBilling(report);
    expect(card("Account billing")).toHaveTextContent("$0.00");
    expect(card("Account billing")).not.toHaveTextContent("Not connected");
    expect(card("Local measured")).toHaveTextContent("$0.0020");
    expect(screen.getByText("Reported events")).toBeVisible();
    expect(screen.getByText("Organization reporting")).toBeVisible();
    expect(screen.getByText(/Grok Build \(Cursor\) account statement/)).toBeVisible();
    // A read that found no spend is still not an organization total or a claim about org rows.
    expect(screen.queryByText(/Unmatched external use and delayed data stay in their own rows\./)).toBeNull();
    expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
    expect(screen.queryByText("Organization total")).toBeNull();
  });

  it("keeps an absent statement Not connected and never turns it into a measured zero", () => {
    const report = usageReport([localEngine()]);
    renderBilling(report);
    expect(card("Account billing")).toHaveTextContent("Not connected");
    expect(card("Account billing")).not.toHaveTextContent("$0.00");
    expect(screen.getByText("Organization reporting")).toBeVisible();
    const table = screen.getByRole("table");
    expect(within(table).getByText("Account statement")).toBeVisible();
    expect(within(table).getByText("Not reported")).toBeVisible();
    expect(screen.getAllByText(/Organization reporting is optional and separately authorized/).length).toBeGreaterThan(0);
    expect(screen.getByText(/When organization reporting is connected, unmatched external use and delayed data stay in their own rows; it is not connected here\./)).toBeVisible();
    expect(screen.queryByText(/Unmatched external use and delayed data stay in their own rows\./)).toBeNull();
  });

  it("keeps limits billed_cents zero and absent apart (unknown is not zero)", () => {
    const resetsAt = new Date(Date.now() + 5 * 24 * 3600_000).toISOString();
    const limits = (billed_cents?: number): LimitsOverview => ({
      pooled: [],
      engines: [
        {
          engine: "cursor",
          checked_at: new Date().toISOString(),
          limits: {},
          plan: "Pro",
          ...(billed_cents === undefined ? {} : { billed_cents }),
          windows: [{ id: "totalPercentUsed", label: "Overall", used_percent: 48, window_minutes: 43200, resets_at: resetsAt }],
        },
      ],
      unavailable: [],
    });
    const { rerender } = render(<LimitsView data={limits(0)} nameOf={defaultProviderLabel} />);
    expect(screen.getByText("$0.00 billed")).toBeInTheDocument();
    rerender(<LimitsView data={limits()} nameOf={defaultProviderLabel} />);
    expect(screen.queryByText("$0.00 billed")).not.toBeInTheDocument();
    expect(screen.queryByText(/billed/)).not.toBeInTheDocument();
  });

  it("shows Account billed $0.00 for a measured zero report but no tile when absent", () => {
    const zero = usageReport([localEngine(), cursorEngine(0)]);
    expect(usageTotals(zero.engines, 30, new Date(NOW)).billedCents).toBe(0);
    const { rerender } = render(
      <UsageView report={zero} metric="cost" days={30} only={null} nameOf={defaultProviderLabel} onSaved={() => undefined} />,
    );
    expect(screen.getByText("Account billed")).toBeVisible();
    expect(screen.getAllByText("$0.00").length).toBeGreaterThan(0);
    rerender(
      <UsageView report={usageReport([localEngine()])} metric="cost" days={30} only={null} nameOf={defaultProviderLabel} onSaved={() => undefined} />,
    );
    expect(screen.queryByText("Account billed")).toBeNull();
  });
});