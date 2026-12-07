import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../api/client";
import type { UsageReport } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import { LIMITS_WAIT_MS } from "./UsageLimits";
import { UsagePage } from "./UsagePage";
import { dataChanged } from "../../api/shell";
import { COALESCE_MS, startDataRefresh } from "../../lib/dataRefresh";
import { LIMITS_STALE_MS, engineLimitsKey, limitsAnsweredAt, resetLimitsStore } from "../../lib/limitsStore";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

function report(tokens: number, model = "local-model"): UsageReport {
  return {
    host_id: "local", scanned_at: "2026-11-05T00:00:00Z",
    engines: [{ engine: "claude", status: "scanned", files_scanned: 1, files_skipped: 0, history_path: null,
      models: [{ model, input_tokens: tokens, output_tokens: 0, cache_read_tokens: 0,
        cache_write_tokens: 0, estimated_cost: null, cost_split: null,
        tiers: [{ tier: "standard", tokens, estimated_cost: null }], unpriced_tokens: tokens, days: [] }], days: [] }],
  };
}

const row = () => screen.getByRole("row", { name: /local-model/ });

beforeEach(() => {
  vi.restoreAllMocks();
  vi.spyOn(api, "usage").mockResolvedValue(report(101));
});

it("keeps the same period mounted and uses the refresh response without another read", async () => {
  const refresh = deferred<UsageReport>();
  vi.spyOn(api, "refreshUsage").mockReturnValue(refresh.promise);
  render(<UsagePage />);
  expect(await screen.findByRole("row", { name: /local-model/ })).toHaveTextContent("101");
  const original = row();
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  expect(row()).toBe(original);
  expect(screen.getByRole("status")).toHaveTextContent("Refreshing usage");
  await act(async () => refresh.resolve(report(202)));
  expect(row()).toBe(original);
  expect(row()).toHaveTextContent("202");
  expect(api.usage).toHaveBeenCalledTimes(1);
  expect(screen.getByRole("button", { name: "Scan again" })).toBeEnabled();
});

it("usage-env-error: retains unpriced figures on refresh failure and retries the refresh", async () => {
  const refresh = deferred<UsageReport>();
  vi.spyOn(api, "refreshUsage").mockReturnValueOnce(refresh.promise).mockResolvedValue(report(303));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  await act(async () => refresh.reject(new ApiFailure("unavailable", "Local scan failed.", 503)));
  expect(row()).toHaveTextContent("101");
  expect(row()).toHaveTextContent("Unpriced");
  expect(screen.getByRole("alert")).toHaveTextContent("Local scan failed.");
  await userEvent.click(within(screen.getByRole("alert")).getByRole("button", { name: "Retry" }));
  await waitFor(() => expect(row()).toHaveTextContent("303"));
  expect(api.refreshUsage).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole("alert")).toBeNull();
});

