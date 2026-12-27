import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { LimitsOverview, UsageReport } from "../../api/types";
import { dataChanged } from "../../api/shell";
import { COALESCE_MS, startDataRefresh } from "../../lib/dataRefresh";
import { LIMITS_STALE_MS, engineLimitsKey, limitsAnsweredAt, resetLimitsStore } from "../../lib/limitsStore";
import { useWorkspace } from "../../product/state/workspace";
import { apiError, codexLimits, codexWindow, createFakeUsageServer, deferredResponse, engine, limitsOf, report, type FakeUsageServer } from "./support/fakeUsageServer";
import { LIMITS_WAIT_MS } from "./UsageLimits";
import { UsagePage } from "./UsagePage";

const row = () => screen.getByRole("row", { name: /local-model/ });
const setEngines = (...list: ReturnType<typeof engine>[]) =>
  useWorkspace.setState({ engines: { data: list, error: null, loading: false } });
const openLimits = async () => {
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Limits" }));
};

let server: FakeUsageServer;
beforeEach(() => {
  server = createFakeUsageServer();
});

it("keeps the same period mounted and uses the refresh response without another read", async () => {
  const refresh = deferredResponse<UsageReport>();
  server.setRefresh(refresh.promise);
  render(<UsagePage />);
  expect(await screen.findByRole("row", { name: /local-model/ })).toHaveTextContent("101");
  const original = row();
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  expect(row()).toBe(original);
  expect(screen.getByRole("status")).toHaveTextContent("Refreshing usage");
  await act(async () => refresh.resolve(report(202)));
  expect(row()).toBe(original);
  expect(row()).toHaveTextContent("202");
  expect(server.usageCalls).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Scan again" })).toBeEnabled();
});

it("usage-env-error: retains unpriced figures on refresh failure and retries the refresh", async () => {
  const refresh = deferredResponse<UsageReport>();
  server.queueRefresh(refresh.promise, report(303));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  await act(async () => refresh.fail("unavailable", "Local scan failed.", 503));
  expect(row()).toHaveTextContent("101");
  expect(row()).toHaveTextContent("Unpriced");
  expect(screen.getByRole("alert")).toHaveTextContent("Local scan failed.");
  await userEvent.click(within(screen.getByRole("alert")).getByRole("button", { name: "Retry" }));
  await waitFor(() => expect(row()).toHaveTextContent("303"));
  expect(server.refreshCalls).toHaveLength(2);
  expect(screen.queryByRole("alert")).toBeNull();
});

it.each(["success", "failure"])("rejects an old period refresh %s without clearing the new pending read", async (outcome) => {
  const refresh = deferredResponse<UsageReport>();
  const week = deferredResponse<UsageReport>();
  server.setRefresh(refresh.promise).onUsage(({ days }) => (days === 7 ? week.promise : report(101)));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  await userEvent.click(screen.getByRole("radio", { name: "7 days" }));
  expect(screen.queryByRole("row", { name: /local-model/ })).toBeNull();
  await act(async () => {
    if (outcome === "success") refresh.resolve(report(999));
    else refresh.fail("unavailable", "Old period error.", 503);
  });
  expect(screen.queryByRole("row", { name: /local-model/ })).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  // The new period has no figures yet, so there is no scan line to scan from.
  expect(screen.queryByRole("button", { name: "Scan again" })).toBeNull();
  await act(async () => week.resolve(report(707)));
  expect(row()).toHaveTextContent("707");
  expect(screen.getByRole("button", { name: "Scan again" })).toBeEnabled();
});

it("retries an initial read without pretending a previous report exists", async () => {
  server.queueUsage(apiError("unavailable", "History unavailable.", 503), report(404));
  render(<UsagePage />);
  expect(await screen.findByRole("alert")).toHaveTextContent("History unavailable.");
  expect(screen.queryByRole("table")).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(await screen.findByRole("row", { name: /local-model/ })).toHaveTextContent("404");
});

it("does not revive a refresh after leaving and returning to its period", async () => {
  const old = deferredResponse<UsageReport>();
  server.setRefresh(old.promise).queueUsage(report(101), report(707), report(303));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  await userEvent.click(screen.getByRole("radio", { name: "7 days" }));
  await waitFor(() => expect(row()).toHaveTextContent("707"));
  await userEvent.click(screen.getByRole("radio", { name: "30 days" }));
  await waitFor(() => expect(row()).toHaveTextContent("303"));
  await act(async () => old.resolve(report(999)));
  expect(row()).toHaveTextContent("303");
});

