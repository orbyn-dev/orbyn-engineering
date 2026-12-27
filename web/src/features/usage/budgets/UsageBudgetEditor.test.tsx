import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { EngineUsage } from "../../../api/types";
import { defaultPrefs, useUi } from "../../../product/state/ui";
import { UsageBudgetEditor } from "./UsageBudgetEditor";

const ENGINES: EngineUsage[] = [{
  engine: "claude", status: "scanned", files_scanned: 1, files_skipped: 0, history_path: null,
  days: [{ date: new Date().toISOString().slice(0, 10), tokens: 110_000, estimated_cost: 2.5 }],
  models: [],
}];

beforeEach(() => {
  useUi.getState().setPrefs({
    spendCaps: { ...defaultPrefs.spendCaps, monthlyCapUsd: 50, dailyCapUsd: null, alertAtPercent: 80 },
  });
});

describe("UsageBudgetEditor", () => {
  it("never depicts unknown or foreign spend as a measured zero", () => {
    const report = { ...ENGINES[0]!, days: [], reported_cost: 70, reported_currency: "EUR" };
    const { rerender } = render(<UsageBudgetEditor engines={[report]} days={30} />);
    expect(screen.getByText(/Unavailable/)).toHaveTextContent("USD only");
    expect(screen.queryByRole("progressbar")).toBeNull();
    rerender(<UsageBudgetEditor engines={[{ ...report, reported_cost: 0, reported_currency: "USD" }]} days={30} />);
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "0");
    expect(screen.getByRole("progressbar")).toHaveAccessibleName("Spend budget usage: $0.00 of $50.00");
  });

  it("wires aria-controls, closes on Escape, and commits updates using latest store state", async () => {
    const user = userEvent.setup();
    render(<UsageBudgetEditor engines={ENGINES} days={30} />);

    const trigger = screen.getByRole("button", { name: "Edit budget" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).not.toHaveAttribute("aria-controls");

    await user.click(trigger);
    const done = screen.getByRole("button", { name: "Done" });
    const editor = screen.getByRole("region", { name: "Edit local budget" });
    expect(done).toHaveAttribute("aria-expanded", "true");
    expect(done).toHaveAttribute("aria-controls", editor.id);

    // Updating Alert at and then blurring Daily cap must not clobber Alert at with stale closure state.
    await user.click(screen.getByRole("radio", { name: "90%" }));
    const daily = screen.getByRole("spinbutton", { name: "Daily cap ($)" });
    await user.type(daily, "10");
    await user.tab();
    expect(useUi.getState().spendCaps).toMatchObject({ dailyCapUsd: 10, monthlyCapUsd: 50, alertAtPercent: 90 });

    // Pressing Escape closes the inline editor cleanly and returns focus to the trigger.
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("region", { name: "Edit local budget" })).toBeNull();
    const restoredTrigger = screen.getByRole("button", { name: "Edit budget" });
    expect(restoredTrigger).toHaveAttribute("aria-expanded", "false");
    expect(restoredTrigger).toHaveFocus();
  });

  it("shows Set budget empty state when no caps are configured and returns focus on Escape", async () => {
    useUi.getState().setPrefs({ spendCaps: { ...defaultPrefs.spendCaps, monthlyCapUsd: null, dailyCapUsd: null, alertAtPercent: 80 } });
    const user = userEvent.setup();
    render(<UsageBudgetEditor engines={ENGINES} days={30} />);

    expect(screen.getByText(/No spend cap set yet/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Set budget" }));
    expect(screen.getByRole("region", { name: "Edit local budget" })).toBeVisible();
    const daily = screen.getByRole("spinbutton", { name: "Daily cap ($)" });
    daily.focus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("region", { name: "Edit local budget" })).toBeNull();
    expect(screen.getByRole("button", { name: "Set budget" })).toHaveFocus();
  });
});