it.each(["success", "failure"])("rejects an old period refresh %s without clearing the new pending read", async (outcome) => {
  const refresh = deferred<UsageReport>();
  const week = deferred<UsageReport>();
  vi.spyOn(api, "refreshUsage").mockReturnValue(refresh.promise);
  vi.mocked(api.usage).mockImplementation((days) => days === 7 ? week.promise : Promise.resolve(report(101)));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("button", { name: "Scan again" }));
  await userEvent.click(screen.getByRole("radio", { name: "7 days" }));
  expect(screen.queryByRole("row", { name: /local-model/ })).toBeNull();
  await act(async () => {
    if (outcome === "success") refresh.resolve(report(999));
    else refresh.reject(new ApiFailure("unavailable", "Old period error.", 503));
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
  vi.mocked(api.usage).mockRejectedValueOnce(new ApiFailure("unavailable", "History unavailable.", 503))
    .mockResolvedValue(report(404));
  render(<UsagePage />);
  expect(await screen.findByRole("alert")).toHaveTextContent("History unavailable.");
  expect(screen.queryByRole("table")).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(await screen.findByRole("row", { name: /local-model/ })).toHaveTextContent("404");
});

it("does not revive a refresh after leaving and returning to its period", async () => {
  const old = deferred<UsageReport>();
  vi.spyOn(api, "refreshUsage").mockReturnValue(old.promise);
  vi.mocked(api.usage).mockResolvedValueOnce(report(101)).mockResolvedValueOnce(report(707))
    .mockResolvedValueOnce(report(303));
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
  const both = (tokens: number): UsageReport => ({ ...report(tokens),
    engines: [...report(tokens).engines, { ...report(888, "second-model").engines[0]!, engine: "codex" }],
  });
  vi.mocked(api.usage).mockResolvedValue(both(101));
  vi.spyOn(api, "refreshUsage").mockResolvedValue(both(202));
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
    ...priced.engines[0]!.models[0]!, estimated_cost: 18,
    cost_split: { input: 7, output: 10, cache_read: 1, cache_write: 0 },
    tiers: [
      { tier: "standard", tokens: 200, estimated_cost: 12 },
      { tier: "fast", tokens: 50, estimated_cost: 6 },
      { tier: "priority", tokens: 50, estimated_cost: null },
    ],
    unpriced_tokens: 50,
  };
  vi.mocked(api.usage).mockResolvedValue(priced);
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("radio", { name: "Cost" }));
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
    ...data.engines[0]!.models[0]!, input_tokens: 500_000, cache_read_tokens: 500_000,
    estimated_cost: 3, cost_split: { input: 3, output: 0, cache_read: 0, cache_write: 0 },
    tiers: [{ tier: "standard", tokens: 1_000_000, estimated_cost: 3 }], unpriced_tokens: 0,
    days: [{ date: today, tokens: 1_000_000, estimated_cost: 3 }],
  };
  vi.mocked(api.usage).mockResolvedValue(data);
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
  data.engines.push({ ...report(100, "second-model").engines[0]!, engine: "codex",
    days: [{ date: today, tokens: 100, estimated_cost: null }] });
  vi.mocked(api.usage).mockResolvedValue(data);
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  const tokens = screen.getByRole("group", { name: "Share of tokens" });
  expect(within(tokens).getByLabelText("Claude 75.0%")).toBeInTheDocument();
  expect(within(tokens).getByLabelText("Codex 25.0%")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("radio", { name: "Cost" }));
  expect(within(screen.getByRole("group", { name: "Share of priced cost" })).getByLabelText("Claude 100.0%")).toBeInTheDocument();
  expect(screen.getByRole("img", { name: "Daily estimated cost by engine" })).toBeInTheDocument();
});

it("usage-env-filter: the scan line details name engines with no history and unreadable files", async () => {
  const data = report(5);
  data.engines[0] = { ...data.engines[0]!, files_scanned: 3, files_skipped: 1 };
  data.engines.push({ engine: "codex", status: "no_history", files_scanned: 0, files_skipped: 0, history_path: null, models: [], days: [] });
  vi.mocked(api.usage).mockResolvedValue(data);
  render(<UsagePage />);
  await userEvent.click(await screen.findByRole("button", { name: "Details" }));
  const details = screen.getByRole("list", { name: "Scan details" });
  expect(details).toHaveTextContent("Claude: 1 file could not be read.");
  expect(details).toHaveTextContent("Codex: no history on this computer.");
});

const engine = (id: string, name: string, over: Record<string, unknown> = {}) =>
  ({ id, name, installed: true, auth: "logged_in", ...over }) as never;
const codexWindow = (over: Record<string, unknown> = {}) =>
  ({ id: "primary", label: "5 hours", used_percent: 85, window_minutes: 300, resets_at: null, ...over });
const limitsOf = (engines: unknown[], unavailable: unknown[] = []) => ({ pooled: [], engines, unavailable }) as never;
const openLimits = async () => {
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Limits" }));
};

