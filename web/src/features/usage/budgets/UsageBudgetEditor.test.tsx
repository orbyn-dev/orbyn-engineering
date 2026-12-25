import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { defaultPrefs, useUi } from "../../../product/state/ui";
import { UsageBudgetEditor } from "./UsageBudgetEditor";

const ENGINES = [
  {
    engine: "claude",
    input: 1_000_000,
    output: 100_000,
    cache_read: 0,
    cache_write: 0,
    reasoning: 0,
    cost_usd: 12.5,
    unpriced_tokens: 0,
    days: [{ day: new Date().toISOString().slice(0, 10), input: 100_000, output: 10_000, cache_read: 0, cache_write: 0, reasoning: 0, cost_usd: 2.5, unpriced_tokens: 0 }],
    models: [],
  },
];

beforeEach(() => {
  useUi.getState().setPrefs({
    spendCaps: { ...defaultPrefs.spendCaps, monthlyCapUsd: 50, dailyCapUsd: null, alertAtPercent: 80 },
  });
});

describe("UsageBudgetEditor", () => {
  it("wires aria-controls, closes on Escape, and commits updates using latest store state", async () => {
    const user = userEvent.setup();
    render(<UsageBudgetEditor engines={ENGINES as never} days={30} />);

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

    // Pressing Escape closes the inline editor cleanly.
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("region", { name: "Edit local budget" })).toBeNull();
    expect(screen.getByRole("button", { name: "Edit budget" })).toHaveAttribute("aria-expanded", "false");
  });

  it("shows Set budget empty state when no caps are configured", async () => {
    useUi.getState().setPrefs({ spendCaps: { ...defaultPrefs.spendCaps, monthlyCapUsd: null, dailyCapUsd: null, alertAtPercent: 80 } });
    const user = userEvent.setup();
    render(<UsageBudgetEditor engines={ENGINES as never} days={30} />);

    expect(screen.getByText(/No spend cap set yet/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Set budget" }));
    expect(screen.getByRole("region", { name: "Edit local budget" })).toBeVisible();
  });
});
