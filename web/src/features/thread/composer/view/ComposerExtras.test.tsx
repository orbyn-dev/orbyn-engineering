import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineLimits, JsonValue, Run, Thread, UsageSessionPage, UsageSessionRow } from "../../../../api/types";
import { ApiFailure } from "../../../../api/client";
import { applyEvents, emptyLog } from "../../../../product/timeline/projection";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import type { StashedPrompt } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { openUsageSession } from "../../../usage";
import { api } from "../../api";
import {
  CompactOffer, ContextMeter, FORCE_STOP_AFTER_MS, InlineLimits, StashDrawer, StopNotice, usageShare,
} from "./ComposerExtras";

vi.mock("../../../usage", () => ({ openUsageSession: vi.fn() }));

const thread: Thread = {
  id: "t", project_id: "p", title: "Thread", engine: "claude",
  model: null, cwd: "/repo", worktree: null, skill_profile: null,
  active_run: null, last_run_state: null, created_at: "", updated_at: "", scratch: false,
};

const compactCommand = { name: "compact", description: "Compact the conversation", source: "orbyn" };
const oldItem = (minutes = 6) => [{ ts: new Date(Date.now() - minutes * 60_000).toISOString() }];

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

const setUsage = (usage: JsonValue) => {
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, t: { ...emptyLog, usage } } }));
};

const limits = (windows: EngineLimits["windows"]): EngineLimits => ({
  engine: "codex",
  checked_at: "",
  limits: {},
  windows,
  plan: null,
});

const sessionRow = (over: Partial<UsageSessionRow> = {}): UsageSessionRow => ({
  thread_id: "t",
  project_id: "p",
  title: "Thread",
  bot: null,
  engine: "claude",
  account: "claude",
  session: "sess-1",
  turns: 6,
  steps: 141,
  cumulative_tokens: 8_049_685,
  uncached_input_tokens: 500_000,
  cache_read_tokens: 6_000_000,
  cache_write_tokens: 0,
  output_tokens: 1_500_000,
  cache_hit: 0.8587,
  unknown_requests: 0,
  speed_tokens_per_second: 65,
  context_used_tokens: 43_520,
  context_window_tokens: 128_000,
  context_percent: 34,
  last_at: "2026-12-10T01:00:00Z",
  measured_zero: false,
  unknown: false,
  ...over,
});

const sessionPage = (over: Partial<UsageSessionRow> = {}): UsageSessionPage => ({
  sessions: [sessionRow(over)],
  coverage: [],
});

beforeEach(() => {
  useWorkspace.setState({ threads: { t: thread } });
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  vi.spyOn(api, "commands").mockResolvedValue([]);
  vi.spyOn(api, "threadUsage").mockResolvedValue(null);
  vi.spyOn(api, "thread").mockResolvedValue(thread);
  vi.spyOn(api, "usageSessions").mockResolvedValue({ sessions: [], coverage: [] });
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.mocked(openUsageSession).mockReset();
});

describe("usageShare", () => {
  it("reads only a positive context window and a numeric token count", () => {
    expect(usageShare(null)).toBeNull();
    expect(usageShare(undefined)).toBeNull();
    expect(usageShare("5" as JsonValue)).toBeNull();
    expect(usageShare([] as JsonValue)).toBeNull();
    expect(usageShare({ total_tokens: 5 })).toBeNull();
    expect(usageShare({ total_tokens: "5", context_window: 10 })).toBeNull();
    expect(usageShare({ total_tokens: 5, context_window: 0 })).toBeNull();
    expect(usageShare({ total_tokens: 5, context_window: -1 })).toBeNull();
    const report = { total_tokens: 500, context_window: 2000, raw: { schema: "orbyn-harness-usage-v1" } };
    expect(usageShare(report)).toBeNull();
    expect(usageShare({ ...report, raw: { ...report.raw, context_used_tokens: 150 } })).toEqual({ used: 150, window: 2000 });
    expect(usageShare({ total_tokens: 500, context_window: 2000 })).toEqual({ used: 500, window: 2000 });
  });
});