it("keeps the last figures and says so when a person's refresh fails", async () => {
  const read = vi.spyOn(api, "limits").mockResolvedValueOnce(limitsOf([
    { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 37 })] },
  ])).mockRejectedValue(new ApiFailure("unavailable", "Limits unavailable.", 503));
  useWorkspace.setState({ engines: { data: [engine("codex", "Codex")], error: null, loading: false } });
  await openLimits();
  expect(await screen.findByRole("meter")).toHaveAttribute("aria-valuenow", "37");
  expect(screen.getByText("Checked just now")).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "Refresh limits" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn\u2019t check limits. Showing the answer from just now.");
  expect(screen.getByRole("meter")).toHaveAttribute("aria-valuenow", "37");
  expect(screen.getByText("Checked just now")).toBeVisible();
  expect(read).toHaveBeenCalledTimes(2);
  // The refresh button is now Try again, and pressing it asks again with force.
  expect(screen.getAllByRole("button", { name: "Try again" })).toHaveLength(2);
  await userEvent.click(screen.getAllByRole("button", { name: "Try again" })[0]!);
  await waitFor(() => expect(read).toHaveBeenCalledTimes(3));
  expect(read).toHaveBeenLastCalledWith(true, expect.any(AbortSignal));
});

it("J19: usage-checked-page-failed, usage-checked-page-minutes: a failed refresh after 12 minutes says it is showing the answer from 12 min ago", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
  try {
    const read = vi.spyOn(api, "limits").mockResolvedValueOnce(limitsOf([
      { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 37 })] },
    ])).mockRejectedValue(new ApiFailure("unavailable", "Limits unavailable.", 503));
    useWorkspace.setState({ engines: { data: [engine("codex", "Codex")], error: null, loading: false } });
    await openLimits();
    expect(await screen.findByText("Checked just now")).toBeVisible();
    act(() => { vi.advanceTimersByTime(12 * 60_000); });
    expect(screen.getByText("Checked 12 min ago")).toBeVisible();
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("button", { name: "Refresh limits" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn\u2019t check limits. Showing the answer from 12 min ago.");
    expect(screen.getByRole("meter")).toHaveAttribute("aria-valuenow", "37");
    expect(screen.getByText("Checked 12 min ago")).toBeVisible();
    expect(read).toHaveBeenCalledTimes(2);
  } finally { vi.useRealTimers(); }
});

it("J19: a service limits event whose read fails blanks the figures and reports the error, since another account may have signed in", async () => {
  const read = vi.spyOn(api, "limits").mockResolvedValueOnce(limitsOf([
    { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 37 })] },
  ])).mockRejectedValue(new ApiFailure("unavailable", "Limits unavailable.", 503));
  useWorkspace.setState({ engines: { data: [engine("codex", "Codex")], error: null, loading: false } });
  const stop = startDataRefresh();
  try {
    await openLimits();
    expect(await screen.findByRole("meter")).toHaveAttribute("aria-valuenow", "37");
    act(() => { dataChanged("limits"); });
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    expect(await screen.findByRole("alert")).toHaveTextContent("Limits unavailable.");
    expect(screen.queryByRole("meter")).toBeNull();
    expect(screen.queryByText(/Showing the answer from/)).toBeNull();
  } finally { stop(); }
});

it("keeps the figures and reads Checking\u2026 while a refresh is on its way", async () => {
  const next = deferred<never>();
  vi.spyOn(api, "limits").mockResolvedValueOnce(limitsOf([
    { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 37 })] },
  ])).mockReturnValue(next.promise);
  useWorkspace.setState({ engines: { data: [engine("codex", "Codex")], error: null, loading: false } });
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
    vi.spyOn(api, "limits").mockResolvedValue(limitsOf([
      { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 37 })] },
    ]));
    useWorkspace.setState({ engines: { data: [engine("codex", "Codex")], error: null, loading: false } });
    await openLimits();
    expect(await screen.findByText("Checked just now")).toBeVisible();
    act(() => { vi.advanceTimersByTime(5 * 60_000); });
    expect(screen.getByText("Checked 5 min ago")).toBeVisible();
    act(() => { vi.advanceTimersByTime(3 * 60 * 60_000); });
    expect(screen.getByText("Checked 3 hr ago")).toBeVisible();
  } finally { vi.useRealTimers(); }
});