it("keeps provider selection when the same-period report refreshes", async () => {
  const both = (tokens: number): UsageReport => ({
    ...report(tokens),
    engines: [...report(tokens).engines, { ...report(888, "second-model").engines[0]!, engine: "codex" }],
  });
  server.setUsage(both(101)).setRefresh(both(202));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("button", { name: "All providers" }));
  await userEvent.click(screen.getByRole("menuitem", { name: "Claude" }));
  expect(screen.queryByRole("row", { name: /second-model/ })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  await waitFor(() => expect(row()).toHaveTextContent("202"));
  expect(screen.queryByRole("row", { name: /second-model/ })).toBeNull();
  expect(screen.getByRole("button", { name: "Claude" })).toBeVisible();
});

it("splits cost by token type and tier and keeps an unpriced tier unknown", async () => {
  const priced = report(300);
  priced.engines[0]!.models[0] = {
    ...priced.engines[0]!.models[0]!,
    estimated_cost: 18,
    cost_split: { input: 7, output: 10, cache_read: 1, cache_write: 0 },
    tiers: [
      { tier: "standard", tokens: 200, estimated_cost: 12 },
      { tier: "fast", tokens: 50, estimated_cost: 6 },
      { tier: "priority", tokens: 50, estimated_cost: null },
    ],
    unpriced_tokens: 50,
  };
  server.setUsage(priced);
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  const split = screen.getByRole("region", { name: "Cost split" });
  expect(split).toHaveTextContent("Output$10.00");
  expect(split).toHaveTextContent("Fast · 50 tokens$6.00");
  expect(split).toHaveTextContent("Priority · 50 tokensUnpriced");
  expect(split).toHaveTextContent("Standard · 200 tokens$12.00");
  expect(within(split).getByRole("note")).toHaveTextContent("covers the standard tier only");
});

it("shows each model's cache hit, cost per million and trend", async () => {
  const today = new Date().toISOString().slice(0, 10);
  const data = report(1_000_000);
  data.engines[0]!.models[0] = {
    ...data.engines[0]!.models[0]!,
    input_tokens: 500_000,
    cache_read_tokens: 500_000,
    estimated_cost: 3,
    cost_split: { input: 3, output: 0, cache_read: 0, cache_write: 0 },
    tiers: [{ tier: "standard", tokens: 1_000_000, estimated_cost: 3 }],
    unpriced_tokens: 0,
    days: [{ date: today, tokens: 1_000_000, estimated_cost: 3 }],
  };
  server.setUsage(data);
  render(<UsagePage />);
  const line = await screen.findByRole("row", { name: /local-model/ });
  expect(line).toHaveTextContent("50.0%");
  expect(line).toHaveTextContent("$3.00/M");
  expect(within(line).getByRole("img", { name: "local-model daily tokens" })).toBeInTheDocument();
});

it("draws a provider share bar and a daily cost chart for the period", async () => {
  const today = new Date().toISOString().slice(0, 10);
  const data = report(300);
  data.engines[0]!.models[0] = { ...data.engines[0]!.models[0]!, estimated_cost: 3, unpriced_tokens: 0 };
  data.engines[0]!.days = [{ date: today, tokens: 300, estimated_cost: 3 }];
  data.engines.push({
    ...report(100, "second-model").engines[0]!,
    engine: "codex",
    days: [{ date: today, tokens: 100, estimated_cost: null }],
  });
  server.setUsage(data);
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  const tokens = screen.getByRole("group", { name: "Share of tokens" });
  expect(within(tokens).getByLabelText("Claude 75.0%")).toBeInTheDocument();
  expect(within(tokens).getByLabelText("Codex 25.0%")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("tab", { name: "Cost" }));
  expect(within(screen.getByRole("group", { name: "Share of priced cost" })).getByLabelText("Claude 100.0%")).toBeInTheDocument();
  expect(screen.getByRole("img", { name: "Daily estimated cost by engine" })).toBeInTheDocument();
});

it("usage-env-filter: the scan line details name engines with no history and unreadable files", async () => {
  const data = report(5);
  data.engines[0] = { ...data.engines[0]!, files_scanned: 3, files_skipped: 1 };
  data.engines.push({ engine: "codex", status: "no_history", files_scanned: 0, files_skipped: 0, history_path: null, models: [], days: [] });
  server.setUsage(data);
  render(<UsagePage />);
  await userEvent.click(await screen.findByRole("button", { name: "Details" }));
  const details = screen.getByRole("list", { name: "Scan details" });
  expect(details).toHaveTextContent("Claude: 1 file could not be read.");
  expect(details).toHaveTextContent("Codex: no history on this computer.");
});

