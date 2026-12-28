import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { resetLimitsStore } from "../../../lib/limitsStore";
import { useWorkspace } from "../../../product/state/workspace";
import { apiError, codexWindow, createFakeUsageServer, engine, limitsOf, type FakeUsageServer } from "../support/fakeUsageServer";
import { UsagePage } from "../UsagePage";
import { resetText } from "./usageLimitsModel";

let server: FakeUsageServer;
beforeEach(() => {
  resetLimitsStore();
  server = createFakeUsageServer();
  useWorkspace.setState({ engines: { data: [engine("codex", "Codex")], error: null, loading: false } });
});

async function openLimits(user = userEvent.setup()) {
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await user.click(screen.getByRole("tab", { name: "Limits" }));
  return user;
}

describe("usage limits focus and reset dates", () => {
  it("UX-196: deduplicates resetText at 24h boundary (1440m vs 1439m) and weekly WindowRow", async () => {
    const now = Date.UTC(2026, 10, 1, 10, 0, 0);
    expect(resetText(new Date(now + 1439 * 60_000).toISOString(), now)).toEqual({ sub: "Resets in 23 h 59 min", at: expect.stringMatching(/^Resets \d{2}:\d{2}$/) });
    expect(resetText(new Date(now + 1440 * 60_000).toISOString(), now)).toEqual({ sub: expect.stringMatching(/^Resets (Sun|Mon|Tue|Wed|Thu|Fri|Sat) \d{1,2} [A-Z][a-z]{2}$/), at: null });
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      server.setLimits(limitsOf([{ engine: "codex", checked_at: "", limits: {}, plan: null, windows: [
        codexWindow({ used_percent: 41, resets_at: new Date(Date.now() + 80 * 60_000).toISOString() }),
        { id: "secondary", label: "7 days", used_percent: 62, window_minutes: 10080, resets_at: new Date(Date.now() + 3 * 86_400_000).toISOString() },
      ] }]));
      await openLimits(userEvent.setup({ advanceTimers: vi.advanceTimersByTime }));
      const five = await screen.findByRole("group", { name: "5-hour window" });
      expect(five.querySelector("small")).toHaveTextContent("Resets in 1 h 20 min");
      expect(five.querySelector(".limit-at")).toHaveTextContent(/^Resets \d{2}:\d{2}$/);
      const week = screen.getByRole("group", { name: "Weekly limit" });
      expect(week.querySelector("small")).toHaveTextContent(/^Resets (Sun|Mon|Tue|Wed|Thu|Fri|Sat) \d{1,2} [A-Z][a-z]{2}$/);
      expect(week.querySelector(".limit-at")).toBeNull();
    } finally { vi.useRealTimers(); }
  });

  it("UX-559: surfaces role=alert and keeps age/focus on retry failure, then focuses recovered heading", async () => {
    let attempt = 0;
    server.setLimits(limitsOf([], [{ engine: "codex", reason: "Session expired" }])).onEngineLimits(() => {
      attempt += 1;
      if (attempt === 1) return apiError("unavailable", "still down", 503);
      const recovered = { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 26 })] };
      server.setLimits(limitsOf([recovered]));
      return recovered;
    });
    const user = await openLimits();
    (await screen.findByRole("button", { name: "Try again for Codex" })).focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Couldn\u2019t check Codex limits."));
    expect(screen.getByText(/Checked /)).toBeVisible();
    expect(screen.getByRole("button", { name: "Try again for Codex" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("heading", { name: "Codex" })).toHaveFocus();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("UX-559: preserves deliberate focus and lets concurrent Refresh win over a stale retry", async () => {
    let releaseRetry: (() => void) | null = null;
    server.setLimits(limitsOf([], [{ engine: "codex", reason: "Session expired" }])).onEngineLimits(() => new Promise((resolve) => {
      releaseRetry = () => resolve({ engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 18 })] });
    }));
    const user = await openLimits();
    (await screen.findByRole("button", { name: "Try again for Codex" })).focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(releaseRetry).not.toBeNull());
    server.setLimits(limitsOf([{ engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 77 })] }]));
    await user.click(screen.getByRole("button", { name: "Refresh limits" }));
    await waitFor(() => expect(screen.getByText("77% used")).toBeVisible());
    const limitsTab = screen.getByRole("tab", { name: "Limits" });
    limitsTab.focus();
    releaseRetry!();
    await waitFor(() => expect(screen.getByText("77% used")).toBeVisible());
    expect(limitsTab).toHaveFocus();
  });
});