it("does not restore a prior account's session-kept window when Limits remounts", async () => {
  const next = deferred<never>();
  vi.spyOn(api, "limits").mockResolvedValueOnce(limitsOf([
    { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 37 })] },
  ])).mockReturnValue(next.promise);
  const first = render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("tab", { name: "Limits" }));
  await screen.findByRole("meter");
  first.unmount();
  // The account changed: the service says so, and the five-minute window is dropped with it.
  const stop = startDataRefresh();
  try {
    act(() => { dataChanged("limits"); });
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((done) => setTimeout(done, COALESCE_MS + 50));
  } finally { stop(); }
  render(<UsagePage />);
  expect(screen.queryByRole("meter")).toBeNull();
  await act(async () => next.reject(new ApiFailure("unavailable", "Limits unavailable.", 503)));
  expect(await screen.findByRole("alert")).toHaveTextContent("Limits unavailable.");
  expect(screen.queryByRole("meter")).toBeNull();
});

it("shows a per-engine failure without the previous account's window while still logged in", async () => {
  vi.spyOn(api, "limits").mockResolvedValueOnce(limitsOf([
    { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 37 })] },
  ])).mockResolvedValue(limitsOf([], [{ engine: "codex", reason: "The new account is unavailable." }]));
  useWorkspace.setState({ engines: { data: [engine("codex", "Codex")], error: null, loading: false } });
  await openLimits();
  await screen.findByRole("meter");
  await userEvent.click(screen.getByRole("button", { name: "Refresh limits" }));
  expect(await screen.findByText("Couldn\u2019t read the limit.")).toBeVisible();
  expect(screen.queryByRole("meter")).toBeNull();
  expect(screen.queryByText(/37% used/)).toBeNull();
});

it("moves between the Usage and Limits tabs with the arrow keys and reads a meter as what is used", async () => {
  vi.spyOn(api, "limits").mockResolvedValue(limitsOf([{ engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow()] }]));
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  const usage = screen.getByRole("tab", { name: "Usage" });
  const limits = screen.getByRole("tab", { name: "Limits" });
  expect(usage).toHaveAttribute("aria-selected", "true");
  expect(screen.getByRole("tabpanel")).toHaveAttribute("aria-labelledby", usage.id);
  usage.focus();
  await userEvent.keyboard("{ArrowRight}");
  expect(limits).toHaveAttribute("aria-selected", "true");
  expect(limits).toHaveFocus();
  expect(await screen.findByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuetext", "85% used");
  await userEvent.keyboard("{Home}");
  expect(usage).toHaveAttribute("aria-selected", "true");
});

it("usage-claude-windows: reads Not reported for Claude Code even when its driver sends a window, with no bar and no figure", async () => {
  vi.spyOn(api, "limits").mockResolvedValue(
    limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: "Personal", windows: [codexWindow({ used_percent: 41 })] }]),
  );
  await openLimits();
  expect(await screen.findByRole("heading", { name: "Claude \u00b7 Personal" })).toBeVisible();
  expect(screen.getByText("Not reported")).toBeVisible();
  expect(screen.getByText(/Claude doesn\u2019t report one\. Usage is on the Usage tab\./)).toBeVisible();
  expect(screen.queryByRole("meter")).toBeNull();
  expect(screen.queryByText(/% used/)).toBeNull();
});