it("keeps the last figures and says so when a person's refresh fails", async () => {
  server.queueLimits(codexLimits(37)).setLimits(apiError("unavailable", "Limits unavailable.", 503));
  setEngines(engine("codex", "Codex"));
  await openLimits();
  expect(await screen.findByRole("meter")).toHaveAttribute("aria-valuenow", "37");
  expect(screen.getByText("Checked just now")).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "Refresh limits" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn\u2019t check limits. Showing the answer from just now.");
  expect(screen.getByRole("meter")).toHaveAttribute("aria-valuenow", "37");
  expect(screen.getByText("Checked just now")).toBeVisible();
  expect(server.limitsCalls).toHaveLength(2);
  // The refresh button is now Try again, and pressing it asks again with force.
  expect(screen.getAllByRole("button", { name: "Try again" })).toHaveLength(2);
  await userEvent.click(screen.getAllByRole("button", { name: "Try again" })[0]!);
  await waitFor(() => expect(server.limitsCalls).toHaveLength(3));
  expect(server.limitsCalls.at(-1)?.force).toBe(true);
});

it("J19: usage-checked-page-failed, usage-checked-page-minutes: a failed refresh after 12 minutes says it is showing the answer from 12 min ago", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
  try {
    server.queueLimits(codexLimits(37)).setLimits(apiError("unavailable", "Limits unavailable.", 503));
    setEngines(engine("codex", "Codex"));
    await openLimits();
    expect(await screen.findByText("Checked just now")).toBeVisible();
    act(() => { vi.advanceTimersByTime(12 * 60_000); });
    expect(screen.getByText("Checked 12 min ago")).toBeVisible();
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("button", { name: "Refresh limits" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn\u2019t check limits. Showing the answer from 12 min ago.");
    expect(screen.getByRole("meter")).toHaveAttribute("aria-valuenow", "37");
    expect(screen.getByText("Checked 12 min ago")).toBeVisible();
    expect(server.limitsCalls).toHaveLength(2);
  } finally {
    vi.useRealTimers();
  }
});

it("J19: a service limits event whose read fails blanks the figures and reports the error, since another account may have signed in", async () => {
  server.queueLimits(codexLimits(37)).setLimits(apiError("unavailable", "Limits unavailable.", 503));
  setEngines(engine("codex", "Codex"));
  const stop = startDataRefresh();
  try {
    await openLimits();
    expect(await screen.findByRole("meter")).toHaveAttribute("aria-valuenow", "37");
    act(() => { dataChanged("limits"); });
    await waitFor(() => expect(server.limitsCalls).toHaveLength(2));
    expect(await screen.findByRole("alert")).toHaveTextContent("Limits unavailable.");
    expect(screen.queryByRole("meter")).toBeNull();
    expect(screen.queryByText(/Showing the answer from/)).toBeNull();
  } finally {
    stop();
  }
});

it("keeps the figures and reads Checking\u2026 while a refresh is on its way", async () => {
  const next = deferredResponse<LimitsOverview>();
  server.queueLimits(codexLimits(37)).setLimits(next.promise);
  setEngines(engine("codex", "Codex"));
  await openLimits();
  await screen.findByRole("meter");
  await userEvent.click(screen.getByRole("button", { name: "Refresh limits" }));
  expect(await screen.findByText("Checking\u2026")).toBeVisible();
  expect(screen.getByRole("meter")).toHaveAttribute("aria-valuenow", "37");
  expect(screen.getByRole("button", { name: "Refresh limits" })).toBeDisabled();
});

it("counts the label up every 30 seconds while the page is open", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
  try {
    server.setLimits(codexLimits(37));
    setEngines(engine("codex", "Codex"));
    await openLimits();
    expect(await screen.findByText("Checked just now")).toBeVisible();
    act(() => { vi.advanceTimersByTime(5 * 60_000); });
    expect(screen.getByText("Checked 5 min ago")).toBeVisible();
    act(() => { vi.advanceTimersByTime(3 * 60 * 60_000); });
    expect(screen.getByText("Checked 3 hr ago")).toBeVisible();
  } finally {
    vi.useRealTimers();
  }
});

