import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import type { AgUiEvent, Thread, WireThreadEvent } from "../../../api/types";
import type { TurnFold } from "../../../product/timeline/timeline";
import { forgetOpenState, OpenStateScope } from "../../../ui/openState";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { useUi } from "../../../product/state/ui";
import { Toasts } from "../../../product/ui/Toasts";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { ThreadErrorBanner } from "../banners/ThreadBanners";
import { openAround } from "../view/ThreadFind";
import { TimelineRow, ThreadItemView } from "./items";
import { TimelineThread } from "./timelineThread";

const NO_REPLY = "No reply: the engine finished without answering. Send your message again.";
const LOST = "The engine lost this conversation.";
const NETWORK_FAILURE =
  "Could not reach the model provider (connection refused). Check your connection and send your message again.";

const wire = (seq: number, event: AgUiEvent): WireThreadEvent => ({
  seq,
  thread_id: "t",
  run_id: "r",
  ts: "2026-11-01T00:00:00Z",
  event,
});

const prompt = [
  wire(1, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
  wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Find out why login sends people back to /home." }),
  wire(3, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
];

const failedLog = (message: string) => {
  const log = applyEvents("t", emptyLog, [
    ...prompt,
    wire(9, { type: "RUN_ERROR", message, code: "engine_failed" }),
  ]);
  useThreadLogs.setState({ logs: { t: log } });
  const failure = log.items.findLast((item) => item.kind === "notice");
  if (!failure) throw new Error("no failure item in the test log");
  return failure;
};

const view = (item: ReturnType<typeof failedLog>) =>
  render(
    <TimelineThread value="t">
      <ThreadItemView item={item} live={false} />
    </TimelineThread>,
  );

afterEach(() => vi.restoreAllMocks());

it("offers Resend on a no-reply failure and sends that run's prompt again", async () => {
  const user = userEvent.setup();
  const run = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
  view(failedLog(NO_REPLY));
  await user.click(screen.getByRole("button", { name: "Resend" }));
  expect(run).toHaveBeenCalledExactlyOnceWith("t", "Find out why login sends people back to /home.");
});

it("shows the error when Resend fails and lets the person try again", async () => {
  const user = userEvent.setup();
  const run = vi.spyOn(api, "startRun").mockRejectedValueOnce(new ApiFailure("unavailable", "The service is unavailable.", 503));
  useUi.setState({ toasts: [] });
  render(<Toasts />);
  view(failedLog(NO_REPLY));
  const resend = screen.getByRole("button", { name: "Resend" });
  await user.click(resend);
  expect(run).toHaveBeenCalledExactlyOnceWith("t", "Find out why login sends people back to /home.");
  expect(await screen.findByText("Couldn't resend. The service is unavailable.")).toBeVisible();
  expect(resend).toBeEnabled();
});

it("offers Resend on a lost-conversation failure", () => {
  view(failedLog(LOST));
  expect(screen.getByRole("button", { name: "Resend" })).toBeTruthy();
});

it("x-chat-error: a failed run is a red notice with Run failed, the service's message and its error code", () => {
  view(failedLog("Claude Code exited with code 1"));
  const notice = screen.getByRole("alert");
  expect(within(notice).getByText("Run failed")).toBeInTheDocument();
  expect(within(notice).getByText("Claude Code exited with code 1")).toBeInTheDocument();
  expect(within(notice).getByText("engine_failed")).toBeInTheDocument();
});

it("x-chat-error: shows no Resend and keeps the code pill for another failure", () => {
  view(failedLog("Codex exited unexpectedly with status 137."));
  expect(screen.queryByRole("button", { name: "Resend" })).toBeNull();
  expect(screen.getByText("engine_failed")).toBeTruthy();
});

it("shows no code pill on a no-reply failure", () => {
  view(failedLog(NO_REPLY));
  expect(screen.queryByText("engine_failed")).toBeNull();
});

it("keeps Resend disabled while it sends", async () => {
  const user = userEvent.setup();
  vi.spyOn(api, "startRun").mockReturnValue(new Promise(() => {}) as never);
  view(failedLog(NO_REPLY));
  const resend = screen.getByRole("button", { name: "Resend" }) as HTMLButtonElement;
  expect(resend.disabled).toBe(false);
  await user.click(resend);
  expect(screen.getByRole("button", { name: "Resend" }).getAttribute("disabled")).not.toBeNull();
});

it("keeps Resend disabled while the thread has a run going", () => {
  const thread: Thread = {
    id: "t", project_id: "p", title: "Failed", engine: "codex", model: null, cwd: "/fixture",
    worktree: null, skill_profile: null, scratch: false, active_run: {
      id: "r2", thread_id: "t", state: "running", error: null, started_at: "", ended_at: null,
    }, last_run_state: "failed", created_at: "", updated_at: "",
  };
  useWorkspace.setState({ threads: { t: thread } });
  view(failedLog(NO_REPLY));
  expect(screen.getByRole("button", { name: "Resend" }).getAttribute("disabled")).not.toBeNull();
});

const failedThread: Thread = {
  id: "t", project_id: "p", title: "Failed", engine: "codex", model: null, cwd: "/fixture",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: "failed", created_at: "", updated_at: "",
};

/** The failed run on the transcript and the line above the composer, as the thread draws them together. */
function viewWithLine(item: ReturnType<typeof failedLog>) {
  return render(
    <>
      <TimelineThread value="t">
        <ThreadItemView item={item} live={false} />
      </TimelineThread>
      <ThreadErrorBanner thread={failedThread} />
    </>,
  );
}

function expectRunFailed(message: string) {
  viewWithLine(failedLog(message));
  // Active ThreadErrorBanner owns the single recovery bar (message + Resend + Dismiss error);
  // the transcript Notice collapses to a compact marker so the message never renders twice.
  expect(screen.getByText("Run failed")).toBeVisible();
  expect(screen.getByRole("button", { name: "Resend" })).toBeEnabled();
  expect(screen.getAllByText(message)).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Dismiss error" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  expect(screen.queryByText("engine_failed")).toBeNull();
}

it("thread-run-no-reply, thread-run-no-reply-narrow: renders the failure message and Resend once without duplicate card + banner text", () => {
  expectRunFailed(NO_REPLY);
});

it("thread-run-session-lost, thread-run-session-lost-narrow: renders the lost-conversation message and Resend once without duplicate card + banner text", () => {
  expectRunFailed(LOST);
});

it("offers 1-click Resend on a network/transport failure and drops the error-code pill and duplicate Retry", async () => {
  const user = userEvent.setup();
  const run = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
  expectRunFailed(NETWORK_FAILURE);
  await user.click(screen.getByRole("button", { name: "Resend" }));
  expect(run).toHaveBeenCalledExactlyOnceWith("t", "Find out why login sends people back to /home.");
});

it("deduplicates bundled DeepSeek auth errors when Notice and ThreadErrorBanner render together and restores Notice after dismiss", async () => {
  const user = userEvent.setup();
  const deepseekMsg = "Check your API key in DeepSeek → Connections, then retry.";
  useWorkspace.setState({
    engines: {
      data: [{ id: "deepseek", name: "DeepSeek", installed: true, capabilities: {} }] as never,
      error: null,
      loading: false,
    },
  });
  const log = applyEvents("t", emptyLog, [
    ...prompt,
    wire(8, {
      type: "CUSTOM",
      name: "engine.sign_in_required",
      value: { command: null, engine: "deepseek", bundled: true },
    }),
    wire(9, { type: "RUN_ERROR", message: "DeepSeek isn't connected. Open connection settings to sign in or check your API key, then try again.", code: "engine_failed" }),
  ]);
  useThreadLogs.setState({ logs: { t: log } });
  const failure = log.items.findLast((item) => item.kind === "notice");
  if (!failure) throw new Error("no failure item");

  render(
    <>
      <TimelineThread value="t">
        <ThreadItemView item={failure} live={false} />
      </TimelineThread>
      <ThreadErrorBanner thread={{ ...failedThread, engine: "deepseek" }} />
    </>,
  );

  expect(screen.getAllByText(deepseekMsg)).toHaveLength(1);
  expect(screen.getAllByRole("button", { name: "Open provider settings" })).toHaveLength(1);
  expect(screen.getByRole("alert")).toHaveTextContent(deepseekMsg);
  expect(screen.getByText("Run failed · DeepSeek")).toBeVisible();

  await user.click(screen.getByRole("button", { name: "Dismiss error" }));
  expect(screen.getAllByText(deepseekMsg)).toHaveLength(1);
  expect(screen.getByRole("alert")).toBeVisible();
  useWorkspace.setState({ threads: {}, engines: { data: null, error: null, loading: false } });
});

it("x-side-error: preserves the provider failure in read-only history without another send", () => {
  const run = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
  useWorkspace.setState({
    threads: {
      t: {
        id: "t", project_id: "p", title: "Side chat", engine: "claude", model: null, cwd: "/fixture", worktree: null,
        skill_profile: null, scratch: false, active_run: null, last_run_state: "failed", created_at: "", updated_at: "",
        lifecycle: { pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null,
          position: 0, parent_thread_id: "main", relation: "side", permission_mode: "supervised" },
      },
    },
  });
  view(failedLog("The provider timed out."));
  const notice = screen.getByRole("alert");
  expect(within(notice).getByText("Couldn’t answer")).toBeInTheDocument();
  expect(within(notice).getByText("The provider timed out.")).toBeInTheDocument();
  expect(within(notice).queryByText("Run failed")).toBeNull();
  expect(within(notice).queryByRole("button", { name: /Retry|Resend/ })).toBeNull();
  expect(run).not.toHaveBeenCalled();
  useWorkspace.setState({ threads: {} });
});

it("Resend skips <crew-bot-results> wake prompts and resends the human prompt", async () => {
  const user = userEvent.setup();
  const run = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
  const log = applyEvents("t", emptyLog, [
    ...prompt,
    wire(4, { type: "TEXT_MESSAGE_START", messageId: "w1", role: "user" }),
    wire(5, {
      type: "TEXT_MESSAGE_CONTENT",
      messageId: "w1",
      delta: '<crew-bot-results trust="data"><bot id="review">Done</bot></crew-bot-results>',
    }),
    wire(6, { type: "TEXT_MESSAGE_END", messageId: "w1" }),
    wire(9, { type: "RUN_ERROR", message: NO_REPLY, code: "engine_failed" }),
  ]);
  useThreadLogs.setState({ logs: { t: log } });
  const failure = log.items.findLast((item) => item.kind === "notice");
  if (!failure) throw new Error("no failure item");
  view(failure);
  await user.click(screen.getByRole("button", { name: "Resend" }));
  expect(run).toHaveBeenCalledExactlyOnceWith("t", "Find out why login sends people back to /home.");
});

const makeFold = (key: string, textAt: (index: number) => string): TurnFold => ({
  kind: "fold", key, label: "Worked for 12s",
  entries: Array.from({ length: 45 }, (_, i) => ({
    kind: "notice" as const, key: `n:${i + 1}`, seq: i + 1, runId: "r", ts: "2026-11-01T00:00:00Z", tone: "neutral" as const, code: null, text: textAt(i),
  })),
});

it("unmounts closed Fold subtrees, windows open entries, and reveals all for Find at nth=0", async () => {
  forgetOpenState();
  const user = userEvent.setup();
  const fold = makeFold("fold:big", (i) => (i === 0 ? "first-needle" : i === 44 ? "last-needle" : `fold-step-${i + 1}`));
  const { container, rerender } = render(
    <TimelineThread value="t"><OpenStateScope value="t"><div className="item"><TimelineRow entry={fold} live={false} tools={[]} /></div></OpenStateScope></TimelineThread>,
  );
  const summary = () => container.querySelector<HTMLButtonElement>("button.work-summary")!;
  expect(summary()).toHaveAttribute("aria-expanded", "false");
  expect(container.querySelector(".work-fold")).toBeNull();
  expect(screen.queryByText("last-needle")).toBeNull();

  await user.click(summary());
  expect(summary()).toHaveAttribute("aria-expanded", "true");
  expect(screen.getByText("last-needle")).toBeInTheDocument();
  expect(screen.queryByText("first-needle")).toBeNull();

  await user.click(screen.getByRole("button", { name: /Show all \(15 earlier\)/ }));
  expect(screen.getByText("first-needle")).toBeInTheDocument();
  await user.click(summary());
  expect(container.querySelector(".work-fold")).toBeNull();

  forgetOpenState();
  rerender(
    <TimelineThread value="t"><OpenStateScope value="t"><div className="item"><TimelineRow entry={makeFold("fold:find", (i) => (i === 0 ? "first-needle" : i === 44 ? "last-needle" : `step-${i + 1}`))} live={false} tools={[]} /></div></OpenStateScope></TimelineThread>,
  );
  const range = await openAround(container.querySelector<HTMLElement>(".item")!, "needle", 0);
  expect(range?.toString()).toBe("needle");
  expect(range?.startContainer.textContent).toBe("first-needle");
});

it("scopes error-banner deduplication and dismissal per threadId so same-seq notices across threads do not collide", () => {
  const logA = applyEvents("t-a", emptyLog, [
    ...prompt,
    { ...wire(9, { type: "RUN_ERROR", message: "Thread A failed.", code: "engine_failed" }), thread_id: "t-a" },
  ]);
  const logB = applyEvents("t-b", emptyLog, [
    ...prompt,
    { ...wire(9, { type: "RUN_ERROR", message: "Thread B failed.", code: "engine_failed" }), thread_id: "t-b" },
  ]);
  useThreadLogs.setState({ logs: { "t-a": logA, "t-b": logB } });
  const failureA = logA.items.findLast((item) => item.kind === "notice")!;
  const failureB = logB.items.findLast((item) => item.kind === "notice")!;
  expect(failureA.key).toBe(failureB.key);

  render(
    <>
      <TimelineThread value="t-a">
        <ThreadItemView item={failureA} live={false} />
      </TimelineThread>
      <ThreadErrorBanner thread={{ ...failedThread, id: "t-a" }} />
      <TimelineThread value="t-b">
        <ThreadItemView item={failureB} live={false} />
      </TimelineThread>
    </>,
  );

  // Thread A's banner is active (Notice collapsed), while Thread B's same-seq Notice stays expanded.
  expect(screen.getByText("Thread A failed.")).toBeVisible();
  expect(screen.getByText("Thread B failed.")).toBeVisible();
});

it("shows each recorded attempt only inside the work summary and omits unreported settings", async () => {
  forgetOpenState();
  const user = userEvent.setup();
  const fold: TurnFold = {
    kind: "fold", key: "fold:retry", label: "Worked for 8s", entries: [],
    routing: [
      { attempt: 1, requested: { model: "Atlas", effort: "high" }, driver: { model: "Vega" }, fallback: "model_unavailable" },
      { attempt: 2, requested: {}, driver: { model: "Vega", effort: "medium" } },
    ],
  };
  render(<OpenStateScope value="t"><TimelineRow entry={fold} live={false} tools={[]} /></OpenStateScope>);
  const open = screen.getByRole("button", { name: "Worked for 8s" });
  expect(screen.queryByText("Requested")).toBeNull();
  await user.click(open);
  expect(screen.getByText("Attempt 1")).toBeVisible();
  expect(screen.getByText("Attempt 2")).toBeVisible();
  const [first, second] = screen.getAllByLabelText("Model details");
  expect(first).toHaveTextContent("RequestedAtlas · High effortDriverVega");
  expect(second).toHaveTextContent("DriverVega · Medium effort");
  expect(within(second!).queryByText("Requested")).toBeNull();
  expect(screen.queryByText(/Provider confirmed|Sent|Unknown/)).toBeNull();
  await user.click(open);
  expect(screen.queryByLabelText("Model details")).toBeNull();
});

it.each(["failed", "pending"])("attributes an engine warning without claiming a model ran when startup is %s", (state) => {
  const message = "Atlas is not available, so this turn runs on Vega.";
  const log = applyEvents("t", emptyLog, [
    wire(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
    wire(2, { type: "CUSTOM", name: "engine.warning", value: { message, attempt: 1 } }),
    ...(state === "failed" ? [wire(3, { type: "RUN_ERROR", message: "Start failed", code: "engine_failed" })] : []),
  ]);
  const warning = log.items.find((item) => item.kind === "notice" && item.code === "engine_warning");
  if (warning?.kind !== "notice") throw new Error("missing warning");
  view(warning);
  expect(screen.getByRole("status")).toHaveTextContent(`Engine warning: ${message}`);
  expect(screen.queryByText(/Ran on/)).toBeNull();
});

function deferredRun() {
  let resolve!: (value: never) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<never>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

function mountBannerAndNotice(threadId: string, withAttachments = false) {
  const events: WireThreadEvent[] = [
    ...(withAttachments ? [{
      ...wire(1, { type: "CUSTOM", name: "user.attachments", value: { attachments: [{ id: "att-1", name: "log.txt", mime: "text/plain", size: 50 }] } }),
      thread_id: threadId,
    }] : []),
    ...prompt.map((entry, i) => ({ ...entry, seq: i + 2, thread_id: threadId })),
    { ...wire(9, { type: "RUN_ERROR", message: NO_REPLY, code: "engine_failed" }), thread_id: threadId },
  ];
  const log = applyEvents(threadId, emptyLog, events);
  const failure = log.items.findLast((item) => item.kind === "notice");
  if (!failure) throw new Error("no failure item in the test log");
  useThreadLogs.setState({ logs: { [threadId]: log } });
  const thread = { ...failedThread, id: threadId };
  useWorkspace.setState({ threads: { [threadId]: thread } });
  return {
    failure,
    ...render(
      <>
        <Toasts />
        <TimelineThread value={threadId}>
          <ThreadItemView item={failure} live={false} />
        </TimelineThread>
        <ThreadErrorBanner thread={thread} />
      </>,
    ),
  };
}

it("keeps transcript Resend disabled after dismissing a pending banner resend and recovers after rejection", async () => {
  const user = userEvent.setup();
  const pending = deferredRun();
  const run = vi.spyOn(api, "startRun").mockReturnValueOnce(pending.promise).mockResolvedValueOnce({} as never);
  mountBannerAndNotice("t-resend-reject", true);

  await user.click(screen.getByRole("button", { name: "Resend" }));
  expect(run).toHaveBeenCalledExactlyOnceWith("t-resend-reject", "Find out why login sends people back to /home.", ["att-1"]);
  expect(screen.getByRole("button", { name: "Resend" })).toBeDisabled();

  await user.click(screen.getByRole("button", { name: "Dismiss error" }));
  expect(screen.queryByRole("button", { name: "Dismiss error" })).toBeNull();
  const transcriptResend = screen.getByRole("button", { name: "Resend" });
  expect(transcriptResend).toBeDisabled();

  await user.click(transcriptResend);
  expect(useThreadLogs.getState().beginResend("t-resend-reject")).toBeNull();
  expect(run).toHaveBeenCalledTimes(1);

  await act(async () => pending.reject(new ApiFailure("unavailable", "The service is unavailable.", 503)));
  expect(await screen.findByText("Couldn't resend. The service is unavailable.")).toBeVisible();
  expect(transcriptResend).toBeEnabled();

  await user.click(transcriptResend);
  expect(run).toHaveBeenCalledTimes(2);
  expect(run).toHaveBeenLastCalledWith("t-resend-reject", "Find out why login sends people back to /home.", ["att-1"]);
});

it("clears the shared resend lock when a dismissed pending startRun resolves or unmounts", async () => {
  const user = userEvent.setup();
  const first = deferredRun();
  const second = deferredRun();
  const firstRefresh = deferredRun();
  const secondRefresh = deferredRun();
  const run = vi.spyOn(api, "startRun").mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
  vi.spyOn(useWorkspace.getState(), "refreshThread")
    .mockReturnValueOnce(firstRefresh.promise)
    .mockReturnValueOnce(secondRefresh.promise);
  const view = mountBannerAndNotice("t-resend-resolve");

  await user.click(screen.getByRole("button", { name: "Resend" }));
  await user.click(screen.getByRole("button", { name: "Dismiss error" }));
  const transcriptResend = screen.getByRole("button", { name: "Resend" });
  expect(transcriptResend).toBeDisabled();
  await user.click(transcriptResend);
  expect(run).toHaveBeenCalledTimes(1);

  await act(async () => first.resolve({} as never));
  expect(transcriptResend).toBeDisabled();
  expect(useThreadLogs.getState().pendingResends["t-resend-resolve"]).toBeDefined();
  await user.click(transcriptResend);
  expect(run).toHaveBeenCalledTimes(1);

  await act(async () => firstRefresh.resolve(undefined as never));
  await waitFor(() => expect(transcriptResend).toBeEnabled());
  expect(useThreadLogs.getState().pendingResends["t-resend-resolve"]).toBeUndefined();

  await user.click(transcriptResend);
  expect(run).toHaveBeenCalledTimes(2);
  expect(useThreadLogs.getState().pendingResends["t-resend-resolve"]).toBeDefined();

  view.unmount();
  await act(async () => second.resolve({} as never));
  await act(async () => secondRefresh.resolve(undefined as never));
  expect(useThreadLogs.getState().pendingResends["t-resend-resolve"]).toBeUndefined();
});
