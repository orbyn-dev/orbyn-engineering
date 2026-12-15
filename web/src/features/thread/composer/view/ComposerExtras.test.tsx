import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineLimits, JsonValue, Run, Thread } from "../../../../api/types";
import { ApiFailure } from "../../../../api/client";
import { emptyLog } from "../../../../product/timeline/projection";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import type { StashedPrompt } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../api";
import {
  CompactOffer,
  ContextMeter,
  FORCE_STOP_AFTER_MS,
  InlineLimits,
  StashDrawer,
  StopNotice,
  usageShare,
} from "./ComposerExtras";

const thread: Thread = {
  id: "t",
  project_id: "p",
  title: "Thread",
  engine: "claude",
  model: null,
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
  scratch: false,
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

beforeEach(() => {
  useWorkspace.setState({ threads: { t: thread } });
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  vi.spyOn(api, "commands").mockResolvedValue([]);
  vi.spyOn(api, "threadUsage").mockResolvedValue(null);
  vi.spyOn(api, "thread").mockResolvedValue(thread);
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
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
    expect(usageShare({ total_tokens: 500, context_window: 2000 })).toEqual({ used: 500, window: 2000 });
  });
});

describe("ContextMeter", () => {
  it("draws nothing without a usable usage report", () => {
    const { container } = render(<ContextMeter threadId="t" disabled={false} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("names the share, rounds token counts and clamps a report over the window at 100%", async () => {
    setUsage({ total_tokens: 1500, context_window: 20000 });
    render(<ContextMeter threadId="t" disabled={false} />);
    const meter = await screen.findByRole("img", { name: "Context 7.5% used, 1.5k of 20k tokens" });
    expect(meter).toHaveAttribute("title", "Context 7.5% used, 1.5k of 20k tokens");
    expect(within(meter).getByText("7.5%")).toBeVisible();
    expect(within(meter).getByText("7.5%")).toHaveAttribute("aria-hidden");

    act(() => setUsage({ total_tokens: 25000, context_window: 20000 }));
    expect(await screen.findByRole("img", { name: "Context 100% used, 25k of 20k tokens" })).toBeVisible();
  });

  it("offers Compact only when the engine lists it, and reports a refused compact", async () => {
    setUsage({ total_tokens: 1000, context_window: 10000 });
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    const start = vi.spyOn(api, "startRun").mockRejectedValueOnce(new ApiFailure("busy", "Stop the run first.", 409));
    render(<ContextMeter threadId="t" disabled={false} />);
    const meter = await screen.findByRole("button", { name: /Compact the conversation/ });
    await userEvent.click(meter);
    expect(start).toHaveBeenCalledWith("t", "/compact");
    const refused = await screen.findByRole("button", { name: "Couldn't compact. Stop the run first." });
    expect(refused).toBeEnabled();
  });

  it("compacts on press, is disabled while the thread is busy, and asks for the thread after a success", async () => {
    setUsage({ total_tokens: 1000, context_window: 10000 });
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    const start = vi.spyOn(api, "startRun").mockResolvedValue({} as Run);
    render(<ContextMeter threadId="t" disabled={false} />);
    const meter = await screen.findByRole("button", { name: /Compact the conversation/ });
    await userEvent.click(meter);
    expect(start).toHaveBeenCalledWith("t", "/compact");
    await waitFor(() => expect(api.thread).toHaveBeenCalledWith("t"));

    const busy = render(<ContextMeter threadId="t" disabled />);
    expect(await within(busy.container).findByRole("button", { name: /Compact the conversation/ })).toBeDisabled();
  });

  it("guards against duplicate clicks while compacting is in flight and disables with Compacting conversation…", async () => {
    setUsage({ total_tokens: 9000, context_window: 10000 });
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    const inFlight = deferred<Run>();
    const start = vi.spyOn(api, "startRun").mockReturnValue(inFlight.promise);
    render(<ContextMeter threadId="t" disabled={false} />);
    const meter = await screen.findByRole("button", { name: /Compact the conversation/ });
    await userEvent.dblClick(meter);
    expect(start).toHaveBeenCalledTimes(1);
    expect(meter).toBeDisabled();
    expect(meter).toHaveAttribute("aria-busy", "true");
    expect(meter).toHaveAttribute("aria-label", "Compacting conversation…");
    expect(meter).toHaveAttribute("title", "Compacting conversation…");

    await act(async () => inFlight.resolve({} as Run));
    await waitFor(() => expect(meter).toBeEnabled());
    expect(meter).toHaveAccessibleName(/Compact the conversation/);
  });

  it("disables and shows Compacting conversation… while the thread is actively compacting", async () => {
    useWorkspace.setState({
      threads: { t: { ...thread, active_run: { id: "r-cmp", thread_id: "t", state: "running" } as never } },
    });
    useThreadLogs.setState({
      logs: { t: { ...emptyLog, usage: { total_tokens: 9000, context_window: 10000 } } },
      prompts: { t: [{ runId: "r-cmp", text: "/compact" }] },
    });
    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    render(<ContextMeter threadId="t" disabled={false} />);
    const meter = await screen.findByRole("button", { name: "Compacting conversation…" });
    expect(meter).toBeDisabled();
    expect(meter).toHaveAttribute("title", "Compacting conversation…");
  });

  it("ignores stale compact failures after switching threads", async () => {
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
    const meter = await screen.findByRole("button", { name: /Compact the conversation/ });
    await userEvent.click(meter);
    view.rerender(<ContextMeter threadId="t2" disabled={false} />);
    const meter2 = await screen.findByRole("button", { name: /Compact the conversation/ });
    expect(meter2).toBeEnabled();
    await act(async () => rejectRun(new ApiFailure("busy", "Stale failure.", 409)));
    expect(meter2).toHaveAccessibleName(/Compact the conversation/);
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