it("does not restore a prior account's session-kept window when Limits remounts", async () => {
  const next = deferredResponse<LimitsOverview>();
  server.queueLimits(codexLimits(37)).setLimits(next.promise);
  const first = render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Limits" }));
  await screen.findByRole("meter");
  first.unmount();
  // The account changed: the service says so, and the five-minute window is dropped with it.
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  const stop = startDataRefresh();
  try {
    act(() => { dataChanged("limits"); });
    await act(async () => { await vi.advanceTimersByTimeAsync(COALESCE_MS + 50); });
  } finally {
    stop();
    vi.useRealTimers();
  }
  render(<UsagePage />);
  expect(screen.queryByRole("meter")).toBeNull();
  await act(async () => next.fail("unavailable", "Limits unavailable.", 503));
  expect(await screen.findByRole("alert")).toHaveTextContent("Limits unavailable.");
  expect(screen.queryByRole("meter")).toBeNull();
});

it("shows a per-engine failure without the previous account's window while still logged in", async () => {
  server.queueLimits(codexLimits(37)).setLimits(limitsOf([], [{ engine: "codex", reason: "The new account is unavailable." }]));
  setEngines(engine("codex", "Codex"));
  await openLimits();
  await screen.findByRole("meter");
  await userEvent.click(screen.getByRole("button", { name: "Refresh limits" }));
  expect(await screen.findByText("Couldn\u2019t read the limit.")).toBeVisible();
  expect(screen.queryByRole("meter")).toBeNull();
  expect(screen.queryByText(/37% used/)).toBeNull();
});

it("moves between the four usage readings with the arrow keys and reads a meter as what is used", async () => {
  server.setLimits(codexLimits(85));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  const tokens = screen.getByRole("tab", { name: "Tokens" });
  const cost = screen.getByRole("tab", { name: "Cost" });
  const limits = screen.getByRole("tab", { name: "Limits" });
  const billing = screen.getByRole("tab", { name: "Account billing" });
  const sessions = screen.getByRole("tab", { name: "Sessions" });
  expect(tokens).toHaveAttribute("aria-selected", "true");
  expect(screen.getByRole("tabpanel")).toHaveAttribute("aria-labelledby", tokens.id);
  tokens.focus();
  await userEvent.keyboard("{ArrowRight}");
  expect(cost).toHaveAttribute("aria-selected", "true"); expect(cost).toHaveFocus();
  await userEvent.keyboard("{ArrowRight}");
  expect(limits).toHaveAttribute("aria-selected", "true"); expect(limits).toHaveFocus();
  expect(await screen.findByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuetext", "85% used");
  await userEvent.keyboard("{ArrowRight}"); expect(billing).toHaveAttribute("aria-selected", "true");
  await userEvent.keyboard("{End}"); expect(sessions).toHaveAttribute("aria-selected", "true");
  await userEvent.keyboard("{Home}"); expect(tokens).toHaveAttribute("aria-selected", "true");
});

it("usage-claude-windows: renders Claude Code reported windows when available and falls back to Not reported otherwise", async () => {
  server.setLimits(limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: "Personal", windows: [codexWindow({ used_percent: 41 })] }]));
  await openLimits();
  expect(await screen.findByRole("heading", { name: "Claude \u00b7 Personal" })).toBeVisible();
  expect(screen.getByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuenow", "41");
  expect(screen.getByText("41% used")).toBeVisible();
  expect(screen.queryByText("Not reported")).toBeNull();
});

it("usage-claude-windows-near, usage-claude-windows-reached: shows a Codex window with its percentage and reset time, amber at near-limit and red at the cap", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const soon = new Date(Date.now() + 38 * 60_000);
    server.setLimits(
      limitsOf([
        { engine: "claude", checked_at: "", limits: {}, plan: null, windows: [] },
        {
          engine: "codex", checked_at: "", limits: {}, plan: null,
          windows: [
            codexWindow({ used_percent: 93, resets_at: soon.toISOString() }),
            { id: "secondary", label: "7 days", used_percent: 100, window_minutes: 10080, resets_at: new Date(Date.now() + 3 * 86_400_000).toISOString() },
          ],
        },
      ]),
    );
    render(<UsagePage />);
    await screen.findByRole("row", { name: /local-model/ });
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("tab", { name: "Limits" }));
    const five = await screen.findByRole("group", { name: "5-hour window" });
    expect(five).toHaveTextContent("93% used");
    expect(five).toHaveTextContent("Resets in 38 min");
    expect(five).toHaveTextContent("Near the limit"); expect(five).toHaveAttribute("data-limit-tone", "warn");
    const week = screen.getByRole("group", { name: "Weekly limit" });
    expect(week).toHaveTextContent("100% used");
    expect(week).toHaveTextContent("Limit reached"); expect(week).toHaveAttribute("data-limit-tone", "danger");
    expect(week).toHaveTextContent(/Resets (Sun|Mon|Tue|Wed|Thu|Fri|Sat) \d{1,2} [A-Z][a-z]{2}/);
    expect(screen.getAllByText("Not reported")).toHaveLength(1);
    const css = (await import("node:fs")).readFileSync("src/features/usage/usage.css", "utf8");
    expect(css.slice(css.indexOf("/* Limits: a group per engine"), css.indexOf("@media (max-width: 599px)"))).toMatch(/data-limit-tone="warn"[^\n]*--color-amberSolid/);
  } finally {
    vi.useRealTimers();
  }
});