describe("ContextMeter", () => {
  it("draws nothing without a usable usage report", () => {
    const { container } = render(<ContextMeter threadId="t" disabled={false} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("renders one accessible trigger with ring + percent and clamps a report over the window at 100%", async () => {
    setUsage({ total_tokens: 1500, context_window: 20000 });
    render(<ContextMeter threadId="t" disabled={false} />);
    const trigger = await screen.findByRole("button", { name: "Context 7.5% used, 1.5k of 20k tokens" });
    expect(trigger).toHaveAttribute("data-context-trigger");
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).toHaveAttribute("aria-controls");
    expect(trigger).toHaveAttribute("title", "Context 7.5% used, 1.5k of 20k tokens");
    expect(within(trigger).getByText("7.5%")).toBeVisible();
    expect(within(trigger).getByText("7.5%")).toHaveAttribute("aria-hidden");
    expect(screen.queryByRole("dialog", { name: "Context and session usage" })).toBeNull();

    act(() => setUsage({ total_tokens: 25000, context_window: 20000 }));
    expect(await screen.findByRole("button", { name: "Context 100% used, 25k of 20k tokens" })).toBeVisible();
  });

  it("clears the previous model meter on a live or replayed selection change", () => {
    const events = [{ total_tokens: 150, context_window: 500 }, null].map((value, index) => ({
      thread_id: "t", seq: index + 1, ts: "", run_id: null, event: { type: "CUSTOM" as const, name: "usage", value },
    }));
    const first = applyEvents("t", emptyLog, events.slice(0, 1));
    setUsage(first.usage);
    const { container } = render(<ContextMeter threadId="t" disabled={false} />);
    fireEvent.click(screen.getByRole("button", { name: /Context 30% used/ }));
    expect(screen.getByRole("dialog", { name: "Context and session usage" })).toBeVisible();
    act(() => setUsage(applyEvents("t", first, events.slice(1)).usage));
    expect(container).toBeEmptyDOMElement();
    expect(applyEvents("t", emptyLog, events).usage).toBeNull();
    act(() => setUsage({ total_tokens: 100, context_window: 1000 }));
    expect(screen.getByRole("button", { name: /Context 10% used/ })).toHaveAttribute("aria-expanded", "false");
  });

  it("toggles the popover, closes on Escape with focus return, closes on outside click and blur outside", async () => {
    const user = userEvent.setup();
    setUsage({ total_tokens: 43_520, context_window: 128_000 });
    vi.mocked(api.usageSessions).mockResolvedValue(sessionPage());
    render(
      <div>
        <button type="button">Outside button</button>
        <ContextMeter threadId="t" disabled={false} />
      </div>,
    );
    const trigger = await screen.findByRole("button", { name: "Context 34% used, 43.5k of 128k tokens" });
    await user.click(trigger);
    const dialog = await screen.findByRole("dialog", { name: "Context and session usage" });
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(trigger).toHaveAttribute("aria-controls", dialog.id);
    expect(within(dialog).getByText("Context window")).toBeVisible();
    expect(within(dialog).getByText("43,520 / 128,000 tokens")).toBeVisible();
    expect(within(dialog).getByText("34%")).toBeVisible();
    expect(within(dialog).getByText("Session usage")).toBeVisible();
    expect(await within(dialog).findByText("8,049,685 tokens · 85.87% cache hit · ~65 tok/s · 6 turns · 141 steps")).toBeVisible();

    // Move focus inside the popover, then press Escape: closes and returns focus to trigger.
    const openUsageBtn = within(dialog).getByRole("button", { name: "Open Usage" });
    openUsageBtn.focus();
    expect(openUsageBtn).toHaveFocus();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Context and session usage" })).toBeNull());
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).toHaveFocus();

    // Re-open with Enter, then click outside to close.
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("dialog", { name: "Context and session usage" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Outside button" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Context and session usage" })).toBeNull());

    // Re-open, then blur outside to close.
    await user.click(trigger);
    expect(await screen.findByRole("dialog", { name: "Context and session usage" })).toBeVisible();
    fireEvent.blur(trigger, { relatedTarget: screen.getByRole("button", { name: "Outside button" }) });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Context and session usage" })).toBeNull());
  });

  it("distinguishes all 5 session usage telemetry states and stays safe on wrong-shaped responses", async () => {
    const user = userEvent.setup();
    setUsage({ total_tokens: 43_520, context_window: 128_000 });

    // 1. Loading
    const pendingRead = deferred<UsageSessionPage>();
    vi.mocked(api.usageSessions).mockReturnValueOnce(pendingRead.promise);
    const view = render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 34% used/ }));
    expect(await screen.findByText("Reading session usage…")).toBeVisible();

    // 2. Not recorded (wrong-shaped answer)
    await act(async () => pendingRead.resolve({ sessions: undefined, coverage: [] } as unknown as UsageSessionPage));
    expect(await screen.findByText("Not recorded yet")).toBeVisible();
    view.unmount();

    // 3. Unknown — provider reported no usage
    vi.mocked(api.usageSessions).mockResolvedValueOnce(
      sessionPage({ turns: null, steps: null, cumulative_tokens: null, cache_hit: null, speed_tokens_per_second: null, unknown: true }),
    );
    const viewUnknown = render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 34% used/ }));
    expect(await screen.findByText("Unknown — provider reported no usage")).toBeVisible();
    expect(screen.queryByText(/0 tokens · not started/)).toBeNull();
    viewUnknown.unmount();

    // 4. Measured zero
    vi.mocked(api.usageSessions).mockResolvedValueOnce(
      sessionPage({ turns: 0, steps: 0, cumulative_tokens: 0, cache_hit: null, speed_tokens_per_second: null, measured_zero: true, unknown: false }),
    );
    const viewZero = render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 34% used/ }));
    expect(await screen.findByText("0 tokens · not started")).toBeVisible();
    viewZero.unmount();

    // 5a. Partial (omits null fields, never turns null into 0)
    vi.mocked(api.usageSessions).mockResolvedValueOnce(
      sessionPage({ turns: 1, steps: null, cumulative_tokens: 1200, cache_hit: null, speed_tokens_per_second: null, measured_zero: false, unknown: false }),
    );
    const viewPartial = render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 34% used/ }));
    expect(await screen.findByText("1,200 tokens · 1 turn")).toBeVisible();
    expect(screen.queryByText(/cache hit|tok\/s|step/)).toBeNull();
    viewPartial.unmount();

    // 5b. Partial with null cumulative_tokens (show only measured fields, never 0)
    vi.mocked(api.usageSessions).mockResolvedValueOnce(
      sessionPage({ turns: 2, steps: null, cumulative_tokens: null, cache_hit: null, speed_tokens_per_second: null, measured_zero: false, unknown: false }),
    );
    render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 34% used/ }));
    expect(await screen.findByText("2 turns")).toBeVisible();
  });

  it.each([false, true])("keeps this thread’s readings when total usage is unknown (other row first: %s)", async (mixed) => {
    setUsage({ total_tokens: 43_520, context_window: 128_000 });
    const page = sessionPage({ cumulative_tokens: null, unknown: true, turns: 2, steps: 7, cache_hit: 0, speed_tokens_per_second: 65 });
    if (mixed) page.sessions.unshift(sessionRow({ thread_id: "other", cumulative_tokens: 999 }));
    vi.mocked(api.usageSessions).mockResolvedValueOnce(page);
    render(<ContextMeter threadId="t" disabled={false} />);
    await userEvent.click(await screen.findByRole("button", { name: /Context 34% used/ }));
    expect(await screen.findByText("0% cache hit · ~65 tok/s · 2 turns · 7 steps")).toBeVisible();
    expect(screen.getByRole("note")).toHaveTextContent("Partial — provider did not report complete usage");
    expect(screen.queryByText(/999 tokens/)).toBeNull();
  });

  it("reports failed session usage reads honestly with Retry busy state instead of Not recorded yet", async () => {
    const user = userEvent.setup();
    setUsage({ total_tokens: 43_520, context_window: 128_000 });
    const retryRead = deferred<UsageSessionPage>();
    vi.mocked(api.usageSessions)
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Usage store offline.", 503))
      .mockReturnValueOnce(retryRead.promise);
    render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 34% used/ }));
    const dialog = await screen.findByRole("dialog", { name: "Context and session usage" });
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Couldn’t read session usage");
    expect(within(dialog).queryByText("Not recorded yet")).toBeNull();
    const retryBtn = within(dialog).getByRole("button", { name: "Retry" });
    await user.click(retryBtn);
    expect(retryBtn).toBeDisabled();
    expect(retryBtn).toHaveAttribute("aria-busy", "true");
    await act(async () => retryRead.resolve(sessionPage({ cumulative_tokens: 4_200, turns: 2, steps: 5, cache_hit: null, speed_tokens_per_second: null })));
    expect(await within(dialog).findByText("4,200 tokens · 2 turns · 5 steps")).toBeVisible();
    expect(within(dialog).queryByRole("alert")).toBeNull();
  });

  it("shows partial-coverage notes for unknown_requests, empty sessions with coverage, and omits them for complete usage", async () => {
    const user = userEvent.setup();
    setUsage({ total_tokens: 43_520, context_window: 128_000 });
    const openDialog = async (page: UsageSessionPage) => {
      vi.mocked(api.usageSessions).mockResolvedValueOnce(page);
      const view = render(<ContextMeter threadId="t" disabled={false} />);
      await user.click(await screen.findByRole("button", { name: /Context 34% used/ }));
      return { view, dialog: await screen.findByRole("dialog", { name: "Context and session usage" }) };
    };
    const partialRow = sessionRow({ cumulative_tokens: 12_500, turns: 3, steps: 8, cache_hit: null, speed_tokens_per_second: null, unknown_requests: 2 });
    const coverageNote = "One request lacked a token breakdown.";
    const partial = await openDialog({ sessions: [partialRow], coverage: [coverageNote, coverageNote] });
    expect(await within(partial.dialog).findByText("12,500 tokens · 3 turns · 8 steps")).toBeVisible();
    const noteBox = within(partial.dialog).getByRole("note");
    expect(within(noteBox).getByText("Partial — 2 requests with unknown token split")).toBeVisible();
    expect(within(noteBox).getAllByText(coverageNote)).toHaveLength(1);
    partial.view.unmount();
    const splitNote = "2 requests had an unknown token split; totals remain included.";
    const dedup = await openDialog({ sessions: [partialRow], coverage: [splitNote] });
    const dedupNotes = within(dedup.dialog).getByRole("note");
    expect(within(dedupNotes).getByText(splitNote)).toBeVisible();
    expect(within(dedupNotes).queryByText("Partial — 2 requests with unknown token split")).toBeNull();
    dedup.view.unmount();
    const emptyNote = "Unattributed requests could not be matched to a thread.";
    const empty = await openDialog({ sessions: [], coverage: [emptyNote, emptyNote] });
    expect(await within(empty.dialog).findByText("Not recorded yet")).toBeVisible();
    expect(within(within(empty.dialog).getByRole("note")).getAllByText(emptyNote)).toHaveLength(1);
    empty.view.unmount();
    const complete = await openDialog(sessionPage({ unknown_requests: 0, unknown: false }));
    expect(await within(complete.dialog).findByText("8,049,685 tokens · 85.87% cache hit · ~65 tok/s · 6 turns · 141 steps")).toBeVisible();
    expect(within(complete.dialog).queryByRole("note")).toBeNull();
  });

  it("closes popover and calls openUsageSession on Open Usage click", async () => {
    const user = userEvent.setup();
    setUsage({ total_tokens: 43_520, context_window: 128_000 });
    render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 34% used/ }));
    await user.click(await screen.findByRole("button", { name: "Open Usage" }));
    expect(openUsageSession).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog", { name: "Context and session usage" })).toBeNull();
  });

  it("omits Compact conversation when the engine does not list /compact", async () => {
    const user = userEvent.setup();
    setUsage({ total_tokens: 1000, context_window: 10000 });
    render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 10% used/ }));
    expect(screen.queryByRole("button", { name: "Compact conversation" })).toBeNull();
  });

  it("offers Compact conversation when the engine lists /compact, and reports a refused compact", async () => {
    const user = userEvent.setup();
    setUsage({ total_tokens: 1000, context_window: 10000 });
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    const start = vi.spyOn(api, "startRun").mockRejectedValueOnce(new ApiFailure("busy", "Stop the run first.", 409));
    render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 10% used/ }));
    const compactBtn = await screen.findByRole("button", { name: "Compact conversation" });
    await user.click(compactBtn);
    expect(start).toHaveBeenCalledWith("t", "/compact");
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't compact. Stop the run first.");
    expect(compactBtn).toBeEnabled();
  });

  it("compacts on press, disables Compact conversation while disabled prop is true, and refreshes thread", async () => {
    const user = userEvent.setup();
    setUsage({ total_tokens: 1000, context_window: 10000 });
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    const start = vi.spyOn(api, "startRun").mockResolvedValue({} as Run);
    const view = render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 10% used/ }));
    await user.click(await screen.findByRole("button", { name: "Compact conversation" }));
    expect(start).toHaveBeenCalledWith("t", "/compact");
    await waitFor(() => expect(api.thread).toHaveBeenCalledWith("t"));
    view.unmount();

    const busyView = render(<ContextMeter threadId="t" disabled />);
    const busyTrigger = await within(busyView.container).findByRole("button", { name: /Context 10% used/ });
    expect(busyTrigger).toBeEnabled();
    await user.click(busyTrigger);
    expect(await within(busyView.container).findByRole("button", { name: "Compact conversation" })).toBeDisabled();
  });

  it("guards against duplicate compact clicks while in flight and shows Compacting… with aria-busy", async () => {
    const user = userEvent.setup();
    setUsage({ total_tokens: 9000, context_window: 10000 });
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    const inFlight = deferred<Run>();
    const start = vi.spyOn(api, "startRun").mockReturnValue(inFlight.promise);
    render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 90% used/ }));
    const compactBtn = await screen.findByRole("button", { name: "Compact conversation" });
    await user.dblClick(compactBtn);
    expect(start).toHaveBeenCalledTimes(1);
    expect(compactBtn).toBeDisabled();
    expect(compactBtn).toHaveAttribute("aria-busy", "true");
    expect(compactBtn).toHaveTextContent("Compacting…");

    await act(async () => inFlight.resolve({} as Run));
    await waitFor(() => expect(compactBtn).toBeEnabled());
    expect(compactBtn).toHaveTextContent("Compact conversation");
  });

  it("disables Compact conversation and shows Compacting… while the thread is actively compacting", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({
      threads: { t: { ...thread, active_run: { id: "r-cmp", thread_id: "t", state: "running" } as never } },
    });
    useThreadLogs.setState({
      logs: { t: { ...emptyLog, usage: { total_tokens: 9000, context_window: 10000 } } },
      prompts: { t: [{ runId: "r-cmp", text: "/compact" }] },
    });
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 90% used/ }));
    const compactBtn = await screen.findByRole("button", { name: "Compacting…" });
    expect(compactBtn).toBeDisabled();
    expect(compactBtn).toHaveAttribute("aria-busy", "true");
  });

  it("closes popover and ignores stale compact failures after switching threads", async () => {
    const user = userEvent.setup();
    let rejectRun: (reason?: unknown) => void = () => undefined;
    vi.spyOn(api, "startRun").mockImplementation(() => new Promise<Run>((_, reject) => { rejectRun = reject; }));
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    useWorkspace.setState({ threads: { t: thread, t2: { ...thread, id: "t2" } } });
    useThreadLogs.setState({
      logs: {
        t: { ...emptyLog, usage: { total_tokens: 9000, context_window: 10000 } },
        t2: { ...emptyLog, usage: { total_tokens: 9000, context_window: 10000 } },
      },
    });
    const view = render(<ContextMeter threadId="t" disabled={false} />);
    await user.click(await screen.findByRole("button", { name: /Context 90% used/ }));
    await user.click(await screen.findByRole("button", { name: "Compact conversation" }));
    view.rerender(<ContextMeter threadId="t2" disabled={false} />);
    expect(screen.queryByRole("dialog", { name: "Context and session usage" })).toBeNull();
    await user.click(await screen.findByRole("button", { name: /Context 90% used/ }));
    const compactBtn2 = await screen.findByRole("button", { name: "Compact conversation" });
    expect(compactBtn2).toBeEnabled();
    await act(async () => rejectRun(new ApiFailure("busy", "Stale failure.", 409)));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(compactBtn2).toBeEnabled();
  });
});

