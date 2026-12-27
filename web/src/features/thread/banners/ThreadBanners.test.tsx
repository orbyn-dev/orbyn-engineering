import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import { useUi } from "../../../product/state/ui";
import type { AgUiEvent, JsonValue, Run, Thread, WireThreadEvent } from "../../../api/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { useConnection } from "../../../product/state/connection";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import * as crewFeature from "../../crew";
import { clearInitialThreadModes } from "../crew/useComposerCrew";
import { ContextFullBanner, isContextNearlyFull, LimitBanner, ThreadErrorBanner } from "./ThreadBanners";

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

const failedLog = (message: string) =>
  useThreadLogs.setState({
    logs: {
      t: applyEvents("t", emptyLog, [
        ...prompt,
        wire(9, { type: "RUN_ERROR", message, code: "engine_failed" }),
      ]),
    },
  });

const reset = "2100-01-01T00:00:00Z";
const thread: Thread = { id: "t", project_id: "p", title: "Limited", engine: "codex", model: null,
  cwd: "/fixture", worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: "failed", created_at: "", updated_at: "",
  lifecycle: { pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null,
    position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised",
    limit: { message: "Usage limit reached", stopped_at: "2026-11-01T00:00:00Z", resets_at: reset, resume_at: null } } };
afterEach(() => {
  vi.restoreAllMocks();
  useUi.setState({ toasts: [] });
  useConnection.setState({ crewPreview: false });
  clearInitialThreadModes();
});

it("schedules and cancels auto-resume through the existing thread patch", async () => {
  const user = userEvent.setup(); const patch = vi.spyOn(api, "patchThread").mockResolvedValue(thread);
  const view = render(<LimitBanner thread={thread} />);
  await user.click(screen.getByRole("button", { name: "Resume at reset" }));
  expect(patch).toHaveBeenCalledExactlyOnceWith("t", { resume_at_reset: true });
  view.rerender(<LimitBanner thread={{ ...thread, lifecycle: { ...thread.lifecycle!, limit: { ...thread.lifecycle!.limit!, resume_at: reset } } }} />);
  await user.click(screen.getByRole("button", { name: "Cancel auto-resume" }));
  expect(patch).toHaveBeenLastCalledWith("t", { resume_at_reset: false });
});