it("usage-claude-windows-signedout: sends a signed-out Codex to Providers and checks again, engine status included", async () => {
  const engines = [engine("claude", "Claude Code"), engine("codex", "Codex", { auth: "logged_out" })];
  server.setLimits(limitsOf([], [{ engine: "codex", reason: "Not signed in." }])).setEngines(engines);
  setEngines(...engines);
  await openLimits();
  expect(await screen.findByText("Codex is signed out. Sign in with the CLI, then check again.")).toBeVisible();
  expect(screen.getByRole("link", { name: "Open Providers" })).toHaveAttribute("href", "#/settings/providers");
  expect(screen.queryByText(/Not signed in/)).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Check again" }));
  await waitFor(() => expect(server.limitsCalls.some((c) => c.force)).toBe(true));
  await waitFor(() => expect(server.enginesCalls).toBeGreaterThanOrEqual(1));
});

it("shows signed out, not the cached windows, when the engine is logged out", async () => {
  server.setLimits(codexLimits(62));
  setEngines(engine("codex", "Codex", { auth: "logged_out" }));
  await openLimits();
  expect(await screen.findByText(/Codex is signed out/)).toBeVisible();
  expect(screen.queryByRole("meter")).toBeNull();
  expect(screen.queryByText(/% used/)).toBeNull();
});

it("usage-providers-error: says a Codex read failed with no last figure, and Try again asks that engine only", async () => {
  server.setLimits(limitsOf([], [{ engine: "codex", reason: "boom" }]))
    .onEngineLimits(() => apiError("unavailable", "still down", 503));
  setEngines(engine("codex", "Codex"), engine("opencode", "OpenCode Go"));
  await openLimits();
  expect(await screen.findByText("Couldn\u2019t read the limit.")).toBeVisible();
  expect(screen.queryByText(/Last read/)).toBeNull();
  expect(screen.queryByRole("meter")).toBeNull();
  expect(screen.queryByText(/boom/)).toBeNull();
  expect(screen.queryByText("Subscription window")).toBeNull();
  expect(screen.queryByText(/Orbyn reads a limit through the engine\u2019s own CLI or a supported session protocol/)).toBeNull();
  const disclosure = await expandOtherProviders(1);
  expect(within(disclosure).getByText("OpenCode Go")).toBeVisible(); expect(within(disclosure).getByText("No supported route yet")).toBeVisible();
  const limitsBefore = server.limitsCalls.length;
  await userEvent.click(screen.getByRole("button", { name: "Try again for Codex" }));
  await waitFor(() => expect(server.engineLimitsCalls).toContainEqual(expect.objectContaining({ engine: "codex", force: true })));
  await waitFor(() => expect(server.limitsCalls.slice(limitsBefore)).toHaveLength(1));
  expect(server.limitsCalls.slice(limitsBefore)[0]?.force).toBe(false);
});

it("keeps the retried engine's answer for the panel and details row that show it", async () => {
  resetLimitsStore();
  server.setLimits(limitsOf([], [{ engine: "codex", reason: "boom" }]))
    .onEngineLimits(() => ({ engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow()] }));
  setEngines(engine("codex", "Codex"));
  await openLimits();
  await screen.findByText("Couldn\u2019t read the limit.");
  expect(limitsAnsweredAt(engineLimitsKey("codex"))).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Try again for Codex" }));
  await waitFor(() => expect(limitsAnsweredAt(engineLimitsKey("codex"))).not.toBeNull());
});

