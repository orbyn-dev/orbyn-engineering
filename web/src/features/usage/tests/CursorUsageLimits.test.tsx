import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { LimitsOverview, UsageReport } from "../../../api/types";
import { LimitsView } from "../UsageLimits";
import { UsageView } from "../UsageView";
import { defaultProviderLabel, formatBilledCents, usageTotals } from "../usageModel";

describe("Grok Build (Cursor) usage limits and billed_cents", () => {
  it("formats billed_cents and preserves distinct cursor vs grok labels", () => {
    expect(formatBilledCents(1240)).toBe("$12.40 billed");
    expect(formatBilledCents(0)).toBe("$0.00 billed");
    expect(formatBilledCents(undefined)).toBeNull();
    expect(formatBilledCents(-5)).toBeNull();
    expect(defaultProviderLabel("cursor")).toBe("Grok Build (Cursor)");
    expect(defaultProviderLabel("grok")).toBe("Grok");
  });

  it("renders Grok Build (Cursor) Total, Auto, and API limit windows alongside billed_cents", () => {
    const resetsAt = new Date(Date.now() + 5 * 24 * 3600_000).toISOString();
    const data: LimitsOverview = {
      pooled: [],
      engines: [
        {
          engine: "cursor",
          checked_at: new Date().toISOString(),
          limits: {},
          plan: "Pro",
          billed_cents: 1240,
          windows: [
            { id: "totalPercentUsed", label: "Overall", used_percent: 48, window_minutes: 43200, resets_at: resetsAt },
            { id: "autoPercentUsed", label: "Auto", used_percent: 22, window_minutes: 43200, resets_at: resetsAt },
            { id: "apiPercentUsed", label: "API", used_percent: 15, window_minutes: 43200, resets_at: resetsAt },
          ],
        },
      ],
      unavailable: [],
    };

    render(<LimitsView data={data} nameOf={defaultProviderLabel} />);

    expect(screen.getByRole("heading", { name: "Grok Build (Cursor) · Pro" })).toBeInTheDocument();
    expect(screen.getByText("$12.40 billed")).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Total" })).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Auto" })).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "API" })).toBeInTheDocument();
    expect(screen.getByText("48% used")).toBeInTheDocument();
    expect(screen.getByText("22% used")).toBeInTheDocument();
    expect(screen.getByText("15% used")).toBeInTheDocument();
    expect(screen.queryByText("No supported route yet")).not.toBeInTheDocument();
  });

  it("surfaces billed_cents in usageTotals and UsageView", () => {
    const report: UsageReport = {
      host_id: "host-1",
      scanned_at: new Date().toISOString(),
      engines: [
        {
          engine: "cursor",
          status: "scanned",
          files_scanned: 3,
          files_skipped: 0,
          history_path: "~/.cursor",
          billed_cents: 1240,
          models: [
            {
              model: "grok-code-fast-1",
              input_tokens: 120_000,
              output_tokens: 30_000,
              cache_read_tokens: 40_000,
              cache_write_tokens: 0,
              estimated_cost: 1.85,
              cost_split: { input: 0.6, output: 1.1, cache_read: 0.15, cache_write: 0 },
              tiers: [],
              unpriced_tokens: 0,
              days: [{ date: "2026-12-15", tokens: 190_000, estimated_cost: 1.85 }],
            },
          ],
          days: [{ date: "2026-12-15", tokens: 190_000, estimated_cost: 1.85 }],
        },
      ],
    };

    const totals = usageTotals(report.engines, 7, new Date("2026-12-15T12:00:00Z"));
    expect(totals.billedCents).toBe(1240);
    expect(totals.engines[0]?.billedCents).toBe(1240);

    render(
      <UsageView
        report={report}
        metric="cost"
        days={7}
        only={null}
        nameOf={defaultProviderLabel}
        onSaved={() => undefined}
      />,
    );

    expect(screen.getByText("Account statement")).toBeInTheDocument();
    expect(screen.getByText("$12.40")).toBeInTheDocument();
    expect(screen.getByText(/\$12\.40 billed/)).toBeInTheDocument();
    expect(screen.getByText("Grok Build (Cursor)")).toBeInTheDocument();
  });

  it("renders a failed Grok Build (Cursor) row with Try again when limits fail", () => {
    const onRetry = vi.fn();
    const data: LimitsOverview = {
      pooled: [],
      engines: [],
      unavailable: [{ engine: "cursor", reason: "timed out" }],
    };

    render(<LimitsView data={data} nameOf={defaultProviderLabel} onRetry={onRetry} />);

    expect(screen.getByText("Grok Build (Cursor)")).toBeInTheDocument();
    expect(screen.getByText("Couldn’t read the limit.")).toBeInTheDocument();
    expect(screen.queryByText("No supported route yet")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Try again for Grok Build (Cursor)" }));
    expect(onRetry).toHaveBeenCalledWith("cursor");
  });
});