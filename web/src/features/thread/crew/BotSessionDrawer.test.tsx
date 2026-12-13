import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import * as sse from "../../../api/sse";
import type { Thread, WireThreadEvent } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import * as crewFeature from "../../crew";
import { BotSessionPanel } from "./BotSessionPanel";
import type { DelegatedBotSummaryExt } from "./botSessionTypes";
import {
  clearBotTranscriptCacheForTest,
  stripDelegationPreamble,
} from "./useBotSessionTranscript";

const ACTIVE_BOT: DelegatedBotSummaryExt = {
  thread_id: "thread-main",
  bot_id: "builder",
  bot_name: "Builder",
  role: "builder",
  face_shape: "hex",
  face_color: "blue",
  state: "executing",
  status_label: "Building app",
  active_task_id: "task-build-1",
  queue_depth: 1,
};

const QUEUED_BOT: DelegatedBotSummaryExt = {
  ...ACTIVE_BOT,
  state: "queued",
  status_label: "Queued",
  active_task_id: null,
  queue_depth: 2,
};

const DORMANT_BOT: DelegatedBotSummaryExt = {
  ...ACTIVE_BOT,
  state: "dormant",
  status_label: "Idle",
  active_task_id: null,
  queue_depth: 0,
};

function wire(seq: number, event: WireThreadEvent["event"]): WireThreadEvent {
  return {
    seq,
    thread_id: "worker-t-1",
    run_id: "run-1",
    ts: "2026-12-08T10:00:00Z",
    event,
  };
}

