import { render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { defaultPrefs, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { UsageBudgetsSection } from "./UsageBudgetsSection";

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({
    spendCaps: { ...defaultPrefs.spendCaps, monthlyCapUsd: 50, dailyCapUsd: null, alertAtPercent: 80 },
  });
  useWorkspace.setState({
    engines: {
      data: [
        { id: "claude", name: "Claude Code", installed: true },
        { id: "codex", name: "Codex", installed: true },
        { id: "cursor", name: "Cursor", installed: true },
        { id: "opencode", name: "OpenCode", installed: true },
        { id: "pi", name: "Pi", installed: true },
        { id: "grok", name: "Grok", installed: true },
      ] as never,
      loading: false,
      error: null,
    },
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("UsageBudgetsSection", () => {
  it("matches canonical usageTotals spend, displays human provider names, and labels unpriced providers Unpriced", async () => {
    render(<UsageBudgetsSection />);

    expect(await screen.findByText("$16.65 / $50.00")).toBeVisible();
    const meter = screen.getByRole("progressbar", { name: "Monthly budget usage: $16.65 of $50.00" });
    expect(meter).toHaveAttribute("aria-valuenow", "33");
    expect(screen.getByText(/13\.1M tokens · \$16\.65 estimated across 6 active providers\./)).toBeVisible();

    const rowOf = (name: string) => screen.getByText(name).closest(".setting-line") as HTMLElement;
    expect(within(rowOf("Claude Code")).getByText("$9.50")).toBeVisible();
    expect(within(rowOf("Codex")).getByText("$4.90")).toBeVisible();
    expect(within(rowOf("OpenCode")).getByText("$0.90")).toBeVisible();
    expect(within(rowOf("Grok")).getByText("$1.35")).toBeVisible();
    expect(within(rowOf("Cursor")).getByText("Unpriced")).toBeVisible();
    expect(within(rowOf("Pi")).getByText("Unpriced")).toBeVisible();

    // Never shows raw lowercase slugs or $0.00 for unpriced providers.
    expect(screen.queryByText("claude")).toBeNull();
    expect(screen.queryByText("codex")).toBeNull();
    expect(screen.queryByText("cursor")).toBeNull();
    expect(screen.queryByText("opencode")).toBeNull();
    expect(screen.queryByText("pi")).toBeNull();
    expect(screen.queryByText("grok")).toBeNull();
    expect(screen.queryByText("$0.00")).toBeNull();
  });
});