it("checks limits again when the app comes back into view, but not while the answer is fresh", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const start = new Date("2026-11-05T12:00:00Z");
  vi.setSystemTime(start);
  server.setLimits(codexLimits(85));
  setEngines(engine("codex", "Codex"));
  const stop = startDataRefresh();
  try {
    await openLimits();
    await screen.findByRole("meter");
    expect(server.limitsCalls).toHaveLength(1);
    act(() => { window.dispatchEvent(new Event("focus")); });
    await act(async () => { await vi.advanceTimersByTimeAsync(COALESCE_MS + 50); });
    expect(server.limitsCalls).toHaveLength(1);
    // A person away longer than the window: the click on the window reads again, as one event read.
    vi.setSystemTime(new Date(start.getTime() + LIMITS_STALE_MS));
    act(() => { window.dispatchEvent(new Event("focus")); });
    await waitFor(() => expect(server.limitsCalls).toHaveLength(2));
  } finally {
    stop();
    vi.useRealTimers();
  }
});

async function expandOtherProviders(count: number) {
  const disclosure = (await screen.findByText("Other providers")).closest("details")!;
  expect(disclosure).not.toHaveAttribute("open"); expect(within(disclosure).getByText(`${count} not reported`)).toBeVisible();
  await userEvent.click(within(disclosure).getByText("Other providers")); return disclosure;
}

for (const used of [62, 100]) {
  it(`usage-limits-unreported: keeps the full Claude Code line collapsed under Other providers with Codex at ${used}%`, async () => {
    server.setLimits(limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: null, windows: [] }, { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: used })] }]));
    await openLimits();
    expect(within(await expandOtherProviders(1)).getByText(/Claude doesn\u2019t report a limit\. See Tokens for usage\./)).toBeVisible();
  });
}

it("usage-claude-windows-signedout: uses the short Claude Code line collapsed under Other providers when Codex is signed out", async () => {
  server.setLimits(limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: null, windows: [] }]));
  setEngines(engine("claude", "Claude Code"), engine("codex", "Codex", { auth: "logged_out" }));
  await openLimits();
  expect(within(await expandOtherProviders(1)).getByText("Claude Code doesn\u2019t report one.")).toBeVisible();
});

it("draws the Cursor provider logo on the provider row", async () => {
  setEngines(engine("cursor-agent", "Cursor Agent"));
  await openLimits();
  expect(((await screen.findByText("Cursor Agent")).closest(".limit-prow") as HTMLElement).querySelector('.provider-logo[data-provider="cursor"]')).not.toBeNull();
});

it("usage-claude-windows-loading: shows neutral Asking placeholders for Claude Code and Codex while limits load", async () => {
  server.setLimits(new Promise<Response>(() => {}));
  setEngines(engine("claude", "Claude Code"), engine("codex", "Codex"));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("tab", { name: "Limits" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(500)));
    expect(screen.getByText("Asking Claude Code\u2026")).toBeVisible(); expect(screen.getByText("Asking Codex\u2026")).toBeVisible();
    expect(screen.queryByText("Not reported")).toBeNull();
    expect(screen.queryByText(/% used/)).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

it("says nothing reports limits when no engine is installed", async () => {
  await openLimits();
  expect(await screen.findByText("No engine reports limits.")).toBeVisible();
});

it("stops loading Limits after the wait and offers to try again", async () => {
  server.setLimits(new Promise<Response>(() => {}));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("tab", { name: "Limits" }));
    expect(screen.queryByText(/didn\u2019t answer in time/)).toBeNull();
    await act(async () => void (await vi.advanceTimersByTimeAsync(LIMITS_WAIT_MS + 50)));
    expect(screen.getByText(/Limits didn\u2019t answer in time\./)).toBeVisible();
    expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
  } finally {
    vi.useRealTimers();
  }
});

it("usage-limits: sets Limits 16px below the tabs, with the group label first", async () => {
  server.setLimits(limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 20 })] }]));
  const { container } = render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Limits" }));
  await screen.findByRole("heading", { name: "Claude" });
  expect(container.querySelector(".usage-body[data-limits]")).not.toBeNull();
  const css = (await import("node:fs")).readFileSync("src/features/usage/usage.css", "utf8");
  expect(css).toMatch(/\.limit-group h2 \{\s*padding: 16px 0 4px/);
});