it("offers Wake now for a matching reset snooze without starting a run", async () => {
  const user = userEvent.setup(); const patch = vi.spyOn(api, "patchThread").mockResolvedValue(thread);
  const run = vi.spyOn(api, "startRun");
  render(<LimitBanner thread={{ ...thread, lifecycle: { ...thread.lifecycle!, snoozed_until: "2100-01-01T01:00:00+01:00" } }} />);
  expect(screen.queryByRole("button", { name: "Snooze until reset" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Wake now" }));
  await waitFor(() => expect(patch).toHaveBeenCalledExactlyOnceWith("t", { wake: true }));
  expect(run).not.toHaveBeenCalled();
});

it("keeps the reset snooze action for a thread not snoozed until that instant", async () => {
  const user = userEvent.setup(); const patch = vi.spyOn(api, "patchThread").mockResolvedValue(thread);
  render(<LimitBanner thread={thread} />);
  await user.click(screen.getByRole("button", { name: "Snooze until reset" }));
  expect(patch).toHaveBeenCalledExactlyOnceWith("t", { snoozed_until: reset });
});

it("sends one write for a limit action however fast it is pressed, keeps focus on it and takes the next press after the answer", async () => {
  const user = userEvent.setup();
  let answer: (value: Thread) => void = () => undefined;
  const patch = vi.spyOn(api, "patchThread").mockImplementation(() => new Promise<Thread>((resolve) => { answer = resolve; }));
  render(<LimitBanner thread={thread} />);
  const schedule = screen.getByRole("button", { name: "Resume at reset" });
  await user.click(schedule);
  await user.click(schedule);
  expect(schedule).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Snooze until reset" }));
  expect(patch).toHaveBeenCalledExactlyOnceWith("t", { resume_at_reset: true });
  expect(schedule).toHaveAttribute("aria-disabled", "true");
  answer(thread);
  await waitFor(() => expect(schedule).not.toHaveAttribute("aria-disabled"));
  await user.click(screen.getByRole("button", { name: "Snooze until reset" }));
  expect(patch).toHaveBeenCalledTimes(2);
  expect(patch).toHaveBeenLastCalledWith("t", { snoozed_until: reset });
});

it("sends Resume once however fast it is pressed, and says why when the service refuses", async () => {
  const user = userEvent.setup();
  let refuse: (failure: ApiFailure) => void = () => undefined;
  const run = vi.spyOn(api, "startRun").mockImplementation(() => new Promise((_, reject) => { refuse = reject; }));
  render(<LimitBanner thread={thread} />);
  const resume = screen.getByRole("button", { name: "Resume" });
  await user.dblClick(resume);
  refuse(new ApiFailure("unavailable", "The service did not answer.", 503));
  await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Couldn't do that. The service did not answer."]));
  expect(run).toHaveBeenCalledTimes(1);
  expect(screen.getByRole("button", { name: "Resume at reset" })).toBeVisible();
});

function limitLines() {
  const banner = screen.getByRole("group", { name: "Limited" });
  const head = banner.querySelector<HTMLElement>(".limit-head");
  const row = banner.querySelector<HTMLElement>(".limit-row");
  if (!head || !row) throw new Error("the limit banner is not drawn in two lines");
  return { banner, head, row };
}

function actionNames(actions: HTMLElement) {
  return within(actions).getAllByRole("button").map((button) => button.textContent);
}

it("x-chat-ratelimit: draws the countdown on the left of line 2 and the actions on its right", () => {
  render(<LimitBanner thread={thread} />);
  const { banner, head, row } = limitLines();
  const wait = row.querySelector<HTMLElement>(".limit-wait");
  const actions = row.querySelector<HTMLElement>(".limit-actions");
  if (!wait || !actions) throw new Error("the waiting banner is missing its countdown or actions");
  expect(banner.children).toHaveLength(2);
  expect(within(head).getByRole("status")).toHaveTextContent("Usage limit reached");
  expect(row.firstElementChild).toBe(wait);
  expect(row.lastElementChild).toBe(actions);
  expect(actionNames(actions)).toEqual(["Resume", "Resume at reset", "Snooze until reset"]);
});

it("keeps just the Resume action beside the reason once the wait is over", () => {
  render(<LimitBanner thread={{ ...thread, lifecycle: { ...thread.lifecycle!, limit: { ...thread.lifecycle!.limit!, resets_at: "2020-01-01T00:00:00Z" } } }} />);
  const { head, row } = limitLines();
  const actions = row.querySelector<HTMLElement>(".limit-actions");
  if (!actions) throw new Error("the limit actions are missing");
  expect(row.querySelector(".limit-wait")).toBeNull();
  expect(row.children).toHaveLength(1);
  expect(row.firstElementChild).toBe(actions);
  expect(actionNames(actions)).toEqual(["Resume"]);
  expect(within(head).getByRole("status")).toHaveTextContent("The wait is over.");
});

it("keeps just the Resume action beside the reason without a reset time", () => {
  render(<LimitBanner thread={{ ...thread, lifecycle: { ...thread.lifecycle!, limit: { ...thread.lifecycle!.limit!, resets_at: null } } }} />);
  const { head, row } = limitLines();
  const actions = row.querySelector<HTMLElement>(".limit-actions");
  if (!actions) throw new Error("the limit actions are missing");
  expect(row.querySelector(".limit-wait")).toBeNull();
  expect(row.children).toHaveLength(1);
  expect(row.firstElementChild).toBe(actions);
  expect(actionNames(actions)).toEqual(["Resume"]);
  expect(within(head).getByRole("status")).not.toHaveTextContent("Resets");
});

const failed: Thread = { ...thread, lifecycle: { ...thread.lifecycle!, limit: undefined } };

describe("ThreadErrorBanner", () => {
  it("never blindly retries a busy session when the failed run ID is missing", () => {
    useThreadLogs.setState({ logs: { t: applyEvents("t", emptyLog, [
      ...prompt,
      { ...wire(9, { type: "RUN_ERROR", message: "Codex session busy: wait", code: "engine_failed" }), run_id: null },
    ]) } });
    render(<ThreadErrorBanner thread={failed} />);
    expect(screen.getByText(/failed run could not be identified/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("offers run-scoped recovery for a busy Codex session without replaying a prompt", async () => {
    let complete: (run: Run) => void = () => undefined;
    const recover = vi.spyOn(api, "recoverSession").mockImplementation(() => new Promise<Run>((resolve) => { complete = resolve; }));
    const start = vi.spyOn(api, "startRun");
    const refresh = vi.spyOn(useWorkspace.getState(), "refreshThread").mockResolvedValue(undefined as never);
    useThreadLogs.setState({ logs: { t: applyEvents("t", emptyLog, [
      { ...wire(9, { type: "RUN_ERROR", message: "Codex session busy: wait", code: "engine_failed" }), run_id: "busy-new" },
    ]) } });
    render(<ThreadErrorBanner thread={failed} />);
    const retry = screen.getByRole("button", { name: "Retry connection" });
    fireEvent.click(retry);
    fireEvent.click(retry);
    expect(recover).toHaveBeenCalledExactlyOnceWith("t", "busy-new", false);
    expect(start).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Continue in new session" })).toBeDisabled();
    await act(async () => complete({} as Run));
    await waitFor(() => expect(refresh).toHaveBeenCalledWith("t"));
    expect(screen.queryByRole("button", { name: "Retry connection" })).toBeNull();
  });

  it("supports legacy writer errors, reports recovery failure, and allows a fresh session", async () => {
    const user = userEvent.setup();
    const recover = vi.spyOn(api, "recoverSession").mockRejectedValueOnce(new ApiFailure("conflict", "Still in use.", 409)).mockResolvedValueOnce({} as Run);
    vi.spyOn(useWorkspace.getState(), "refreshThread").mockResolvedValue(undefined as never);
    useThreadLogs.setState({ logs: { t: applyEvents("t", emptyLog, [
      { ...wire(9, { type: "RUN_ERROR", message: "thread 12345678-1234-4321-8abc-123456789abc already has an active writer", code: "engine_failed" }), run_id: "busy-legacy" },
    ]) } });
    render(<ThreadErrorBanner thread={failed} />);
    await user.click(screen.getByRole("button", { name: "Retry connection" }));
    await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Couldn't recover. Still in use."));
    await user.click(screen.getByRole("button", { name: "Continue in new session" }));
    expect(recover).toHaveBeenLastCalledWith("t", "busy-legacy", true);
  });

  it("cancels only the shown failed run without sending anything", async () => {
    const user = userEvent.setup();
    const recover = vi.spyOn(api, "recoverSession");
    const start = vi.spyOn(api, "startRun");
    useThreadLogs.setState({ logs: { t: applyEvents("t", emptyLog, [
      { ...wire(9, { type: "RUN_ERROR", message: "Codex session busy: wait", code: "engine_failed" }), run_id: "busy-cancel" },
    ]) } });
    render(<ThreadErrorBanner thread={failed} />);
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(recover).not.toHaveBeenCalled();
    expect(start).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Retry connection" })).toBeNull();
  });

  it("keeps recovery actions off a historical record", () => {
    useThreadLogs.setState({ logs: { t: applyEvents("t", emptyLog, [
      { ...wire(9, { type: "RUN_ERROR", message: "Codex session busy: wait", code: "engine_failed" }), run_id: "busy-side" },
    ]) } });
    render(<ThreadErrorBanner thread={{ ...failed, lifecycle: { ...failed.lifecycle!, relation: "side" } }} />);
    expect(screen.getByText("Codex session busy: wait")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Retry connection" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Continue in new session" })).toBeNull();
  });

  it("drops Retry from a no-reply failure; Resend on the failed run replaces it", () => {
    failedLog("No reply: the engine finished without answering. Send your message again.");
    render(<ThreadErrorBanner thread={failed} />);
    expect(screen.getByText("No reply: the engine finished without answering. Send your message again.")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(screen.getByRole("button", { name: "Dismiss error" })).toBeTruthy();
  });

  it("drops Retry from a lost-conversation failure", () => {
    failedLog("The engine lost this conversation.");
    render(<ThreadErrorBanner thread={failed} />);
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
  });

  it("drops Retry from a provider network/transport failure so Resend on the failed run owns it", () => {
    failedLog("Could not reach the model provider (connection refused). Check your connection and send your message again.");
    render(<ThreadErrorBanner thread={failed} />);
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(screen.getByRole("button", { name: "Dismiss error" })).toBeTruthy();
  });

  it("shows Claude host failures as ordinary failures with Retry and no SDK path switch", () => {
    for (const code of ["engine_host_stopped", "engine_unavailable"]) {
      useThreadLogs.setState({
        logs: { t: applyEvents("t", emptyLog, [...prompt, wire(9, { type: "RUN_ERROR", message: "The engine host stopped.", code })]) },
      });
      useWorkspace.setState({ engines: { data: [{ id: "claude", name: "Claude Code", installed: true, capabilities: {} }] as never, error: null, loading: false } });
      const view = render(<ThreadErrorBanner thread={{ ...failed, engine: "claude" }} />);
      expect(screen.getByText("The engine host stopped.")).toBeVisible();
      expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
      expect(screen.queryByRole("button", { name: /Claude \(CLI\)|Claude \(SDK\)|Switch to Claude|Use Claude/ })).toBeNull();
      view.unmount();
    }
  });

  it("x-chat-error: keeps Retry for another failure and sends the prompt again", async () => {
    const user = userEvent.setup();
    const run = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
    failedLog("Codex exited unexpectedly with status 137.");
    render(<ThreadErrorBanner thread={failed} />);
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(run).toHaveBeenCalledExactlyOnceWith("t", "Find out why login sends people back to /home.");
  });

  it("skips <crew-bot-results> wake prompts when finding the retryable user prompt", async () => {
    const user = userEvent.setup();
    const run = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          ...prompt,
          wire(4, { type: "TEXT_MESSAGE_START", messageId: "w1", role: "user" }),
          wire(5, {
            type: "TEXT_MESSAGE_CONTENT",
            messageId: "w1",
            delta: '<crew-bot-results trust="data"><bot id="review">Done</bot></crew-bot-results>',
          }),
          wire(6, { type: "TEXT_MESSAGE_END", messageId: "w1" }),
          wire(9, { type: "RUN_ERROR", message: "OpenCode exited unexpectedly.", code: "engine_failed" }),
        ]),
      },
    });
    render(<ThreadErrorBanner thread={failed} />);
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(run).toHaveBeenCalledExactlyOnceWith("t", "Find out why login sends people back to /home.");
  });

  it("omits Retry when only an internal wake prompt exists with no human message", () => {
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          wire(1, { type: "TEXT_MESSAGE_START", messageId: "w1", role: "user" }),
          wire(2, {
            type: "TEXT_MESSAGE_CONTENT",
            messageId: "w1",
            delta: '<crew-bot-results trust="data"><bot id="build">Done</bot></crew-bot-results>',
          }),
          wire(3, { type: "TEXT_MESSAGE_END", messageId: "w1" }),
          wire(9, { type: "RUN_ERROR", message: "OpenCode exited unexpectedly.", code: "engine_failed" }),
        ]),
      },
    });
    render(<ThreadErrorBanner thread={failed} />);
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
    expect(screen.getByRole("button", { name: "Dismiss error" })).toBeVisible();
  });

  it("drops blind Retry on provider content-filter and policy refusals", () => {
    for (const message of [
      "The agent stopped before finishing (refusal).",
      "The provider refused this request due to content-filter or policy restrictions. Modify your prompt or run /compact to clear earlier context, then try again.",
      "The engine declined to continue this request.",
    ]) {
      useThreadLogs.setState({
        logs: {
          t: applyEvents("t", emptyLog, [
            wire(1, { type: "TEXT_MESSAGE_START", messageId: "g1", role: "user" }),
            wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "g1", delta: "/goal fix all issues" }),
            wire(3, { type: "TEXT_MESSAGE_END", messageId: "g1" }),
            wire(9, { type: "RUN_ERROR", message, code: "engine_failed" }),
          ]),
        },
      });
      const view = render(<ThreadErrorBanner thread={failed} />);
      expect(screen.getByText(message)).toBeVisible();
      expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
      expect(screen.getByRole("button", { name: "Dismiss error" })).toBeVisible();
      view.unmount();
    }
  });

  it("routes Retry through Crew channel rules on a Crew-enabled Team thread", async () => {
    const user = userEvent.setup();
    useConnection.setState({ crewPreview: true });
    crewFeature.useCrewProfiles.setState((state) => ({
      projects: {
        ...state.projects,
        p: {
          ...state.getProjectProfile("p"),
          status: "ready",
          defaultThreadMode: "team",
        },
      },
    }));
    vi.spyOn(crewFeature.useCrewProfiles.getState(), "hydrateProject").mockResolvedValue(undefined as never);
    const channelPost = vi.spyOn(crewFeature, "postThreadChannel").mockResolvedValueOnce({
      thread_id: "t",
      state: "dispatched",
      target: { kind: "direct_bot", bot_id: "build" },
      llm_routing_calls: 0,
      stale_reasons: [],
      delegated_bots: [],
    });
    const startRun = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
    useThreadLogs.setState({
      logs: {
        t: applyEvents("t", emptyLog, [
          wire(1, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
          wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "@build fix the tests" }),
          wire(3, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
          wire(9, { type: "RUN_ERROR", message: "Engine crashed.", code: "engine_failed" }),
        ]),
      },
    });
    render(<ThreadErrorBanner thread={failed} />);
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(channelPost).toHaveBeenCalledTimes(1));
    expect(startRun).not.toHaveBeenCalled();
  });
});