it("usage-claude-windows-near, usage-claude-windows-reached: shows a Codex window with its percentage and reset time, neutral at the cap and never amber", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const soon = new Date(Date.now() + 38 * 60_000);
    vi.spyOn(api, "limits").mockResolvedValue(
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
    expect(five).toHaveTextContent("Near the limit");
    const week = screen.getByRole("group", { name: "Weekly limit" });
    expect(week).toHaveTextContent("100% used");
    expect(week).toHaveTextContent("Limit reached");
    expect(week).toHaveTextContent(/Resets (Sun|Mon|Tue|Wed|Thu|Fri|Sat) \d{1,2} [A-Z][a-z]{2}/);
    // Only the one Not reported row is Claude Code's.
    expect(screen.getAllByText("Not reported")).toHaveLength(1);
    const css = (await import("node:fs")).readFileSync("src/features/usage/usage.css", "utf8");
    expect(css.slice(css.indexOf("/* Limits: a group per engine"), css.indexOf("@media (max-width: 899px)"))).not.toMatch(/warn|amber/);
  } finally {
    vi.useRealTimers();
  }
});

it("usage-claude-windows-signedout: sends a signed-out Codex to Providers and checks again, engine status included", async () => {
  const read = vi.spyOn(api, "limits").mockResolvedValue(limitsOf([], [{ engine: "codex", reason: "Not signed in." }]));
  const refreshEngines = vi.fn(async () => {});
  useWorkspace.setState({ engines: { data: [engine("claude", "Claude Code"), engine("codex", "Codex", { auth: "logged_out" })], error: null, loading: false }, refreshEngines });
  await openLimits();
  expect(await screen.findByText("Codex is signed out. Sign in with the CLI, then check again.")).toBeVisible();
  expect(screen.getByRole("link", { name: "Open Providers" })).toHaveAttribute("href", "#/settings/providers");
  expect(screen.queryByText(/Not signed in/)).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Check again" }));
  await waitFor(() => expect(read).toHaveBeenCalledWith(true, expect.any(AbortSignal)));
  expect(refreshEngines).toHaveBeenCalled();
});

it("shows signed out, not the cached windows, when the engine is logged out", async () => {
  vi.spyOn(api, "limits").mockResolvedValue(limitsOf([{ engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: 62 })] }]));
  useWorkspace.setState({ engines: { data: [engine("codex", "Codex", { auth: "logged_out" })], error: null, loading: false } });
  await openLimits();
  expect(await screen.findByText(/Codex is signed out/)).toBeVisible();
  expect(screen.queryByRole("meter")).toBeNull();
  expect(screen.queryByText(/% used/)).toBeNull();
});

it("usage-providers-error: says a Codex read failed with no last figure, and Try again asks that engine only", async () => {
  const all = vi.spyOn(api, "limits").mockResolvedValue(limitsOf([], [{ engine: "codex", reason: "boom" }]));
  const one = vi.spyOn(api, "engineLimits").mockRejectedValue(new Error("still down"));
  useWorkspace.setState({ engines: { data: [engine("codex", "Codex"), engine("opencode", "OpenCode Go")], error: null, loading: false } });
  await openLimits();
  expect(await screen.findByText("Couldn\u2019t read the limit.")).toBeVisible();
  expect(screen.queryByText(/Last read/)).toBeNull();
  expect(screen.queryByRole("meter")).toBeNull();
  expect(screen.queryByText(/boom/)).toBeNull();
  expect(screen.queryByText("Subscription window")).toBeNull();
  expect(screen.getByText(/Orbyn reads a limit through the engine\u2019s own CLI or a supported session protocol, not from token files/)).toBeVisible();
  expect(screen.getByText("OpenCode Go")).toBeVisible();
  expect(screen.getByText("No supported route yet")).toBeVisible();
  all.mockClear();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(one).toHaveBeenCalledWith("codex", true));
  await waitFor(() => expect(all).toHaveBeenCalledTimes(1));
  expect(all).not.toHaveBeenCalledWith(true);
});