it("usage-first-load: says the history is being read, once: the first visit only, after the wait", async () => {
  localStorage.removeItem("orbyn.usage.seen.v1");
  const slow = deferredResponse<UsageReport>();
  server.setUsage(slow.promise);
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const first = render(<UsagePage />);
    expect(screen.queryByText("Reading your history…")).toBeNull();
    await act(async () => void (await vi.advanceTimersByTimeAsync(500)));
    expect(screen.getByText("Reading your history…")).toBeVisible();
    expect(screen.getByText("This happens once.")).toBeVisible();
    await act(async () => slow.resolve(report(5)));
    await waitFor(() => expect(localStorage.getItem("orbyn.usage.seen.v1")).toBe("true"));
    first.unmount();
    // A later visit uses the normal skeleton, not the sentence.
    const again = deferredResponse<UsageReport>();
    server.setUsage(again.promise);
    render(<UsagePage />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(500)));
    expect(screen.queryByText("Reading your history…")).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

it("usage-first-load: shows Checking your limits… after the wait while Limits loads, and the skeleton before", async () => {
  server.setLimits(new Promise<Response>(() => {}));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("tab", { name: "Limits" }));
    expect(screen.queryByText("Checking your limits…")).toBeNull();
    await act(async () => void (await vi.advanceTimersByTimeAsync(500)));
    expect(screen.getByText("Checking your limits…")).toBeVisible();
  } finally {
    vi.useRealTimers();
  }
});