describe("CompactOffer", () => {
  const offer = (over: Partial<{ engine: string; active: boolean; items: { ts: string }[] }> = {}) => (
    <CompactOffer
      threadId="t"
      engine={over.engine ?? "claude"}
      active={over.active ?? false}
      items={over.items ?? oldItem()}
    />
  );

  it("waits for the kept usage report before deciding, then offers and dismisses for this visit", async () => {
    const read = deferred<JsonValue | null>();
    vi.mocked(api.threadUsage).mockReturnValueOnce(read.promise);
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    render(offer());
    await waitFor(() => expect(api.threadUsage).toHaveBeenCalledWith("t", expect.any(AbortSignal)));
    expect(screen.queryByRole("status")).toBeNull();
    await act(async () => read.resolve(null));
    const status = await screen.findByRole("status");
    expect(status).toHaveTextContent("Prompt cache expired. Compact before next turn?");
    await userEvent.click(within(status).getByRole("button", { name: "Dismiss compact offer" }));
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("uses the usage already streamed into the log instead of waiting for the kept report", async () => {
    setUsage({ total_tokens: 10, context_window: 1000 });
    vi.mocked(api.threadUsage).mockReturnValue(new Promise<JsonValue | null>(() => undefined));
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    render(offer());
    expect(await screen.findByRole("status")).toBeVisible();
  });

  it("compacts, dims while the run starts, dismisses on success and refreshes the thread", async () => {
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    const started = deferred<Run>();
    const start = vi.spyOn(api, "startRun").mockReturnValue(started.promise);
    render(offer());
    const status = await screen.findByRole("status");
    const button = within(status).getByRole("button", { name: "Compact" });
    await userEvent.click(button);
    expect(button).toBeDisabled();
    expect(start).toHaveBeenCalledWith("t", "/compact");
    await act(async () => started.resolve({} as Run));
    await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
    expect(api.thread).toHaveBeenCalledWith("t");
  });

  it("keeps the offer and explains a failed compact", async () => {
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    vi.spyOn(api, "startRun").mockRejectedValueOnce(new ApiFailure("busy", "Stop the run first.", 409));
    render(offer());
    const status = await screen.findByRole("status");
    await userEvent.click(within(status).getByRole("button", { name: "Compact" }));
    expect(await screen.findByText("Couldn't compact. Stop the run first.")).toBeVisible();
    expect(within(status).getByRole("button", { name: "Compact" })).toBeEnabled();
  });

  it("offers nothing without the compact command, for an engine without a prompt cache, or for an empty thread", async () => {
    vi.mocked(api.commands).mockResolvedValue([]);
    const first = render(offer());
    await waitFor(() => expect(api.threadUsage).toHaveBeenCalled());
    expect(screen.queryByRole("status")).toBeNull();
    first.unmount();

    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    const other = render(offer({ engine: "codex" }));
    expect(screen.queryByRole("status")).toBeNull();
    other.unmount();

    render(offer({ items: [] }));
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("offers nothing when the engine reports a longer prompt-cache lifetime", async () => {
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    const read = vi.mocked(api.threadUsage).mockResolvedValue({
      raw: { cache_creation: { ephemeral_1h_input_tokens: 10 } },
    });
    render(offer({ items: oldItem(10) }));
    await waitFor(() => expect(read).toHaveBeenCalled());
    await act(async () => undefined);
    expect(screen.queryByRole("status")).toBeNull();
  });
});

describe("StopNotice", () => {
  it("waits the full force-stop delay and starts it again when the run changes", () => {
    vi.useFakeTimers();
    const view = render(<StopNotice threadId="t" runId="r1" />);
    act(() => vi.advanceTimersByTime(FORCE_STOP_AFTER_MS - 1));
    expect(screen.queryByRole("status")).toBeNull();
    view.rerender(<StopNotice threadId="t" runId="r2" />);
    act(() => vi.advanceTimersByTime(FORCE_STOP_AFTER_MS - 1));
    expect(screen.queryByRole("status")).toBeNull();
    act(() => vi.advanceTimersByTime(1));
    expect(screen.getByRole("status")).toHaveTextContent("Not responding. Force stop kills processes.");
  });

  it("reports a failed force stop and leaves Force stop enabled", async () => {
    vi.useFakeTimers();
    render(<StopNotice threadId="t" runId="r1" />);
    act(() => vi.advanceTimersByTime(FORCE_STOP_AFTER_MS));
    vi.useRealTimers();
    const force = vi.spyOn(api, "forceStop").mockRejectedValueOnce(new ApiFailure("unavailable", "The service is offline.", 503));
    fireEvent.click(screen.getByRole("button", { name: "Force stop" }));
    expect(await screen.findByText("Couldn't force stop. The service is offline.")).toBeVisible();
    expect(force).toHaveBeenCalledWith("t");
    expect(screen.getByRole("button", { name: "Force stop" })).toBeEnabled();
  });

  it("dims Force stop while the kill is in flight and refreshes the thread when it succeeds", async () => {
    vi.useFakeTimers();
    render(<StopNotice threadId="t" runId="r1" />);
    act(() => vi.advanceTimersByTime(FORCE_STOP_AFTER_MS));
    vi.useRealTimers();
    const killed = deferred<unknown>();
    const force = vi.spyOn(api, "forceStop").mockReturnValueOnce(killed.promise);
    const button = screen.getByRole("button", { name: "Force stop" });
    fireEvent.click(button);
    expect(button).toBeDisabled();
    expect(button).toHaveTextContent("Force stopping...");
    await act(async () => killed.resolve(undefined));
    await waitFor(() => expect(api.thread).toHaveBeenCalledWith("t"));
    expect(force).toHaveBeenCalledWith("t");
  });
});

describe("StashDrawer", () => {
  it("restores, deletes and closes the prompts it lists", async () => {
    const user = userEvent.setup();
    const entries: StashedPrompt[] = [
      { id: "a", text: "first prompt", at: "" },
      { id: "b", text: "second prompt", at: "" },
    ];
    const onRestore = vi.fn();
    const onDelete = vi.fn();
    const onClose = vi.fn();
    render(<StashDrawer entries={entries} onRestore={onRestore} onDelete={onDelete} onClose={onClose} />);
    const panel = screen.getByRole("region", { name: "Stashed prompts" });
    expect(within(panel).getByText("first prompt")).toBeVisible();
    await user.click(within(panel).getByRole("button", { name: "first prompt" }));
    expect(onRestore).toHaveBeenCalledWith("a");
    await user.click(within(panel).getAllByRole("button", { name: "Delete stash" })[1]!);
    expect(onDelete).toHaveBeenCalledWith("b");
    await user.click(within(panel).getByRole("button", { name: "Close stash" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});

describe("InlineLimits", () => {
  it("says no limits were reported and closes", async () => {
    vi.spyOn(api, "threadLimits").mockResolvedValue(limits([]));
    const onClose = vi.fn();
    render(<InlineLimits threadId="limits-empty" onClose={onClose} />);
    expect(await screen.findByText("No limits reported.")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Close usage limits" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("draws a reset beside its window and reads Checking before the first answer", async () => {
    const read = deferred<EngineLimits>();
    vi.spyOn(api, "threadLimits").mockReturnValueOnce(read.promise);
    const view = render(<InlineLimits threadId="limits-loading" onClose={() => undefined} />);
    expect(screen.getByText("Checking limits...")).toBeVisible();
    await act(async () => read.resolve(limits([{ id: "primary", label: "5h", used_percent: 37, window_minutes: null, resets_at: new Date(Date.now() - 3_600_000).toISOString() }])));
    expect(await screen.findByText(/5h: 37% used, resets /)).toBeVisible();
    view.unmount();
  });

  it("says it could not read limits when there is no earlier answer", async () => {
    vi.spyOn(api, "threadLimits").mockRejectedValue(new ApiFailure("offline", "The service is offline.", 503));
    render(<InlineLimits threadId="limits-error" onClose={() => undefined} />);
    expect(await screen.findByText("Couldn't read limits. The service is offline.")).toBeVisible();
  });
});
