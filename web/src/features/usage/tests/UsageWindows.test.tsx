import { act, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { codexWindow, limitsOf } from "../support/fakeUsageServer";
import { LimitsView } from "../UsageLimits";

afterEach(() => { vi.useRealTimers(); });

it("retires an expired quota reading and lets the person ask for the new window", () => {
  vi.useFakeTimers();
  const check = vi.fn();
  const data = limitsOf([{ engine: "codex", checked_at: "", limits: {}, plan: null,
    windows: [codexWindow({ used_percent: 98, resets_at: new Date(Date.now() + 5000).toISOString() })] }]);
  render(<LimitsView data={data} nameOf={(id) => id} onCheck={check} />);
  expect(screen.getByRole("meter")).toHaveAttribute("aria-valuenow", "98");
  act(() => { vi.advanceTimersByTime(5001); });
  expect(screen.queryByRole("meter")).toBeNull();
  expect(screen.getByText(/This window ended/)).toBeVisible();
  screen.getByRole("button", { name: "Check again" }).click();
  expect(check).toHaveBeenCalledOnce();
});