it("usage: names the page, the four reading tabs, the periods, the provider filter, the totals and the model table", async () => {
  render(<UsagePage />);
  const line = await screen.findByRole("row", { name: /local-model/ });
  expect(screen.getByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(screen.getByRole("tab", { name: "Tokens" })).toHaveAttribute("aria-selected", "true");
  for (const label of ["Cost", "Limits", "Account billing"]) {
    expect(screen.getByRole("tab", { name: label })).toHaveAttribute("aria-selected", "false");
  }
  const periods = screen.getByRole("radiogroup", { name: "Usage period" });
  for (const label of ["Past 24h", "7 days", "30 days", "90 days"]) expect(within(periods).getByRole("radio", { name: label })).toBeVisible();
  expect(screen.getByRole("button", { name: /All providers/ })).toBeVisible();
  const totals = screen.getByRole("region", { name: "Totals" });
  expect(totals).toHaveTextContent("Total tokens");
  expect(totals).toHaveTextContent("Cache hit");
  expect(screen.getByRole("heading", { name: "Measured tokens" })).toBeVisible();
  expect(screen.getByRole("heading", { name: "Breakdown" })).toBeVisible();
  for (const head of ["Model", "Cost", "Cache hit", "Share", "Tokens"]) expect(screen.getAllByRole("columnheader", { name: head }).length).toBeGreaterThan(0);
  expect(line).toHaveTextContent("101");
});

it("usage-providers, usage-providers-unsupported: collapses Not reported providers under Other providers without a spec essay", async () => {
  setEngines(engine("opencode", "OpenCode Go"), engine("antigravity", "Antigravity"), engine("cursor-agent", "Cursor"), engine("grok", "Grok"));
  await openLimits();
  expect(screen.queryByText(/Orbyn reads a limit through the engine\u2019s own CLI/)).toBeNull();
  const disclosure = await expandOtherProviders(4);
  for (const [name, brand] of [["OpenCode Go", "opencode"], ["Antigravity", "antigravity"], ["Cursor", "cursor"], ["Grok", "grok"]] as const) {
    const rowOf = within(disclosure).getByText(name).closest(".limit-prow") as HTMLElement;
    expect(within(rowOf).getByText("No supported route yet")).toBeVisible(); expect(within(rowOf).getByText("Not reported")).toBeVisible();
    expect(rowOf.querySelector(`.provider-logo[data-provider="${brand}"]`)).not.toBeNull();
  }
  expect(within(disclosure).queryByRole("button")).toBeNull(); expect(screen.queryByRole("meter")).toBeNull(); expect(screen.queryByText(/% used/)).toBeNull();
});

it("#2747: omits reset sub-line, reset clock, and placeholder text when resets_at is null", async () => {
  server.setLimits(limitsOf([{
    engine: "codex", checked_at: "", limits: {}, plan: null,
    windows: [
      codexWindow({ id: "primary", label: "5 hours", used_percent: 42, window_minutes: 300, resets_at: null }),
      codexWindow({ id: "secondary", label: "7 days", used_percent: 93, window_minutes: 10080, resets_at: null }),
    ],
  }]));
  setEngines(engine("codex", "Codex"));
  await openLimits();
  const five = await screen.findByRole("group", { name: "5-hour window" });
  expect(within(five).getByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuenow", "42");
  expect(five).toHaveTextContent("42% used");
  expect(five.querySelector("small")).toBeNull(); expect(five.querySelector(".limit-at")).toBeNull();
  expect(five).not.toHaveTextContent(/Resets|Unknown|N\/A|—/);
  const week = screen.getByRole("group", { name: "Weekly limit" });
  expect(within(week).getByRole("meter", { name: "Weekly limit" })).toHaveAttribute("aria-valuenow", "93");
  expect(week).toHaveTextContent("93% used"); expect(week).toHaveTextContent("Near the limit");
  expect(week.querySelector("small")).toBeNull(); expect(week.querySelector(".limit-at")).toBeNull();
  expect(week).not.toHaveTextContent(/Resets|Unknown|N\/A|—/);
});

it("renders Antigravity Gemini and Claude/GPT quota windows without overwriting labels", async () => {
  server.setLimits(limitsOf([{
    engine: "antigravity", checked_at: "", limits: {}, plan: "Google AI Pro",
    windows: [
      { id: "g5", label: "Gemini session", used_percent: 28, window_minutes: 300, resets_at: null },
      { id: "gw", label: "Gemini weekly", used_percent: 19, window_minutes: 10080, resets_at: null },
      { id: "c5", label: "Claude and GPT session", used_percent: 54, window_minutes: 300, resets_at: null },
      { id: "cw", label: "Claude and GPT weekly", used_percent: 42, window_minutes: 10080, resets_at: null },
    ],
  }]));
  setEngines(engine("antigravity", "Antigravity"));
  await openLimits();
  const section = await screen.findByRole("region", { name: "Antigravity · Google AI Pro" });
  for (const [label, pct] of [["Gemini session", "28"], ["Gemini weekly", "19"], ["Claude and GPT session", "54"], ["Claude and GPT weekly", "42"]] as const)
    expect(within(section).getByRole("meter", { name: label })).toHaveAttribute("aria-valuenow", pct);
  expect(within(section).queryByRole("meter", { name: "5-hour window" })).toBeNull();
  expect(screen.queryByRole("region", { name: "Reported by each engine" })).toBeNull();
});

it("renders Connected computers and switches device when clicking a peer PC row", async () => {
  const peerId = "peer-win";
  const devices = [
    { device_id: "self", device_name: "Mac Mini", os: "macos", is_self: true, scanned_at: new Date().toISOString(), total_tokens: 101, total_cost: null, engines: ["claude"] },
    { device_id: peerId, device_name: "Windows Rig", os: "windows", is_self: false, scanned_at: new Date().toISOString(), total_tokens: 500, total_cost: 2.5, engines: ["codex"] },
  ];
  server.onUsage(({ device }) =>
    device === peerId
      ? { ...report(500, "win-model"), host_id: peerId, selected_device: peerId, devices }
      : { ...report(101), devices, selected_device: "all" },
  );
  try {
    render(<UsagePage />);
    const table = await screen.findByRole("table", { name: "Connected computers" });
    expect(within(table).getByRole("button", { name: "Mac Mini" })).toBeVisible();
    const peerBtn = within(table).getByRole("button", { name: "Windows Rig" });
    expect(peerBtn).toBeVisible();
    await userEvent.click(peerBtn);
    expect(server.usageCalls).toContainEqual(expect.objectContaining({ days: 30, device: peerId }));
    expect(await screen.findByRole("row", { name: /win-model/ })).toBeVisible();
    expect(screen.getByRole("button", { name: "Environment: Windows Rig" })).toHaveTextContent("Windows Rig");
  } finally {
    localStorage.removeItem("orbyn.usage.v1");
  }
});

it("shows Show all providers reset button when selecting an inactive provider", async () => {
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("button", { name: /All providers/ }));
  await userEvent.click(screen.getByRole("menuitem", { name: /OpenCode/ }));
  expect(screen.getByText("No usage for OpenCode in this period.")).toBeVisible();
  const reset = screen.getByRole("button", { name: "Show all providers" });
  expect(reset).toBeVisible();
  await userEvent.click(reset);
  expect(screen.getByRole("row", { name: /local-model/ })).toBeVisible();
  expect(screen.getByRole("button", { name: "All providers" })).toBeVisible();
});

it("recovers from 404 on a saved unknown peer device via Show all computers", async () => {
  localStorage.setItem("orbyn.usage.v1", JSON.stringify({ days: 30, metric: "tokens", device: "gone-peer" }));
  server.onUsage(({ device }) =>
    device === "gone-peer" ? apiError("not_found", "Unknown device.", 404) : report(101),
  );
  try {
    render(<UsagePage />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Unknown device.");
    const recover = screen.getByRole("button", { name: "Show all computers" });
    expect(recover).toBeVisible();
    await userEvent.click(recover);
    expect(await screen.findByRole("row", { name: /local-model/ })).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  } finally {
    localStorage.removeItem("orbyn.usage.v1");
  }
});