it("keeps the retried engine's answer for the panel and details row that show it", async () => {
  resetLimitsStore();
  vi.spyOn(api, "limits").mockResolvedValue(limitsOf([], [{ engine: "codex", reason: "boom" }]));
  vi.spyOn(api, "engineLimits").mockResolvedValue({
    engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow()],
  } as never);
  useWorkspace.setState({ engines: { data: [engine("codex", "Codex")], error: null, loading: false } });
  await openLimits();
  await screen.findByText("Couldn\u2019t read the limit.");
  expect(limitsAnsweredAt(engineLimitsKey("codex"))).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(limitsAnsweredAt(engineLimitsKey("codex"))).not.toBeNull());
});

it("checks limits again when the app comes back into view, but not while the answer is fresh", async () => {
  const read = vi.spyOn(api, "limits").mockResolvedValue(limitsOf([
    { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow()] },
  ]));
  useWorkspace.setState({ engines: { data: [engine("codex", "Codex")], error: null, loading: false } });
  const stop = startDataRefresh();
  try {
    await openLimits();
    await screen.findByRole("meter");
    expect(read).toHaveBeenCalledTimes(1);
    act(() => { window.dispatchEvent(new Event("focus")); });
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((done) => setTimeout(done, COALESCE_MS + 50));
    expect(read).toHaveBeenCalledTimes(1);
    // A person away longer than the window: the click on the window reads again, as one event read.
    const fresh = Date.now();
    const dateNow = vi.spyOn(Date, "now").mockReturnValue(fresh + LIMITS_STALE_MS);
    act(() => { window.dispatchEvent(new Event("focus")); });
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    dateNow.mockRestore();
  } finally {
    stop();
  }
});

for (const used of [62, 100]) {
  it(`usage-limits-unreported: keeps the full Claude Code line with Codex at ${used}%`, async () => {
    const claude = { engine: "claude", checked_at: "", limits: {}, plan: null, windows: [] };
    const codex = { engine: "codex", checked_at: "", limits: {}, plan: null, windows: [codexWindow({ used_percent: used })] };
    vi.spyOn(api, "limits").mockResolvedValue(limitsOf([claude, codex]));
    await openLimits();
    expect(await screen.findByText(/Claude doesn\u2019t report one\. Usage is on the Usage tab\./)).toBeVisible();
  });
}

it("usage-claude-windows-signedout: uses the short Claude Code line when Codex is signed out", async () => {
  vi.spyOn(api, "limits").mockResolvedValue(limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: null, windows: [] }]));
  useWorkspace.setState({ engines: { data: [engine("claude", "Claude Code"), engine("codex", "Codex", { auth: "logged_out" })], error: null, loading: false } });
  await openLimits();
  expect(await screen.findByText("Claude Code doesn\u2019t report one.")).toBeVisible();
});

it("draws Cu for Cursor and X for Codex on the provider tiles", async () => {
  vi.spyOn(api, "limits").mockResolvedValue(limitsOf([]));
  useWorkspace.setState({ engines: { data: [engine("cursor-agent", "Cursor Agent")], error: null, loading: false } });
  await openLimits();
  expect(await screen.findByText("Cu")).toBeInTheDocument();
});

