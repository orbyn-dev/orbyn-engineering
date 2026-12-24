import { render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { defaultPrefs, useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { UsageBudgetsSection } from "./UsageBudgetsSection";

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({
    spendCaps: { ...defaultPrefs.spendCaps, monthlyCapUsd: 50, dailyCapUsd: null, alertAtPercent: 80 },
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("UsageBudgetsSection", () => {
  it("matches canonical usageTotals spend, scopes Budgets to local caps + summary, and links to Usage analytics", async () => {
    render(<UsageBudgetsSection />);

    expect(await screen.findByText("$16.65 / $50.00")).toBeVisible();
    const meter = screen.getByRole("progressbar", { name: "Monthly budget usage: $16.65 of $50.00" });
    expect(meter).toHaveAttribute("aria-valuenow", "33");
    expect(screen.getByText(/13\.1M tokens · \$16\.65 estimated across 6 active providers\./)).toBeVisible();
    expect(screen.getByRole("link", { name: "Open Usage analytics" })).toHaveAttribute("href", "#/usage");
    expect(screen.getByRole("link", { name: "Crew & Bots" })).toHaveAttribute("href", "#/settings/crew");

    // Detailed per-provider analytics rows stay in #/usage instead of duplicating here.
    expect(screen.queryByRole("heading", { name: "Token & cost breakdown" })).toBeNull();
    expect(screen.queryByText("Claude Code")).toBeNull();
    expect(screen.queryByText("$9.50")).toBeNull();
    expect(screen.queryByText("Unpriced")).toBeNull();
  });
});
