import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { resetLimitsStore } from "../../../lib/limitsStore";
import { useWorkspace } from "../../../product/state/workspace";
import { apiError, codexWindow, createFakeUsageServer, engine, limitsOf, type FakeUsageServer } from "../support/fakeUsageServer";
import { LimitsView } from "../UsageLimits";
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

describe("UX-710: Claude signed-out state vs missing auth, unavailable, cached, actual, and unreported limits", () => {
  it("surfaces signed-out Claude with sign-in guidance before genuinely unreported engines and preserves Codex guidance", async () => {
    const engines = [
      engine("claude", "Claude Code", { auth: "logged_out" }),
      engine("codex", "Codex", { auth: "logged_out" }),
      engine("grok", "Grok", { auth: "logged_in" }),
      engine("orbyn-harness", "Orbyn Harness", { auth: "logged_out" }),
    ];
    server.setLimits(limitsOf([])).setEngines(engines);
    useWorkspace.setState({ engines: { data: engines, error: null, loading: false } });
    const user = await openLimits();

    const claudeRegion = await screen.findByRole("region", { name: "Claude Code" });
    expect(within(claudeRegion).getByText("Subscription window")).toBeVisible();
    expect(within(claudeRegion).getByText("Claude Code is signed out. Sign in with the CLI, then check again.")).toBeVisible();
    expect(within(claudeRegion).getByRole("link", { name: "Open Providers" })).toHaveAttribute("href", "#/settings/providers");
    expect(within(claudeRegion).getByRole("button", { name: "Check again" })).toBeVisible();
    expect(claudeRegion.querySelector(".limit-win.limit-win-plain .limit-end .native-btn")).not.toBeNull();

    const codexRegion = screen.getByRole("region", { name: "Codex" });
    expect(within(codexRegion).getByText("Weekly limit")).toBeVisible();
    expect(within(codexRegion).getByText("Codex is signed out. Sign in with the CLI, then check again.")).toBeVisible();
    expect(within(codexRegion).getByRole("link", { name: "Open Providers" })).toHaveAttribute("href", "#/settings/providers");
    expect(within(codexRegion).getByRole("button", { name: "Check again" })).toBeVisible();

    const disclosure = screen.getByText("Other providers").closest("details")!;
    expect(disclosure).not.toHaveAttribute("open");
    expect(within(disclosure).getByText("2 not reported")).toBeVisible();
    expect(claudeRegion.compareDocumentPosition(disclosure) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    await user.click(within(disclosure).getByText("Other providers"));
    expect(within(disclosure).getByText("Grok")).toBeVisible();
    expect(within(disclosure).getByText("Orbyn Harness")).toBeVisible();
    expect(within(disclosure).queryByText("Claude Code")).toBeNull();
    expect(within(disclosure).queryByText("Codex")).toBeNull();
  });

  it("suppresses cached readings and pool entries when Claude is signed out, while showing Last known for signed-in cached readings", () => {
    const engines = [
      engine("claude", "Claude Code", { auth: "logged_out" }),
      engine("claude-work", "Claude · Work", { instance_of: "claude", auth: "logged_in" }),
    ];
    const cachedOverview = limitsOf([
      {
        engine: "claude",
        checked_at: "2026-12-15T11:00:00Z",
        limits: {},
        plan: "Personal",
        credential_fingerprint: "fp-claude-1",
        billed_cents: 1240,
        retained_last_good: true,
        windows: [codexWindow({ id: "five_hour", used_percent: 41 })],
      },
      {
        engine: "claude-work",
        checked_at: "2026-12-15T11:30:00Z",
        limits: {},
        plan: "Max",
        credential_fingerprint: "fp-claude-2",
        retained_last_good: true,
        windows: [codexWindow({ id: "five_hour", used_percent: 34 })],
      },
    ]);
    const nameOf = (id: string) => engines.find((entry) => entry.id === id)?.name ?? id;

    const { rerender } = render(<LimitsView data={cachedOverview} nameOf={nameOf} engines={engines} onCheck={() => undefined} />);

    const claudeRegion = screen.getByRole("region", { name: "Claude Code" });
    expect(within(claudeRegion).getByText("Claude Code is signed out. Sign in with the CLI, then check again.")).toBeVisible();
    expect(within(claudeRegion).queryByRole("meter")).toBeNull();
    expect(within(claudeRegion).queryByText(/41% used/)).toBeNull();
    expect(within(claudeRegion).queryByText("Last known")).toBeNull();
    expect(within(claudeRegion).queryByText("$12.40 billed")).toBeNull();
    expect(screen.queryByRole("heading", { name: /Claude Code · Personal/ })).toBeNull();
    expect(screen.queryByText(/Pooled across/)).toBeNull();

    const workRegion = screen.getByRole("region", { name: "Claude · Work · Max" });
    expect(within(workRegion).getByText("Last known")).toBeVisible();
    expect(within(workRegion).getByText("34% used")).toBeVisible();

    const signedInEngines = [engine("claude", "Claude Code", { auth: "logged_in" })];
    rerender(
      <LimitsView
        data={limitsOf([cachedOverview.engines[0]!])}
        nameOf={nameOf}
        engines={signedInEngines}
        onCheck={() => undefined}
      />,
    );
    const signedInClaude = screen.getByRole("region", { name: "Claude Code · Personal" });
    expect(within(signedInClaude).getByText("Last known")).toBeVisible();
    expect(within(signedInClaude).getByText("$12.40 billed")).toBeVisible();
    expect(within(signedInClaude).getByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuenow", "41");
  });

  it("distinguishes missing auth data, unavailable readings, signed-out precedence, and actual limits", async () => {
    const user = userEvent.setup();
    const nameOf = (id: string) => (id === "claude" ? "Claude Code" : id);

    // 1. Missing auth data + no report stays under Other providers, never signed out.
    const { rerender } = render(
      <LimitsView
        data={limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: null, windows: [] }])}
        nameOf={nameOf}
        engines={undefined}
      />,
    );
    expect(screen.queryByText(/is signed out/)).toBeNull();
    const disclosure = screen.getByText("Other providers").closest("details")!;
    await user.click(within(disclosure).getByText("Other providers"));
    expect(within(disclosure).getByText("Not reported")).toBeVisible();

    // 2. auth="unknown" + unavailable renders under Reported by each engine with Try again.
    const onRetry = vi.fn();
    rerender(
      <LimitsView
        data={limitsOf([], [{ engine: "claude", reason: "Probe timed out" }])}
        nameOf={nameOf}
        engines={[engine("claude", "Claude Code", { auth: "unknown" })]}
        onRetry={onRetry}
      />,
    );
    expect(screen.queryByText(/is signed out/)).toBeNull();
    const reported = screen.getByRole("region", { name: "Reported by each engine" });
    expect(within(reported).getByText("Couldn\u2019t read the limit.")).toBeVisible();
    await user.click(within(reported).getByRole("button", { name: "Try again for Claude Code" }));
    expect(onRetry).toHaveBeenCalledWith("claude");

    // 3. auth="logged_out" + unavailable shows signed-out guidance instead of failed retry.
    rerender(
      <LimitsView
        data={limitsOf([], [{ engine: "claude", reason: "Not signed in." }])}
        nameOf={nameOf}
        engines={[engine("claude", "Claude Code", { auth: "logged_out" })]}
        onRetry={onRetry}
        onCheck={() => undefined}
      />,
    );
    expect(screen.getByText("Claude Code is signed out. Sign in with the CLI, then check again.")).toBeVisible();
    expect(screen.queryByText("Couldn\u2019t read the limit.")).toBeNull();

    // 4. Actual limits when auth="logged_in" (or auth="unknown").
    rerender(
      <LimitsView
        data={limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: "Pro", windows: [codexWindow({ used_percent: 28 })] }])}
        nameOf={nameOf}
        engines={[engine("claude", "Claude Code", { auth: "logged_in" })]}
      />,
    );
    const actualRegion = screen.getByRole("region", { name: "Claude Code · Pro" });
    expect(within(actualRegion).getByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuenow", "28");
  });

  it("recovers keyboard focus after Check again on signed-out Claude across still-out, actual, unavailable, and unreported states", async () => {
    const signedOutClaude = [engine("claude", "Claude Code", { auth: "logged_out" })];
    const signedInClaude = [engine("claude", "Claude Code", { auth: "logged_in" })];
    server.setEngines(signedOutClaude).setLimits(limitsOf([]));
    useWorkspace.setState({ engines: { data: signedOutClaude, error: null, loading: false } });
    const user = await openLimits();

    const claudeRegion = await screen.findByRole("region", { name: "Claude Code" });
    const checkAgain = within(claudeRegion).getByRole("button", { name: "Check again" });
    checkAgain.focus();

    // Still signed out -> focus stays on Check again.
    await user.keyboard("{Enter}");
    await waitFor(() => expect(server.limitsCalls.some((call) => call.force)).toBe(true));
    expect(within(screen.getByRole("region", { name: "Claude Code" })).getByRole("button", { name: "Check again" })).toHaveFocus();

    // Signs in with actual limits -> focus moves to Claude's heading.
    server
      .setEngines(signedInClaude)
      .setLimits(limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: "Pro", windows: [codexWindow({ used_percent: 19 })] }]));
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("heading", { name: "Claude Code · Pro" })).toHaveFocus();

    // Signed out again -> recovers to Try again when Check again transitions to unavailable.
    server.setEngines(signedOutClaude).setLimits(limitsOf([]));
    useWorkspace.setState({ engines: { data: signedOutClaude, error: null, loading: false } });
    await user.click(screen.getByRole("button", { name: "Refresh limits" }));
    await waitFor(() => expect(screen.getByText("Claude Code is signed out. Sign in with the CLI, then check again.")).toBeVisible());
    const nextCheck = within(screen.getByRole("region", { name: "Claude Code" })).getByRole("button", { name: "Check again" });
    nextCheck.focus();
    server.setEngines(signedInClaude).setLimits(limitsOf([], [{ engine: "claude", reason: "Session expired" }]));
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("button", { name: "Try again for Claude Code" })).toHaveFocus();

    // Signed out -> signs in with no report (moves to Other providers) -> recovers focus to Limits tab.
    server.setEngines(signedOutClaude).setLimits(limitsOf([]));
    useWorkspace.setState({ engines: { data: signedOutClaude, error: null, loading: false } });
    await user.click(screen.getByRole("button", { name: "Refresh limits" }));
    await waitFor(() => expect(screen.getByText("Claude Code is signed out. Sign in with the CLI, then check again.")).toBeVisible());
    const checkBeforeUnreported = within(screen.getByRole("region", { name: "Claude Code" })).getByRole("button", { name: "Check again" });
    checkBeforeUnreported.focus();
    server.setEngines(signedInClaude).setLimits(limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: null, windows: [] }]));
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.getByText("Other providers")).toBeVisible());
    await waitFor(() => expect(screen.getByRole("tab", { name: "Limits" })).toHaveFocus());
  });
});