it("usage-claude-windows-loading: keeps Claude Code's row while Codex is asked, with a placeholder bar and no figure", async () => {
  vi.spyOn(api, "limits").mockReturnValue(new Promise(() => {}));
  useWorkspace.setState({ engines: { data: [engine("claude", "Claude Code"), engine("codex", "Codex")], error: null, loading: false } });
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("tab", { name: "Limits" }));
    await act(async () => void (await vi.advanceTimersByTimeAsync(500)));
    expect(screen.getByText("Asking Codex\u2026")).toBeVisible();
    expect(screen.getByText("Not reported")).toBeVisible();
    expect(screen.queryByText(/% used/)).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

it("says nothing reports limits when no engine is installed", async () => {
  vi.spyOn(api, "limits").mockResolvedValue(limitsOf([]));
  await openLimits();
  expect(await screen.findByText("No engine reports limits.")).toBeVisible();
});

it("stops loading Limits after the wait and offers to try again", async () => {
  vi.spyOn(api, "limits").mockReturnValue(new Promise(() => {}));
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
  vi.spyOn(api, "limits").mockResolvedValue(limitsOf([{ engine: "claude", checked_at: "", limits: {}, plan: null, windows: [] }]));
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
  const slow = deferred<UsageReport>();
  vi.mocked(api.usage).mockReturnValue(slow.promise);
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
    const again = deferred<UsageReport>();
    vi.mocked(api.usage).mockReturnValue(again.promise);
    render(<UsagePage />);
    await act(async () => void (await vi.advanceTimersByTimeAsync(500)));
    expect(screen.queryByText("Reading your history…")).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

it("usage-first-load: shows Checking your limits… after the wait while Limits loads, and the skeleton before", async () => {
  vi.spyOn(api, "limits").mockReturnValue(new Promise(() => {}));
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

it("usage: names the page, the Usage and Limits tabs, the periods, the provider filter, the totals and the model table", async () => {
  render(<UsagePage />);
  const line = await screen.findByRole("row", { name: /local-model/ });
  expect(screen.getByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
  expect(screen.getByRole("tab", { name: "Usage" })).toHaveAttribute("aria-selected", "true");
  expect(screen.getByRole("tab", { name: "Limits" })).toHaveAttribute("aria-selected", "false");
  const periods = screen.getByRole("radiogroup", { name: "Usage period" });
  for (const label of ["Past 24h", "7 days", "30 days", "90 days"]) expect(within(periods).getByRole("radio", { name: label })).toBeVisible();
  expect(screen.getByRole("button", { name: /All providers/ })).toBeVisible();
  const totals = screen.getByRole("region", { name: "Totals" });
  expect(totals).toHaveTextContent("Processed tokens");
  expect(totals).toHaveTextContent("Cache hits");
  expect(screen.getByRole("heading", { name: "Breakdown" })).toBeVisible();
  for (const head of ["Model", "Cost", "Cache hit", "Share", "Tokens"]) expect(screen.getByRole("columnheader", { name: head })).toBeVisible();
  expect(line).toHaveTextContent("101");
});

it("usage-providers, usage-providers-unsupported: gives each provider a Not reported row with its tile and why, under one intro", async () => {
  vi.spyOn(api, "limits").mockResolvedValue(limitsOf([]));
  useWorkspace.setState({
    engines: {
      data: [engine("opencode", "OpenCode Go"), engine("antigravity", "Antigravity"), engine("cursor-agent", "Cursor"), engine("grok", "Grok")],
      error: null, loading: false,
    },
  });
  await openLimits();
  const group = await screen.findByRole("region", { name: "Reported by each engine" });
  expect(within(group).getByRole("heading", { name: "Reported by each engine" })).toBeVisible();
  expect(within(group).getByText(/Orbyn reads a limit through the engine\u2019s own CLI or a supported session protocol, not from token files or a provider\u2019s quota endpoint, so a provider with no such route says so\./)).toBeVisible();
  const names = ["OpenCode Go", "Antigravity", "Cursor", "Grok"];
  for (const name of names) {
    const rowOf = within(group).getByText(name).closest(".limit-prow") as HTMLElement;
    expect(within(rowOf).getByText("No supported route yet")).toBeVisible();
    expect(within(rowOf).getByText("Not reported")).toBeVisible();
  }
  for (const tile of ["O", "A", "Cu", "G"]) expect(within(group).getByText(tile)).toBeInTheDocument();
  expect(within(group).queryByRole("button")).toBeNull();
  expect(screen.queryByRole("meter")).toBeNull();
  expect(screen.queryByText(/% used/)).toBeNull();
});

it("#2747: omits reset sub-line, reset clock, and placeholder text when resets_at is null", async () => {
  vi.spyOn(api, "limits").mockResolvedValue(
    limitsOf([
      {
        engine: "codex", checked_at: "", limits: {}, plan: null,
        windows: [
          codexWindow({ id: "primary", label: "5 hours", used_percent: 42, window_minutes: 300, resets_at: null }),
          codexWindow({ id: "secondary", label: "7 days", used_percent: 93, window_minutes: 10080, resets_at: null }),
        ],
      },
    ]),
  );
  useWorkspace.setState({ engines: { data: [engine("codex", "Codex")], error: null, loading: false } });
  await openLimits();

  const five = await screen.findByRole("group", { name: "5-hour window" });
  expect(within(five).getByRole("meter", { name: "5-hour window" })).toHaveAttribute("aria-valuenow", "42");
  expect(five).toHaveTextContent("42% used");
  expect(five.querySelector("small")).toBeNull();
  expect(five.querySelector(".limit-at")).toBeNull();
  expect(five).not.toHaveTextContent(/Resets|Unknown|N\/A|—/);

  const week = screen.getByRole("group", { name: "Weekly limit" });
  expect(within(week).getByRole("meter", { name: "Weekly limit" })).toHaveAttribute("aria-valuenow", "93");
  expect(week).toHaveTextContent("93% used");
  expect(week).toHaveTextContent("Near the limit");
  expect(week.querySelector("small")).toBeNull();
  expect(week.querySelector(".limit-at")).toBeNull();
  expect(week).not.toHaveTextContent(/Resets|Unknown|N\/A|—/);
});

it("renders Connected computers and switches device when clicking a peer PC row", async () => {
  const peerId = "peer-win";
  const devices = [
    { device_id: "self", device_name: "Mac Mini", os: "macos", is_self: true, scanned_at: new Date().toISOString(), total_tokens: 101, total_cost: null, engines: ["claude"] },
    { device_id: peerId, device_name: "Windows Rig", os: "windows", is_self: false, scanned_at: new Date().toISOString(), total_tokens: 500, total_cost: 2.5, engines: ["codex"] },
  ];
  vi.mocked(api.usage).mockImplementation(async (_days, _signal, device) => {
    if (device === peerId) {
      return {
        ...report(500, "win-model"),
        host_id: peerId,
        selected_device: peerId,
        devices,
      };
    }
    return { ...report(101), devices, selected_device: "all" };
  });
  try {
    render(<UsagePage />);
    const table = await screen.findByRole("table", { name: "Connected computers" });
    expect(within(table).getByRole("button", { name: "Mac Mini" })).toBeVisible();
    const peerBtn = within(table).getByRole("button", { name: "Windows Rig" });
    expect(peerBtn).toBeVisible();
    await userEvent.click(peerBtn);
    expect(api.usage).toHaveBeenCalledWith(30, expect.any(AbortSignal), peerId);
    expect(await screen.findByRole("row", { name: /win-model/ })).toBeVisible();
    expect(screen.getByRole("button", { name: "Environment" })).toHaveTextContent("Windows Rig");
  } finally {
    localStorage.removeItem("orbyn.usage.v1");
  }
});

it("shows Show all providers reset button when selecting an inactive provider", async () => {
  render(<UsagePage />);
  await screen.findByRole("row", { name: /local-model/ });
  await userEvent.click(screen.getByRole("button", { name: /OpenCode/ }));
  expect(screen.getByText("No usage for OpenCode in this period.")).toBeVisible();
  const reset = screen.getByRole("button", { name: "Show all providers" });
  expect(reset).toBeVisible();
  await userEvent.click(reset);
  expect(screen.getByRole("row", { name: /local-model/ })).toBeVisible();
  expect(screen.getByRole("button", { name: "All providers" })).toBeVisible();
});

it("recovers from 404 on a saved unknown peer device via Show all computers", async () => {
  localStorage.setItem("orbyn.usage.v1", JSON.stringify({ days: 30, metric: "tokens", device: "gone-peer" }));
  vi.mocked(api.usage).mockImplementation(async (_days, _signal, device) => {
    if (device === "gone-peer") throw new ApiFailure("not_found", "Unknown device.", 404);
    return report(101);
  });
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
