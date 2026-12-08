import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import * as sse from "../../../api/sse";
import type { Thread, WireThreadEvent } from "../../../api/types";
import * as crewFeature from "../../crew";
import { BotSessionDrawer } from "./BotSessionDrawer";
import type { DelegatedBotSummaryExt } from "./botSessionTypes";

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

describe("Interactive BotSessionDrawer", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("renders compact header actions, toggles metadata details, and only shows Stop while active", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    const onStop = vi.fn();
    const onViewDiff = vi.fn();

    const { rerender } = render(
      <BotSessionDrawer
        bot={{ ...ACTIVE_BOT, worktree: "wt/builder", context_percent: 55 }}
        threadId="thread-main"
        projectId="proj-1"
        onClose={onClose}
        onStop={onStop}
        onViewDiff={onViewDiff}
      />,
    );

    const drawer = screen.getByRole("complementary", { name: "Builder bot session drawer" });
    const infoBtn = within(drawer).getByRole("button", { name: "Toggle session details" });
    expect(infoBtn).toHaveAttribute("aria-expanded", "false");
    expect(within(drawer).getByText("Context 55%")).toBeInTheDocument();
    expect(within(drawer).queryByRole("progressbar")).toBeNull();

    await user.click(infoBtn);
    expect(infoBtn).toHaveAttribute("aria-expanded", "true");
    expect(within(drawer).getByRole("progressbar", { name: "Context usage" })).toHaveAttribute(
      "aria-valuenow",
      "55",
    );

    await user.click(infoBtn);
    expect(infoBtn).toHaveAttribute("aria-expanded", "false");
    expect(within(drawer).queryByRole("progressbar")).toBeNull();

    // Stop button is rendered while executing.
    const stopBtn = within(drawer).getByRole("button", { name: "Stop bot" });
    await user.click(stopBtn);
    expect(onStop).toHaveBeenCalledWith("builder");

    await user.click(within(drawer).getByRole("button", { name: "View diff" }));
    expect(onViewDiff).toHaveBeenCalledTimes(1);

    await user.click(within(drawer).getByRole("button", { name: "Close drawer" }));
    expect(onClose).toHaveBeenCalledTimes(1);

    // Stop button is hidden when bot is queued or dormant.
    rerender(
      <BotSessionDrawer
        bot={QUEUED_BOT}
        threadId="thread-main"
        projectId="proj-1"
        onClose={onClose}
        onStop={onStop}
      />,
    );
    expect(within(drawer).queryByRole("button", { name: "Stop bot" })).toBeNull();

    rerender(
      <BotSessionDrawer
        bot={DORMANT_BOT}
        threadId="thread-main"
        projectId="proj-1"
        onClose={onClose}
        onStop={onStop}
      />,
    );
    expect(within(drawer).queryByRole("button", { name: "Stop bot" })).toBeNull();
  });

  it("shows calm queued/empty states, zero fake percentages, and surfaces last_summary and last_error", () => {
    const { rerender } = render(
      <BotSessionDrawer
        bot={QUEUED_BOT}
        threadId="thread-main"
        projectId="proj-1"
        onClose={() => undefined}
      />,
    );

    const drawer = screen.getByRole("complementary", { name: "Builder bot session drawer" });
    expect(within(drawer).getByText("Waiting to start")).toBeInTheDocument();
    expect(within(drawer).queryByText("12%")).toBeNull();
    expect(within(drawer).queryByText("42%")).toBeNull();
    expect(
      within(drawer).getByText("Queued behind 2 tasks — or message Builder directly below."),
    ).toBeInTheDocument();

    rerender(
      <BotSessionDrawer
        bot={{ ...QUEUED_BOT, queue_depth: 1 }}
        threadId="thread-main"
        projectId="proj-1"
        onClose={() => undefined}
      />,
    );
    expect(
      within(drawer).getByText("Queued behind 1 task — or message Builder directly below."),
    ).toBeInTheDocument();

    rerender(
      <BotSessionDrawer
        bot={DORMANT_BOT}
        threadId="thread-main"
        projectId="proj-1"
        onClose={() => undefined}
      />,
    );
    expect(
      within(drawer).getByText("No messages yet — message Builder directly below."),
    ).toBeInTheDocument();

    rerender(
      <BotSessionDrawer
        bot={{
          ...ACTIVE_BOT,
          active_tool_calls: [{ id: "t-1", kind: "read", label: "Read src/app.tsx", running: false }],
          last_summary: "Updated routing handler and verified build.",
          last_error: "Worktree branch conflict on src/app.tsx",
        }}
        threadId="thread-main"
        projectId="proj-1"
        onClose={() => undefined}
      />,
    );
    expect(within(drawer).getByText("Read src/app.tsx")).toBeInTheDocument();
    expect(within(drawer).getByText("Updated routing handler and verified build.")).toBeInTheDocument();
    const alert = within(drawer).getByRole("alert");
    expect(alert).toHaveTextContent("Worktree branch conflict on src/app.tsx");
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
      <BotSessionDrawer
        bot={ACTIVE_BOT}
        threadId="thread-main"
        projectId="proj-1"
        onClose={() => undefined}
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
      <BotSessionDrawer
        bot={{ ...DORMANT_BOT, worker_thread_id: "worker-t-1" }}
        threadId="thread-main"
        projectId="proj-1"
        onClose={() => undefined}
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
    expect(within(log).getByText("Edit src/auth.ts")).toBeInTheDocument();
    expect(within(log).getByText("Redirect loop is fixed.")).toBeInTheDocument();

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
      <BotSessionDrawer
        bot={{ ...ACTIVE_BOT, worker_thread_id: "worker-t-1" }}
        threadId="thread-main"
        projectId="proj-1"
        onClose={() => undefined}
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

    // Retry succeeds -> error clears and card immediately reflects "allowed" receipt.
    await user.click(within(log).getByRole("button", { name: "Allow" }));
    await waitFor(() => {
      expect(within(log).getByText("allowed")).toBeInTheDocument();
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
      <BotSessionDrawer
        bot={ACTIVE_BOT}
        threadId="thread-main"
        projectId="proj-1"
        onClose={() => undefined}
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
      <BotSessionDrawer
        bot={{ ...ACTIVE_BOT, worker_thread_id: "worker-t-1" }}
        threadId="thread-main"
        projectId="proj-1"
        onClose={() => undefined}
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
});