describe("Interactive BotSessionPanel", () => {
  afterEach(() => {
    clearBotTranscriptCacheForTest();
    useWorkspace.setState({ receipts: {} });
    vi.restoreAllMocks();
  });

  it("renders compact header actions without duplicate close or scrim, toggles metadata details, and only shows Stop while active", async () => {
    const user = userEvent.setup();
    const onStop = vi.fn();
    const onViewDiff = vi.fn();

    const { container, rerender } = render(
      <BotSessionPanel
        bot={{ ...ACTIVE_BOT, worktree: "wt/builder", context_percent: 55 }}
        threadId="thread-main"
        projectId="proj-1"
        onStop={onStop}
        onViewDiff={onViewDiff}
      />,
    );

    const panel = screen.getByRole("region", { name: "Builder bot session" });
    expect(container.querySelector(".crew-drawer-scrim")).toBeNull();
    expect(within(panel).queryByRole("button", { name: "Close drawer" })).toBeNull();

    const infoBtn = within(panel).getByRole("button", { name: "Toggle session details" });
    expect(infoBtn).toHaveAttribute("aria-expanded", "false");
    expect(within(panel).getByText("Context 55%")).toBeInTheDocument();
    expect(within(panel).queryByRole("progressbar")).toBeNull();

    await user.click(infoBtn);
    expect(infoBtn).toHaveAttribute("aria-expanded", "true");
    expect(within(panel).getByRole("progressbar", { name: "Context usage" })).toHaveAttribute(
      "aria-valuenow",
      "55",
    );

    await user.click(infoBtn);
    expect(infoBtn).toHaveAttribute("aria-expanded", "false");
    expect(within(panel).queryByRole("progressbar")).toBeNull();

    // Stop button is rendered while executing.
    const stopBtn = within(panel).getByRole("button", { name: "Stop bot" });
    await user.click(stopBtn);
    expect(onStop).toHaveBeenCalledWith("builder");

    await user.click(within(panel).getByRole("button", { name: "View diff" }));
    expect(onViewDiff).toHaveBeenCalledTimes(1);

    // Stop button is hidden when bot is queued or dormant.
    rerender(
      <BotSessionPanel
        bot={QUEUED_BOT}
        threadId="thread-main"
        projectId="proj-1"
        onStop={onStop}
      />,
    );
    expect(within(panel).queryByRole("button", { name: "Stop bot" })).toBeNull();

    rerender(
      <BotSessionPanel
        bot={DORMANT_BOT}
        threadId="thread-main"
        projectId="proj-1"
        onStop={onStop}
      />,
    );
    expect(within(panel).queryByRole("button", { name: "Stop bot" })).toBeNull();
  });

  it("shows calm queued/empty states, zero fake percentages, and surfaces last_summary and last_error", () => {
    const { rerender } = render(
      <BotSessionPanel
        bot={QUEUED_BOT}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    const panel = screen.getByRole("region", { name: "Builder bot session" });
    expect(within(panel).getByText("Waiting to start")).toBeInTheDocument();
    expect(within(panel).queryByText("12%")).toBeNull();
    expect(within(panel).queryByText("42%")).toBeNull();
    expect(
      within(panel).getByText("Queued behind 2 tasks — or message Builder directly below."),
    ).toBeInTheDocument();

    rerender(
      <BotSessionPanel
        bot={{ ...QUEUED_BOT, queue_depth: 1 }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );
    expect(
      within(panel).getByText("Queued behind 1 task — or message Builder directly below."),
    ).toBeInTheDocument();

    rerender(
      <BotSessionPanel
        bot={DORMANT_BOT}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );
    expect(
      within(panel).getByText("No messages yet — message Builder directly below."),
    ).toBeInTheDocument();

    rerender(
      <BotSessionPanel
        bot={{
          ...ACTIVE_BOT,
          active_tool_calls: [{ id: "t-1", kind: "read", label: "Read src/app.tsx", running: false }],
          last_summary: "Updated routing handler and verified build.",
          last_error: "Worktree branch conflict on src/app.tsx",
        }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );
    expect(within(panel).getByText("Read src/app.tsx")).toBeInTheDocument();
    expect(within(panel).getByText("Updated routing handler and verified build.")).toBeInTheDocument();
    const alert = within(panel).getByRole("alert");
    expect(alert).toHaveTextContent("Worktree branch conflict on src/app.tsx");
  });

  it("strips internal Crew delegation preamble from user messages and suppresses boilerplate Summary on failure", () => {
    expect(
      stripDelegationPreamble(
        "You are Crew bot **Researcher** (`@research`, role: Researcher) executing delegated task `t-1`.\nExecution depth: 1\n\nTask:\nInspect README",
      ),
    ).toBe("Inspect README");

    let capturedHandlers: sse.StreamHandlers | null = null;
    vi.spyOn(sse, "followThread").mockImplementation((_id, handlers) => {
      capturedHandlers = handlers;
      handlers.onStatus("live");
      return () => undefined;
    });
    vi.spyOn(api, "thread").mockResolvedValueOnce({
      id: "worker-t-1",
      project_id: "proj-1",
      title: "Researcher worker",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    });

    render(
      <BotSessionPanel
        bot={{
          ...ACTIVE_BOT,
          bot_id: "research",
          bot_name: "Researcher",
          role: "researcher",
          worker_thread_id: "worker-t-1",
          last_summary:
            "user: You are Crew bot **Researcher** (`@research`, role: Researcher) executing delegated task\n\nTask:\nInspect README",
          last_error: "Provider session expired",
        }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    act(() => {
      capturedHandlers?.onEvents([
        wire(1, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
        wire(2, {
          type: "TEXT_MESSAGE_CONTENT",
          messageId: "u1",
          delta:
            "You are Crew bot **Researcher** (`@research`, role: Researcher) executing delegated task\nExecution depth: 1\n\nTask:\nInspect README",
        }),
        wire(3, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
      ]);
    });

    const log = screen.getByRole("log", { name: "Researcher session transcript" });
    expect(within(log).getByText("Inspect README")).toBeInTheDocument();
    expect(within(log).queryByText(/You are Crew bot/)).toBeNull();
    expect(within(log).queryByText("Summary")).toBeNull();
    expect(within(log).getByRole("alert")).toHaveTextContent("Provider session expired");
  });

  it("direct composer sends via postThreadChannel with target_bot_id, supports Shift+Enter, appends optimistic message, and preserves draft on error", async () => {
    const user = userEvent.setup();
    const postSpy = vi.spyOn(crewFeature, "postThreadChannel").mockResolvedValueOnce({
      thread_id: "thread-main",
      state: "dispatched",
      target: { kind: "direct_bot", bot_id: "builder" },
      llm_routing_calls: 0,
      stale_reasons: [],
      delegated_bots: [ACTIVE_BOT],
    });

    render(
      <BotSessionPanel
        bot={ACTIVE_BOT}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    const input = screen.getByPlaceholderText("Message Builder…");
    expect(input).toHaveAccessibleName("Message Builder");
    expect(input).not.toBeDisabled();

    // Shift+Enter inserts a newline and does NOT send.
    await user.type(input, "Line one{Shift>}{Enter}{/Shift}Line two");
    expect(postSpy).not.toHaveBeenCalled();
    expect(input).toHaveValue("Line one\nLine two");

    // Enter sends directly to the bot with target_bot_id.
    await user.keyboard("{Enter}");
    await waitFor(() => {
      expect(postSpy).toHaveBeenCalledTimes(1);
    });
    expect(postSpy).toHaveBeenCalledWith("thread-main", {
      project_id: "proj-1",
      text: "Line one\nLine two",
      mode: "team",
      reply_to_task_id: "task-build-1",
      run_solo_once: false,
      estimated_files: null,
      requires_new_test: false,
      target_bot_id: "builder",
    });

    // Draft clears and optimistic message appears in transcript.
    expect(input).toHaveValue("");
    const log = screen.getByRole("log", { name: "Builder session transcript" });
    expect(within(log).getByText(/Line one/)).toBeInTheDocument();

    // Failed send preserves draft text and surfaces inline error.
    postSpy.mockRejectedValueOnce(new ApiFailure("conflict", "Bot session busy", 409));
    await user.type(input, "Please re-run tests{Enter}");
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Bot session busy");
    expect(input).toHaveValue("Please re-run tests");
  });

  it("loads worker_thread_id transcript, streams live updates, and cleans up on unmount", async () => {
    const stopSpy = vi.fn();
    let capturedHandlers: sse.StreamHandlers | null = null;
    const followSpy = vi.spyOn(sse, "followThread").mockImplementation((_id, handlers) => {
      capturedHandlers = handlers;
      handlers.onStatus("live");
      return stopSpy;
    });

    const workerThread: Thread = {
      id: "worker-t-1",
      project_id: "proj-1",
      title: "Builder worker",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: { path: "/repo-wt", branch: "wt/worker-branch", base: "main" },
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    };
    const threadSpy = vi.spyOn(api, "thread").mockResolvedValueOnce(workerThread);

    const { unmount } = render(
      <BotSessionPanel
        bot={{ ...DORMANT_BOT, worker_thread_id: "worker-t-1" }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    expect(threadSpy).toHaveBeenCalledWith("worker-t-1", expect.any(AbortSignal));
    expect(followSpy).toHaveBeenCalledWith("worker-t-1", expect.any(Object));

    await waitFor(() => {
      expect(screen.getByText("wt/worker-branch")).toBeInTheDocument();
    });

    act(() => {
      capturedHandlers?.onEvents([
        wire(1, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
        wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Fix the login redirect" }),
        wire(3, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
        wire(4, { type: "TOOL_CALL_START", toolCallId: "tc-edit", toolCallName: "edit_file" }),
        wire(5, { type: "TOOL_CALL_ARGS", toolCallId: "tc-edit", delta: '{"path":"src/auth.ts"}' }),
        wire(6, { type: "TOOL_CALL_END", toolCallId: "tc-edit" }),
        wire(7, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
        wire(8, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "Redirect loop is fixed." }),
        wire(9, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
      ]);
    });

    const log = screen.getByRole("log", { name: "Builder session transcript" });
    expect(within(log).getByText("Fix the login redirect")).toBeInTheDocument();
    expect(within(log).getByText("Redirect loop is fixed.")).toBeInTheDocument();
    // Finished turn work folds into the native Chief-of-Staff TurnFold button; opening reveals the tool row.
    const foldBtn = within(log).getByRole("button", { name: /1 tool call/i });
    expect(foldBtn).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(foldBtn);
    expect(within(log).getAllByText(/src\/auth\.ts/).length).toBeGreaterThan(0);

    unmount();
    expect(stopSpy).toHaveBeenCalledTimes(1);
  });

  it("handles inline approval decision success immediately and surfaces rejection inline without unhandled rejection", async () => {
    const user = userEvent.setup();
    let capturedHandlers: sse.StreamHandlers | null = null;
    vi.spyOn(sse, "followThread").mockImplementation((_id, handlers) => {
      capturedHandlers = handlers;
      handlers.onStatus("live");
      return () => undefined;
    });
    vi.spyOn(api, "thread").mockResolvedValueOnce({
      id: "worker-t-1",
      project_id: "proj-1",
      title: "Builder worker",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    });

    const decideSpy = vi
      .spyOn(api, "decideApproval")
      .mockRejectedValueOnce(new ApiFailure("conflict", "Approval already expired", 409))
      .mockResolvedValueOnce({
        id: "appr-1",
        thread_id: "worker-t-1",
        run_id: "run-1",
        kind: "command",
        summary: "Run npm test",
        detail: null,
        state: "allowed",
        decided_by: "user",
        decided_at: "2026-12-08T10:01:00Z",
        created_at: "2026-12-08T10:00:00Z",
        via: null,
      });

    render(
      <BotSessionPanel
        bot={{ ...ACTIVE_BOT, worker_thread_id: "worker-t-1" }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    act(() => {
      capturedHandlers?.onEvents([
        wire(1, {
          type: "ACTIVITY_SNAPSHOT",
          messageId: "m-appr",
          activityType: "approval",
          replace: true,
          content: {
            id: "appr-1",
            kind: "command",
            summary: "Run npm test",
            state: "pending",
          },
        }),
      ]);
    });

    const log = screen.getByRole("log", { name: "Builder session transcript" });
    expect(log).toHaveAttribute("tabindex", "0");
    expect(within(log).getByText("Run npm test")).toBeInTheDocument();

    // First click rejects -> inline error shown, buttons stay available for retry.
    await user.click(within(log).getByRole("button", { name: "Allow" }));
    const alert = await within(log).findByRole("alert");
    expect(alert).toHaveTextContent("Approval already expired");
    expect(within(log).getByRole("button", { name: "Allow" })).toBeInTheDocument();

    // Retry succeeds -> error clears and native ApprovalCard immediately reflects "Approved" receipt.
    await user.click(within(log).getByRole("button", { name: "Allow" }));
    await waitFor(() => {
      expect(within(log).getByText("Approved")).toBeInTheDocument();
    });
    expect(within(log).queryByRole("alert")).toBeNull();
    expect(within(log).queryByRole("button", { name: "Allow" })).toBeNull();
    expect(decideSpy).toHaveBeenCalledTimes(2);
  });

  it("preserves draft and surfaces stale_reasons on HTTP 200 setup_gate response", async () => {
    const user = userEvent.setup();
    vi.spyOn(crewFeature, "postThreadChannel").mockResolvedValueOnce({
      thread_id: "thread-main",
      state: "setup_gate",
      target: { kind: "setup_gate" },
      llm_routing_calls: 0,
      stale_reasons: ["Builder provider signed out"],
      delegated_bots: [],
    });

    render(
      <BotSessionPanel
        bot={ACTIVE_BOT}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    const input = screen.getByPlaceholderText("Message Builder…");
    await user.type(input, "Check the failing migration{Enter}");

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Builder provider signed out");
    expect(input).toHaveValue("Check the failing migration");

    // Must not have appended an optimistic message to the transcript.
    const log = screen.getByRole("log", { name: "Builder session transcript" });
    expect(within(log).queryByText("Check the failing migration")).toBeNull();
  });

  it("retains repeat identical optimistic messages until each copy echoes from the worker thread", async () => {
    const user = userEvent.setup();
    let capturedHandlers: sse.StreamHandlers | null = null;
    vi.spyOn(sse, "followThread").mockImplementation((_id, handlers) => {
      capturedHandlers = handlers;
      handlers.onStatus("live");
      return () => undefined;
    });
    vi.spyOn(api, "thread").mockResolvedValueOnce({
      id: "worker-t-1",
      project_id: "proj-1",
      title: "Builder worker",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    });
    vi.spyOn(crewFeature, "postThreadChannel").mockResolvedValue({
      thread_id: "thread-main",
      state: "dispatched",
      target: { kind: "direct_bot", bot_id: "builder" },
      llm_routing_calls: 0,
      stale_reasons: [],
      delegated_bots: [ACTIVE_BOT],
    });

    render(
      <BotSessionPanel
        bot={{ ...ACTIVE_BOT, worker_thread_id: "worker-t-1" }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    const input = screen.getByPlaceholderText("Message Builder…");
    await user.type(input, "continue{Enter}");
    await user.type(input, "continue{Enter}");

    const log = screen.getByRole("log", { name: "Builder session transcript" });
    await waitFor(() => {
      expect(within(log).getAllByText("continue")).toHaveLength(2);
    });

    // Server echoes only the first turn (with @Builder prefix): second optimistic copy must remain visible.
    act(() => {
      capturedHandlers?.onEvents([
        wire(1, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
        wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "@Builder continue" }),
        wire(3, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
      ]);
    });

    expect(within(log).getByText("@Builder continue")).toBeInTheDocument();
    expect(within(log).getAllByText("continue")).toHaveLength(1);
  });

  it("renders Chief-of-Staff Markdown (bold, code block, GFM table) and collapsible Thought/tool blocks via TimelineRow", async () => {
    const user = userEvent.setup();
    let capturedHandlers: sse.StreamHandlers | null = null;
    vi.spyOn(sse, "followThread").mockImplementation((_id, handlers) => {
      capturedHandlers = handlers;
      handlers.onStatus("live");
      return () => undefined;
    });
    vi.spyOn(api, "thread").mockResolvedValueOnce({
      id: "worker-md-1",
      project_id: "proj-1",
      title: "Builder worker",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    });

    render(
      <BotSessionPanel
        bot={{ ...ACTIVE_BOT, worker_thread_id: "worker-md-1" }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    act(() => {
      capturedHandlers?.onEvents([
        wire(1, { type: "RUN_STARTED", threadId: "worker-md-1", runId: "run-1" }),
        wire(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
        wire(3, {
          type: "TEXT_MESSAGE_CONTENT",
          messageId: "u1",
          delta: "You are Crew bot **Builder** (`@builder`, role: Builder) executing delegated task `t-9`.\n\nTask:\nSummarize status",
        }),
        wire(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
        wire(5, { type: "REASONING_MESSAGE_START", messageId: "r1", role: "reasoning" }),
        wire(6, { type: "REASONING_MESSAGE_CONTENT", messageId: "r1", delta: "Checking test matrix first." }),
        wire(7, { type: "REASONING_MESSAGE_END", messageId: "r1" }),
        wire(8, { type: "TOOL_CALL_START", toolCallId: "tc-1", toolCallName: "run_command" }),
        wire(9, { type: "TOOL_CALL_ARGS", toolCallId: "tc-1", delta: '{"command":"npm test"}' }),
        wire(10, { type: "TOOL_CALL_END", toolCallId: "tc-1" }),
        wire(11, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
        wire(12, {
          type: "TEXT_MESSAGE_CONTENT",
          messageId: "a1",
          delta: "**All checks green**\n\n| Suite | Status |\n| --- | --- |\n| unit | pass |\n\n```ts\nconst ok = true;\n```",
        }),
        wire(13, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
      ]);
    });

    const log = screen.getByRole("log", { name: "Builder session transcript" });
    // User bubble strips delegation preamble.
    expect(within(log).getByText("Summarize status")).toBeInTheDocument();
    expect(within(log).queryByText(/You are Crew bot/)).toBeNull();

    // Collapsible Thought block from TimelineRow.
    const thoughtBtn = within(log).getByRole("button", { name: /Thought/i });
    expect(thoughtBtn).toHaveAttribute("aria-expanded", "false");
    await user.click(thoughtBtn);
    expect(within(log).getByText("Checking test matrix first.")).toBeInTheDocument();

    // Markdown bold, GFM table, and fenced code block rendered inside assistant message.
    const strong = within(log).getByText("All checks green");
    expect(strong.tagName).toBe("STRONG");
    expect(within(log).getByRole("table")).toBeInTheDocument();
    expect(within(log).getByText("unit")).toBeInTheDocument();
    expect(log.querySelector("pre code")).toHaveTextContent("const ok = true;");
  });

  it("renders cached transcript synchronously on tab re-open and shows calm skeleton while cold-loading", () => {
    let capturedHandlers: sse.StreamHandlers | null = null;
    vi.spyOn(sse, "followThread").mockImplementation((_id, handlers) => {
      capturedHandlers = handlers;
      // Stay in connecting state initially to verify skeleton & stale-while-revalidate.
      handlers.onStatus("connecting");
      return () => undefined;
    });
    vi.spyOn(api, "thread").mockImplementation(() => new Promise(() => undefined));

    const { unmount } = render(
      <BotSessionPanel
        bot={{ ...ACTIVE_BOT, worker_thread_id: "worker-cache-1" }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    const log1 = screen.getByRole("log", { name: "Builder session transcript" });
    // Cold load shows calm skeleton and does NOT flash "No messages yet".
    expect(within(log1).getByRole("status", { name: "Loading Builder session" })).toBeInTheDocument();
    expect(within(log1).queryByText(/No messages yet/)).toBeNull();

    // Populate transcript and cache.
    act(() => {
      capturedHandlers?.onEvents([
        wire(1, { type: "TEXT_MESSAGE_START", messageId: "a-cached", role: "assistant" }),
        wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "a-cached", delta: "Cached reply ready." }),
        wire(3, { type: "TEXT_MESSAGE_END", messageId: "a-cached" }),
      ]);
    });
    expect(within(log1).getByText("Cached reply ready.")).toBeInTheDocument();
    unmount();

    // Re-open tab: cached reply renders IMMEDIATELY before background refresh resolves, with zero skeleton.
    render(
      <BotSessionPanel
        bot={{ ...ACTIVE_BOT, worker_thread_id: "worker-cache-1" }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );
    const log2 = screen.getByRole("log", { name: "Builder session transcript" });
    expect(within(log2).getByText("Cached reply ready.")).toBeInTheDocument();
    expect(within(log2).queryByRole("status", { name: "Loading Builder session" })).toBeNull();
  });

  it("refreshes approvals and NeedsYou on worker approval snapshot, derives live activeRunId across turns, and passes cancelled run state to ToolTrail", async () => {
    let capturedHandlers: sse.StreamHandlers | null = null;
    vi.spyOn(sse, "followThread").mockImplementation((_id, handlers) => {
      capturedHandlers = handlers;
      handlers.onStatus("live");
      return () => undefined;
    });
    vi.spyOn(api, "thread").mockResolvedValueOnce({
      id: "worker-live-1",
      project_id: "proj-1",
      title: "Builder worker",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    });
    const refreshApprovalsSpy = vi
      .spyOn(useWorkspace.getState(), "refreshApprovals")
      .mockResolvedValue(undefined);
    const refreshNeedsSpy = vi.spyOn(crewFeature, "refreshNeedsYou").mockImplementation(() => undefined);

    render(
      <BotSessionPanel
        bot={{ ...DORMANT_BOT, worker_thread_id: "worker-live-1" }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    // Turn 1 starts & gets cancelled while a tool call had no result -> ToolTrail should read cancelled context.
    act(() => {
      capturedHandlers?.onEvents([
        {
          seq: 1,
          thread_id: "worker-live-1",
          run_id: "run-turn-1",
          ts: "2026-12-08T10:00:00Z",
          event: { type: "RUN_STARTED", threadId: "worker-live-1", runId: "run-turn-1" },
        },
        {
          seq: 2,
          thread_id: "worker-live-1",
          run_id: "run-turn-1",
          ts: "2026-12-08T10:00:01Z",
          event: { type: "TOOL_CALL_START", toolCallId: "tc-cut", toolCallName: "run_command" },
        },
        {
          seq: 3,
          thread_id: "worker-live-1",
          run_id: "run-turn-1",
          ts: "2026-12-08T10:00:02Z",
          event: { type: "TOOL_CALL_ARGS", toolCallId: "tc-cut", delta: '{"command":"cargo test"}' },
        },
        {
          seq: 4,
          thread_id: "worker-live-1",
          run_id: "run-turn-1",
          ts: "2026-12-08T10:00:03Z",
          event: {
            type: "RUN_FINISHED",
            threadId: "worker-live-1",
            runId: "run-turn-1",
            outcome: { type: "cancelled" },
          },
        },
      ]);
    });

    const log = screen.getByRole("log", { name: "Builder session transcript" });
    const foldBtn = within(log).getByRole("button", { name: /You stopped after 3s/i });
    fireEvent.click(foldBtn);
    expect(within(log).getByText("Outcome unknown · run interrupted")).toBeInTheDocument();
    expect(within(log).queryByText("No result reported · ended without one")).toBeNull();

    // Turn 2 starts on the same persistent worker thread (threadMeta.active_run was null on mount)
    // and emits an approval snapshot -> refreshes workspace approvals & NeedsYou!
    act(() => {
      capturedHandlers?.onEvents([
        {
          seq: 5,
          thread_id: "worker-live-1",
          run_id: "run-turn-2",
          ts: "2026-12-08T10:01:00Z",
          event: { type: "RUN_STARTED", threadId: "worker-live-1", runId: "run-turn-2" },
        },
        {
          seq: 6,
          thread_id: "worker-live-1",
          run_id: "run-turn-2",
          ts: "2026-12-08T10:01:01Z",
          event: {
            type: "ACTIVITY_SNAPSHOT",
            messageId: "appr-2",
            activityType: "approval",
            replace: true,
            content: { id: "appr-2", kind: "command", summary: "Run git push", state: "pending" },
          },
        },
      ]);
    });

    expect(refreshApprovalsSpy).toHaveBeenCalled();
    expect(refreshNeedsSpy).toHaveBeenCalled();
  });

  it("BotSessionComposer clears unsent draft and error when threadId or bot.bot_id changes", async () => {
    const user = userEvent.setup();
    vi.spyOn(crewFeature, "postThreadChannel").mockRejectedValueOnce(
      new ApiFailure("conflict", "Session busy", 409),
    );
    const reviewBot: DelegatedBotSummaryExt = {
      ...ACTIVE_BOT,
      bot_id: "reviewer",
      bot_name: "Reviewer",
      role: "reviewer",
    };

    const { rerender } = render(
      <BotSessionPanel bot={ACTIVE_BOT} threadId="thread-1" projectId="proj-1" />,
    );

    const builderInput = screen.getByPlaceholderText("Message Builder…");
    await user.type(builderInput, "Unsent thread 1 draft{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("Session busy");
    expect(builderInput).toHaveValue("Unsent thread 1 draft");

    // Switching threadId clears draft and error.
    rerender(<BotSessionPanel bot={ACTIVE_BOT} threadId="thread-2" projectId="proj-1" />);
    expect(screen.getByPlaceholderText("Message Builder…")).toHaveValue("");
    expect(screen.queryByRole("alert")).toBeNull();

    // Switching bot.bot_id also clears unsent draft.
    await user.type(screen.getByPlaceholderText("Message Builder…"), "Builder-only draft");
    expect(screen.getByPlaceholderText("Message Builder…")).toHaveValue("Builder-only draft");

    rerender(<BotSessionPanel bot={reviewBot} threadId="thread-2" projectId="proj-1" />);
    expect(screen.getByPlaceholderText("Message Reviewer…")).toHaveValue("");
  });
  it("does not flash blank on SSE onResync and atomically replaces the transcript when replay arrives", () => {
    let capturedHandlers!: sse.StreamHandlers;
    vi.spyOn(sse, "followThread").mockImplementation((_id, handlers) => {
      capturedHandlers = handlers;
      handlers.onStatus("live");
      return () => undefined;
    });
    vi.spyOn(api, "thread").mockResolvedValue({
      id: "worker-resync",
      project_id: "proj-1",
      title: "Crew @build",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: null,
    });

    render(
      <BotSessionPanel
        bot={{ ...ACTIVE_BOT, worker_thread_id: "worker-resync" }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );

    act(() => {
      capturedHandlers?.onEvents([
        wire(1, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
        wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "First turn output." }),
        wire(3, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
      ]);
    });

    const log = screen.getByRole("log", { name: "Builder session transcript" });
    expect(within(log).getByText("First turn output.")).toBeInTheDocument();

    // Resync must keep showing existing content without flashing blank or "No messages yet".
    act(() => {
      capturedHandlers?.onResync?.();
    });
    expect(capturedHandlers?.lastSeq()).toBe(0);
    expect(within(log).getByText("First turn output.")).toBeInTheDocument();
    expect(within(log).queryByText(/No messages yet/)).toBeNull();

    // Replay batch atomically replaces the transcript from seq 1.
    act(() => {
      capturedHandlers?.onEvents([
        wire(1, { type: "TEXT_MESSAGE_START", messageId: "a2", role: "assistant" }),
        wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "a2", delta: "Resynced fresh output." }),
        wire(3, { type: "TEXT_MESSAGE_END", messageId: "a2" }),
      ]);
    });
    expect(within(log).queryByText("First turn output.")).toBeNull();
    expect(within(log).getByText("Resynced fresh output.")).toBeInTheDocument();
  });

  it("shows active working state instead of No messages yet when live with no events, renders live footer on multi-turn runs, and refreshes threadMeta on turn 2", async () => {
    let capturedHandlers: sse.StreamHandlers | null = null;
    vi.spyOn(sse, "followThread").mockImplementation((_id, handlers) => {
      capturedHandlers = handlers;
      handlers.onStatus("live");
      return () => undefined;
    });
    const baseThread: Thread = {
      id: "worker-turn2",
      project_id: "proj-1",
      title: "Crew @build",
      engine: "claude",
      model: "sonnet-4-6",
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      scratch: false,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      active_run: null,
      last_run_state: "completed",
    };
    const threadSpy = vi
      .spyOn(api, "thread")
      .mockResolvedValueOnce(baseThread)
      .mockResolvedValueOnce({
        ...baseThread,
        active_run: {
          id: "run-2",
          thread_id: "worker-turn2",
          state: "running",
          error: null,
          started_at: "2026-12-08T10:05:00Z",
          ended_at: null,
        },
      });

    // Active bot with no worker_thread_id yet must show Starting <Bot>… (never "No messages yet").
    const { rerender } = render(
      <BotSessionPanel
        bot={{ ...ACTIVE_BOT, state: "acquiring", worker_thread_id: null }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );
    const log = screen.getByRole("log", { name: "Builder session transcript" });
    expect(within(log).getByText("Starting Builder…")).toBeInTheDocument();
    expect(within(log).queryByText(/No messages yet/)).toBeNull();

    // Settled persistent bot thread on mount: fetches api.thread once, shows turn 1 transcript, no live footer.
    rerender(
      <BotSessionPanel
        bot={{ ...DORMANT_BOT, worker_thread_id: "worker-turn2" }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );
    await waitFor(() => expect(threadSpy).toHaveBeenCalledTimes(1));
    act(() => {
      capturedHandlers?.onEvents([
        wire(1, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
        wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "Turn 1 complete." }),
        wire(3, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
      ]);
    });
    expect(within(log).getByText("Turn 1 complete.")).toBeInTheDocument();
    expect(within(log).queryByText("Working…")).toBeNull();

    // Turn 2 starts on the SAME persistent worker_thread_id: refreshes api.thread and shows live footer.
    rerender(
      <BotSessionPanel
        bot={{
          ...ACTIVE_BOT,
          state: "executing",
          active_task_id: "task-turn-2",
          worker_thread_id: "worker-turn2",
        }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );
    await waitFor(() => expect(threadSpy).toHaveBeenCalledTimes(2));
    expect(within(log).getByText("Turn 1 complete.")).toBeInTheDocument();
    expect(within(log).getByText("Working…")).toBeInTheDocument();
  });

  it("renders 14px ProviderLogo in .crew-dstrip and expanded .crew-ddetails when roleConfig is present", async () => {
    const user = userEvent.setup();
    const prevProjects = crewFeature.useCrewProfiles.getState().projects;
    crewFeature.useCrewProfiles.setState((state) => ({
      projects: {
        ...state.projects,
        "proj-logo": {
          ...state.getProjectProfile("proj-logo"),
          roles: [
            {
              id: "builder",
              name: "Builder",
              role: "build",
              responsibility: "Implements assigned changes",
              provider: "Codex",
              model: "gpt-5.2-codex",
              effort: "High",
              isolatedWorktree: true,
              enabled: true,
            },
          ],
        },
      },
    }));
    try {
      const { container } = render(
        <BotSessionPanel
          bot={ACTIVE_BOT}
          threadId="thread-main"
          projectId="proj-logo"
        />,
      );

      const stripLogo = container.querySelector(".crew-dstrip .crew-dstrip-model svg.provider-logo");
      expect(stripLogo).toHaveAttribute("data-provider", "codex");
      expect(stripLogo).toHaveAttribute("width", "14");
      expect(stripLogo).toHaveAttribute("height", "14");
      expect(container.querySelector(".crew-dstrip-model")).toHaveTextContent("gpt-5.2-codex");

      const panel = screen.getByRole("region", { name: "Builder bot session" });
      await user.click(within(panel).getByRole("button", { name: "Toggle session details" }));

      const detailLogo = container.querySelector(".crew-ddetails .crew-dmeta-model svg.provider-logo");
      expect(detailLogo).toHaveAttribute("data-provider", "codex");
      expect(detailLogo).toHaveAttribute("width", "14");
      expect(detailLogo).toHaveAttribute("height", "14");
      expect(container.querySelector(".crew-dmeta-model")).toHaveTextContent("gpt-5.2-codex · Codex");
    } finally {
      crewFeature.useCrewProfiles.setState({ projects: prevProjects });
    }
  });

  it("formats DEFAULT_CREW_MODEL cleanly instead of raw lowercase 'default' and resolves live model labels", async () => {
    const user = userEvent.setup();
    const prevProjects = crewFeature.useCrewProfiles.getState().projects;
    const prevByEngine = useModelStore.getState().byEngine;
    crewFeature.useCrewProfiles.setState((state) => ({
      projects: {
        ...state.projects,
        "proj-default-model": {
          ...state.getProjectProfile("proj-default-model"),
          roles: [
            {
              id: "builder",
              name: "Builder",
              role: "build",
              responsibility: "Implements assigned changes",
              provider: "Claude SDK",
              model: crewFeature.DEFAULT_CREW_MODEL,
              effort: "High",
              isolatedWorktree: true,
              enabled: true,
            },
          ],
        },
        "proj-live-model": {
          ...state.getProjectProfile("proj-live-model"),
          roles: [
            {
              id: "builder",
              name: "Builder",
              role: "build",
              responsibility: "Implements assigned changes",
              provider: "Codex",
              model: "gpt-5.2-codex",
              effort: "High",
              isolatedWorktree: true,
              enabled: true,
            },
          ],
        },
      },
    }));
    useModelStore.setState({
      byEngine: {
        ...prevByEngine,
        codex: {
          engine: "codex",
          models: [
            {
              id: "gpt-5.2-codex",
              label: "GPT-5.2 Codex",
              description: "",
              is_default: true,
              custom: false,
              options: [],
            },
          ],
          error: null,
          checked_at: "2026-12-08T10:00:00Z",
          source: "live",
        },
      },
    });
    try {
      const { container, rerender } = render(
        <BotSessionPanel
          bot={ACTIVE_BOT}
          threadId="thread-main"
          projectId="proj-default-model"
        />,
      );

      const stripModel = container.querySelector(".crew-dstrip-model");
      expect(stripModel?.textContent).toBe("Default");
      expect(stripModel?.textContent).not.toBe("default");

      const panel = screen.getByRole("region", { name: "Builder bot session" });
      await user.click(within(panel).getByRole("button", { name: "Toggle session details" }));

      const metaModel = container.querySelector(".crew-dmeta-model");
      expect(metaModel?.textContent).toBe("Default · Claude SDK");
      expect(metaModel?.textContent).not.toContain("default ·");

      rerender(
        <BotSessionPanel
          bot={ACTIVE_BOT}
          threadId="thread-main"
          projectId="proj-live-model"
        />,
      );

      expect(container.querySelector(".crew-dstrip-model")?.textContent).toBe("GPT-5.2 Codex");
      expect(container.querySelector(".crew-dmeta-model")?.textContent).toBe("GPT-5.2 Codex · Codex");
    } finally {
      crewFeature.useCrewProfiles.setState({ projects: prevProjects });
      useModelStore.setState({ byEngine: prevByEngine });
    }
  });

  it("renders ProviderLogo with data-provider='deepseek' when a bot is configured with DeepSeek", async () => {
    const user = userEvent.setup();
    const prevProjects = crewFeature.useCrewProfiles.getState().projects;
    crewFeature.useCrewProfiles.setState((state) => ({
      projects: {
        ...state.projects,
        "proj-deepseek": {
          ...state.getProjectProfile("proj-deepseek"),
          roles: [
            {
              id: "builder",
              name: "Builder",
              role: "build",
              responsibility: "Implements assigned changes",
              provider: "DeepSeek",
              model: "deepseek-reasoner",
              effort: "High",
              isolatedWorktree: true,
              enabled: true,
            },
          ],
        },
      },
    }));
    try {
      const { container } = render(
        <BotSessionPanel
          bot={ACTIVE_BOT}
          threadId="thread-main"
          projectId="proj-deepseek"
        />,
      );

      const stripLogo = container.querySelector(".crew-dstrip .crew-dstrip-model svg.provider-logo");
      expect(stripLogo).toHaveAttribute("data-provider", "deepseek");
      expect(stripLogo).toHaveAttribute("width", "14");
      expect(stripLogo).toHaveAttribute("height", "14");
      expect(container.querySelector(".crew-dstrip-model")).toHaveTextContent("deepseek-reasoner");

      const panel = screen.getByRole("region", { name: "Builder bot session" });
      await user.click(within(panel).getByRole("button", { name: "Toggle session details" }));

      const detailLogo = container.querySelector(".crew-ddetails .crew-dmeta-model svg.provider-logo");
      expect(detailLogo).toHaveAttribute("data-provider", "deepseek");
      expect(container.querySelector(".crew-dmeta-model")).toHaveTextContent("deepseek-reasoner · DeepSeek");
    } finally {
      crewFeature.useCrewProfiles.setState({ projects: prevProjects });
    }
  });

  it("renders Helpers (2) and Activity unavailable inside BotSessionPanel details", async () => {
    const user = userEvent.setup();
    const { container, rerender } = render(
      <BotSessionPanel
        bot={ACTIVE_BOT}
        threadId="thread-main"
        projectId="proj-1"
        subagents="reported"
        helpers={[
          {
            title: "Inspect route guards",
            engine: "claude",
            state: "completed",
            source: "native",
            scope: "attempt",
          },
          {
            title: "Run targeted unit tests",
            engine: "codex",
            state: "running",
            source: "crew",
            scope: "attempt",
          },
        ]}
      />,
    );

    const panel = screen.getByRole("region", { name: "Builder bot session" });
    await user.click(within(panel).getByRole("button", { name: "Toggle session details" }));

    expect(within(panel).getByText("Helpers (2)")).toBeInTheDocument();
    expect(within(panel).getByText("Inspect route guards")).toBeInTheDocument();
    expect(within(panel).getByText("Run targeted unit tests")).toBeInTheDocument();

    rerender(
      <BotSessionPanel
        bot={ACTIVE_BOT}
        threadId="thread-main"
        projectId="proj-1"
        subagents="not_reported"
        helpers={[]}
      />,
    );

    const details = container.querySelector(".crew-ddetails") as HTMLElement;
    const unavail = within(details).getByRole("status");
    expect(unavail).toHaveTextContent("Activity unavailable");
    expect(within(details).queryByText(/0 helpers/i)).toBeNull();
  });

  it("reads bot.subagents and bot.helpers directly and suppresses legacy subWorkers when structured helpers exist", async () => {
    const user = userEvent.setup();
    render(
      <BotSessionPanel
        bot={{
          ...ACTIVE_BOT,
          subagents: "reported",
          helpers: [
            {
              title: "Verify Crew attribution helper",
              engine: "claude",
              state: "completed",
              source: "crew",
              scope: "attempt",
            },
          ],
        }}
        threadId="thread-main"
        projectId="proj-1"
        subWorkers={[{ id: "legacy-1", label: "Legacy Sub", status: "Running", depth: 1 }]}
      />,
    );

    const panel = screen.getByRole("region", { name: "Builder bot session" });
    await user.click(within(panel).getByRole("button", { name: "Toggle session details" }));

    expect(within(panel).getByText("Helpers (1)")).toBeInTheDocument();
    expect(within(panel).getByText("Verify Crew attribution helper")).toBeInTheDocument();
    expect(within(panel).queryByText("Legacy Sub")).toBeNull();
  });
});