describe("ContextFullBanner (frame banners)", () => {
  const compactCommand = { name: "compact", description: "Compact the conversation", source: "orbyn" };
  const idle: Thread = { ...failed };

  const setUsage = (usage: JsonValue) =>
    useThreadLogs.setState((state) => ({ logs: { ...state.logs, t: { ...emptyLog, usage } } }));

  beforeEach(() => {
    useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
    useWorkspace.setState({ threads: { t: idle } });
    vi.spyOn(api, "commands").mockResolvedValue([compactCommand]);
  });

  it("draws nothing below the nearly-full threshold (frame banners)", async () => {
    setUsage({ total_tokens: 8000, context_window: 10000 });
    const { container } = render(<ContextFullBanner thread={idle} />);
    await waitFor(() => expect(api.commands).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });

  it("says how full the context is and offers Compact now with a single icon (frame banners)", async () => {
    setUsage({ total_tokens: 9200, context_window: 10000 });
    render(<ContextFullBanner thread={idle} />);
    const banner = await screen.findByRole("status");
    expect(banner).toHaveTextContent("Context 92% full.");
    const button = within(banner).getByRole("button", { name: "Compact now" });
    expect(button).toBeVisible();
    expect(button.querySelector("svg")).toBeNull();
    expect(banner.querySelectorAll("svg")).toHaveLength(1);
  });

  it("runs the existing /compact command and refreshes the thread on press (frame banners)", async () => {
    setUsage({ total_tokens: 9500, context_window: 10000 });
    const run = vi.spyOn(api, "startRun").mockResolvedValue({} as Run);
    const refresh = vi.spyOn(useWorkspace.getState(), "refreshThread").mockResolvedValue(undefined as never);
    const user = userEvent.setup();
    render(<ContextFullBanner thread={idle} />);
    await user.click(await screen.findByRole("button", { name: "Compact now" }));
    expect(run).toHaveBeenCalledExactlyOnceWith("t", "/compact");
    await waitFor(() => expect(refresh).toHaveBeenCalledWith("t"));
  });

  it("sends one /compact for a double click, enters Compacting conversation… without a clickable button, then restores when idle (frame banners)", async () => {
    setUsage({ total_tokens: 9500, context_window: 10000 });
    let settle: (value: Run) => void = () => undefined;
    const run = vi.spyOn(api, "startRun").mockImplementation(() => new Promise<Run>((resolve) => { settle = resolve; }));
    vi.spyOn(useWorkspace.getState(), "refreshThread").mockResolvedValue(undefined as never);
    const user = userEvent.setup();
    render(<ContextFullBanner thread={idle} />);
    const button = await screen.findByRole("button", { name: "Compact now" });
    await user.dblClick(button);
    expect(run).toHaveBeenCalledExactlyOnceWith("t", "/compact");
    expect(screen.getByRole("status")).toHaveTextContent("Compacting conversation…");
    expect(screen.queryByRole("button", { name: "Compact now" })).toBeNull();
    settle({} as Run);
    const restored = await screen.findByRole("button", { name: "Compact now" });
    await user.click(restored);
    expect(run).toHaveBeenCalledTimes(2);
  });

  it("stays in progress while a compaction run is active and clears once usage resets", async () => {
    const compactedLog = applyEvents("t", emptyLog, [
      wire(1, { type: "CUSTOM", name: "usage", value: { total_tokens: 9500, context_window: 10000 } }),
    ]);
    useThreadLogs.setState({
      logs: { t: compactedLog },
      prompts: { t: [{ runId: "r-cmp", text: "/compact" }] },
    });
    const compactingThread: Thread = { ...idle, active_run: { id: "r-cmp", thread_id: "t", state: "running" } as never };
    const view = render(<ContextFullBanner thread={compactingThread} />);
    const banner = await screen.findByRole("status");
    expect(banner).toHaveTextContent("Compacting conversation…");
    expect(within(banner).queryByRole("button")).toBeNull();

    const afterLog = applyEvents("t", compactedLog, [
      wire(2, { type: "CUSTOM", name: "context.compacted", value: null }),
    ]);
    act(() => {
      useThreadLogs.setState({ logs: { t: afterLog } });
    });
    view.rerender(<ContextFullBanner thread={idle} />);
    expect(view.container).toBeEmptyDOMElement();
  });

  it("shows inline error with Try again and Dismiss when compact fails (frame banners)", async () => {
    setUsage({ total_tokens: 9500, context_window: 10000 });
    const start = vi.spyOn(api, "startRun")
      .mockRejectedValueOnce(new ApiFailure("busy", "Stop the run first.", 409))
      .mockResolvedValueOnce({} as Run);
    vi.spyOn(useWorkspace.getState(), "refreshThread").mockResolvedValue(undefined as never);
    const user = userEvent.setup();
    const view = render(<ContextFullBanner thread={idle} />);
    await user.click(await screen.findByRole("button", { name: "Compact now" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn't compact. Stop the run first.");
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(start).toHaveBeenCalledTimes(2);

    start.mockRejectedValueOnce(new ApiFailure("busy", "Still busy.", 409));
    await user.click(await screen.findByRole("button", { name: "Compact now" }));
    const secondAlert = await screen.findByRole("alert");
    await user.click(within(secondAlert).getByRole("button", { name: "Dismiss" }));
    expect(view.container).toBeEmptyDOMElement();
  });

  it("stays hidden without the compact command or during an active run (frame banners)", async () => {
    setUsage({ total_tokens: 9500, context_window: 10000 });
    vi.mocked(api.commands).mockResolvedValue([]);
    const first = render(<ContextFullBanner thread={idle} />);
    await waitFor(() => expect(api.commands).toHaveBeenCalled());
    expect(first.container).toBeEmptyDOMElement();
    first.unmount();

    vi.mocked(api.commands).mockResolvedValue([compactCommand]);
    const running: Thread = { ...idle, active_run: { id: "r", thread_id: "t", state: "running" } as never };
    const second = render(<ContextFullBanner thread={running} />);
    expect(second.container).toBeEmptyDOMElement();
  });

  it("gates ContextFullBanner mounting via isContextNearlyFull", () => {
    expect(isContextNearlyFull(undefined, false)).toBe(false);
    expect(isContextNearlyFull({ total_tokens: 8900, context_window: 10000 }, false)).toBe(false);
    expect(isContextNearlyFull({ total_tokens: 9000, context_window: 10000 }, true)).toBe(false);
    expect(isContextNearlyFull({ total_tokens: 9000, context_window: 10000 }, false)).toBe(true);
  });

  it("ignores stale compact rejections after switching threads", async () => {
    let rejectRun: (reason?: unknown) => void = () => undefined;
    vi.spyOn(api, "startRun").mockImplementation(() => new Promise<Run>((_, reject) => { rejectRun = reject; }));
    const t2: Thread = { ...idle, id: "t2" };
    useWorkspace.setState({ threads: { t: idle, t2 } });
    useThreadLogs.setState({
      logs: {
        t: { ...emptyLog, usage: { total_tokens: 9500, context_window: 10000 } },
        t2: { ...emptyLog, usage: { total_tokens: 9500, context_window: 10000 } },
      },
    });
    const user = userEvent.setup();
    const view = render(<ContextFullBanner thread={idle} />);
    await user.click(await screen.findByRole("button", { name: "Compact now" }));
    view.rerender(<ContextFullBanner thread={t2} />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Compact now" })).toBeEnabled());
    await act(async () => rejectRun(new ApiFailure("busy", "Stale error.", 409)));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("status")).toHaveTextContent("Context 95% full.");
  });
});

it("shows one actionable quota reason without raw provider text", () => {
  const limit = { ...thread.lifecycle!.limit!, resets_at: null, message: "Internal error: Free usage limit reached. Connect a provider or subscribe to OpenCode Go to keep going, or switch models." };
  render(<LimitBanner thread={{ ...thread, lifecycle: { ...thread.lifecycle!, limit } }} />);
  expect(screen.getByRole("status")).toHaveTextContent("Free usage limit reached. Switch models or connect a provider.");
  expect(screen.queryByText(/Internal error|OpenCode Go/)).toBeNull();
  expect(screen.getByRole("button", { name: "Resume" })).toBeVisible();
});

it("restores focus to composer when ThreadErrorBanner dismisses", async () => {
  const user = userEvent.setup();
  const failedThread: Thread = { ...thread, id: "t-focus", lifecycle: undefined, active_run: null, last_run_state: "failed" };
  useWorkspace.setState({ threads: { "t-focus": failedThread } });
  useThreadLogs.setState({
    logs: { "t-focus": { ...emptyLog, items: [{ kind: "notice", key: "err-focus", seq: 1, tone: "error", text: "Failed", code: null, ts: "", runId: null }] } },
  });
  render(<div className="thread-main"><ThreadErrorBanner thread={failedThread} /><textarea aria-label="Composer" /></div>);
  const dismissBtn = screen.getByRole("button", { name: "Dismiss error" });
  dismissBtn.focus();
  await user.click(dismissBtn);
  expect(screen.getByLabelText("Composer")).toHaveFocus();
});

it("UX-473: groups Resend and Dismiss inside .thread-error-actions beside the error message", () => {
  const failedThread: Thread = { ...thread, id: "t-noreply", lifecycle: undefined, active_run: null, last_run_state: "failed" };
  useWorkspace.setState({ threads: { "t-noreply": failedThread } });
  useThreadLogs.setState({
    logs: {
      "t-noreply": {
        ...emptyLog,
        items: [
          { kind: "message", key: "m1", seq: 1, role: "user", text: "Hello", ts: "", runId: "r1", done: true },
          { kind: "notice", key: "err-nr", seq: 2, tone: "error", text: "No reply: the engine finished without answering. Send your message again.", code: null, ts: "", runId: "r1" },
        ],
      },
    },
  });
  const { container } = render(<ThreadErrorBanner thread={failedThread} />);
  const actions = container.querySelector(".thread-error-actions");
  expect(actions).not.toBeNull();
  expect(within(actions as HTMLElement).getByRole("button", { name: "Resend" })).toBeVisible();
  expect(within(actions as HTMLElement).getByRole("button", { name: "Dismiss error" })).toBeVisible();
});
