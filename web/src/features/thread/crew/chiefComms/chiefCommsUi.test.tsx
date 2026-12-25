import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import type { AgUiEvent, Thread, WireThreadEvent } from "../../../../api/types";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../../product/timeline/projection";
import type { BotResultItem, MessageItem, NoticeItem } from "../../../../product/timeline/types";
import { scrollTimelineToRun } from "../../../codemode/timelineScroll";
import { useActivityTarget } from "../../../panels/activity/activityTarget";
import { Transcript } from "../../Transcript";
import { QueuedMessages } from "../../messages/QueuedMessages";
import { ThreadItemView } from "../../timeline/items";
import { TimelineThread } from "../../timeline/timelineThread";
import { transcriptFor } from "../../timeline/transcriptRegistry";
import { announcementFor } from "../../timeline/useAnnounce";
import { api } from "../../api";
import { RunStatusLine } from "../../view/ThreadStatusLines";
import { BotResultRow } from "../BotResultRow";
import { delegatedWorkOf, replyFooterTargetOf } from "../completion/delegatedWork";
import { CrewQuoteContext } from "../direct/quoteContext";

const makeWire = (seq: number, event: AgUiEvent, runId: string | null = "r1"): WireThreadEvent => ({
  seq, thread_id: "t1", run_id: runId, ts: `2026-12-24T11:00:${String(seq).padStart(2, "0")}Z`, event,
});

const makeThread = (over: Partial<Thread> = {}): Thread => ({
  id: "t1", project_id: "p1", title: "Quiet Chief", engine: "claude", model: null, cwd: "/code",
  worktree: null, skill_profile: null, active_run: null, last_run_state: null,
  created_at: "2026-12-24T11:00:00Z", updated_at: "2026-12-24T11:00:00Z", scratch: false, ...over,
});

const msg = (over: Partial<MessageItem>): MessageItem => ({
  kind: "message", key: "msg:r1:m1", seq: 1, ts: "2026-12-24T11:00:01Z",
  runId: "r1", role: "assistant", text: "Chief message body.", done: true, ...over,
});

const BOT_BUILDER: DelegatedBotSummary = {
  thread_id: "t1", bot_id: "builder", bot_name: "Builder", role: "builder",
  face_shape: "squircle", face_color: "#2563eb", state: "executing",
  worker_thread_id: "w-builder", active_task_id: "task-1", worktree: null,
  queue_depth: 0, last_error: null, status_label: "Working",
};

beforeEach(() => {
  useUi.setState({ panelOpen: false, panelTab: null });
  useActivityTarget.setState({ pending: null });
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  useWorkspace.setState({ threads: { t1: makeThread() } });
});
afterEach(() => vi.restoreAllMocks());

describe("Quiet Chief message treatments, worker refs, and warn notice", () => {
  it("renders update, question, final, and fallback treatments with worker_refs chips and fallback Inspect action", async () => {
    const user = userEvent.setup();
    const openBotTab = vi.fn();

    const upd = render(
      <TimelineThread value="t1">
        <CrewQuoteContext.Provider value={{ threadId: "t1", projectId: "p1", bots: [BOT_BUILDER], chosenBot: null, openBotTab }}>
          <ThreadItemView live={false} item={msg({ key: "msg:r1:u", text: "Assigned Builder.", chiefMessage: { kind: "update", headline: "In progress", workerRefs: ["Builder", "builder", "chief", "../bad", "custom-bot"], callIndex: 1 } })} />
        </CrewQuoteContext.Provider>
      </TimelineThread>,
    );
    const updEl = upd.container.querySelector(".msg-assistant")!;
    expect(updEl).toHaveAttribute("data-chief-message-kind", "update");
    expect(within(updEl as HTMLElement).getByText("Update")).toBeInTheDocument();
    expect(within(updEl as HTMLElement).getByText("In progress")).toBeInTheDocument();
    // Case-mismatch canonicalizes & dedupes to 1 clickable button ("builder"), strips chief/invalid, and renders undelegated ref as static span.
    const builderButtons = within(updEl as HTMLElement).getAllByRole("button", { name: "Builder" });
    expect(builderButtons).toHaveLength(1);
    expect(builderButtons[0]).toHaveAttribute("data-worker-ref", "builder");
    await user.click(builderButtons[0]!);
    expect(openBotTab).toHaveBeenCalledExactlyOnceWith("builder");
    expect(within(updEl as HTMLElement).queryByText("chief")).toBeNull();
    expect(within(updEl as HTMLElement).queryByText("../bad")).toBeNull();
    expect(within(updEl as HTMLElement).queryByRole("button", { name: "custom-bot" })).toBeNull();
    const staticChip = updEl.querySelector('[data-worker-ref="custom-bot"]')!;
    expect(staticChip.tagName).toBe("SPAN");
    expect(staticChip).toHaveClass("chief-worker-chip-static");
    upd.unmount();

    const q = render(
      <TimelineThread value="t1">
        <ThreadItemView live={false} item={msg({ key: "msg:r1:q", text: "Keep saved Off preference?", chiefMessage: { kind: "question", workerRefs: [], callIndex: 2 } })} />
      </TimelineThread>,
    );
    expect(q.container.querySelector(".msg-assistant")).toHaveAttribute("data-chief-message-kind", "question");
    expect(q.container.querySelector('[data-decision-pill="true"]')).toHaveTextContent("Needs your decision");
    q.unmount();

    // Workspace subagent thread makes reviewer chip clickable without CrewQuoteContext; undelegated chip stays static.
    useWorkspace.setState({
      threads: {
        t1: makeThread(),
        "w-rev": makeThread({
          id: "w-rev",
          title: "Crew @reviewer",
          lifecycle: {
            pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null,
            unread: false, auto_settle: null, position: 0, parent_thread_id: "t1",
            relation: "subagent", permission_mode: "supervised",
          },
        }),
      },
    });
    const fin = render(
      <TimelineThread value="t1">
        <ThreadItemView live={false} item={msg({ key: "msg:r1:f", text: "All 42 tests pass.", chiefMessage: { kind: "final", workerRefs: ["Reviewer", "undelegated"], callIndex: 3 } })} />
      </TimelineThread>,
    );
    const finEl = fin.container.querySelector(".msg-assistant")!;
    expect(finEl).toHaveAttribute("data-chief-message-kind", "final");
    expect(within(finEl as HTMLElement).queryByText("Update")).toBeNull();
    expect(finEl.querySelector('[data-decision-pill="true"]')).toBeNull();
    expect(finEl.querySelector('[data-fallback-footer="true"]')).toBeNull();
    expect(within(finEl as HTMLElement).queryByRole("button", { name: "undelegated" })).toBeNull();
    await user.click(within(finEl as HTMLElement).getByRole("button", { name: /Reviewer/i }));
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "bot:review" });
    fin.unmount();

    useUi.setState({ panelOpen: false, panelTab: null });
    const fb = render(
      <TimelineThread value="t1">
        <ThreadItemView live={false} item={msg({ key: "msg:r1:fb", runId: "r-fb", text: "Checked fallback.", chiefMessage: { kind: "fallback", workerRefs: [], fallbackReason: "omitted_comms_tool", callIndex: 0 } })} />
      </TimelineThread>,
    );
    const fbEl = fb.container.querySelector(".msg-assistant")!;
    expect(fbEl).toHaveAttribute("data-chief-message-kind", "fallback");
    expect(fbEl.querySelector('[data-fallback-footer="true"]')).toHaveTextContent("Captured from work log");
    await user.click(within(fbEl as HTMLElement).getByRole("button", { name: "Inspect" }));
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "activity" });
    expect(useActivityTarget.getState().pending).toMatchObject({ threadId: "t1", section: "worklog", runId: "r-fb" });
    fb.unmount();

    // Forked fallback message (runId === null, implicitRunId set) opens Activity Work log cleanly without a bogus runId filter.
    useUi.setState({ panelOpen: false, panelTab: null });
    useActivityTarget.setState({ pending: null, workLogTarget: null });
    const forkedFb = render(
      <TimelineThread value="t1">
        <ThreadItemView live={false} item={msg({ key: "msg:orig-r1:fb", runId: null, implicitRunId: "orig-r1", text: "Forked fallback.", chiefMessage: { kind: "fallback", workerRefs: [], callIndex: 0 } })} />
      </TimelineThread>,
    );
    await user.click(within(forkedFb.container).getByRole("button", { name: "Inspect" }));
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "activity" });
    expect(useActivityTarget.getState().pending).toMatchObject({ threadId: "t1", section: "worklog" });
    expect(useActivityTarget.getState().pending?.runId).toBeUndefined();
    forkedFb.unmount();
  });

  it("renders amber warn notice for crew.chief_empty_notice and opens Activity on click", async () => {
    const user = userEvent.setup();
    const notice: NoticeItem = {
      kind: "notice", key: "notice:10", seq: 10, ts: "2026-12-24T11:00:10Z", runId: "r-empty",
      tone: "warn", text: "Chief finished without posting an update. Open Activity to inspect.", code: "crew.chief_empty_notice",
    };
    const { container } = render(<TimelineThread value="t1"><ThreadItemView live={false} item={notice} /></TimelineThread>);
    const row = container.querySelector('[data-notice-tone="warn"]')!;
    expect(row).toHaveAttribute("role", "status");
    expect(row).toHaveAttribute("data-notice-kind", "crew.chief_empty_notice");
    expect(row).toHaveTextContent("Chief finished without posting an update.");
    expect(row).not.toHaveTextContent("Open Activity to inspect");
    await user.click(within(row as HTMLElement).getByRole("button", { name: "Open Activity" }));
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "activity" });
    expect(useActivityTarget.getState().pending).toMatchObject({ threadId: "t1", section: "worklog", runId: "r-empty" });
  });
});

describe("Quiet Chief accessibility, G11ReplyFooter guard, and calm live status", () => {
  it("announces question, update, and warn notice distinctly while keeping standard/final compatibility", () => {
    expect(announcementFor(msg({ chiefMessage: { kind: "question", workerRefs: [], callIndex: 1 } }))).toBe("Chief asked a question");
    expect(announcementFor(msg({ chiefMessage: { kind: "update", workerRefs: [], callIndex: 1 } }))).toBe("New update from Chief");
    expect(announcementFor(msg({ chiefMessage: { kind: "final", workerRefs: [], callIndex: 2 } }))).toBe("New reply from the agent");
    expect(announcementFor(msg({ chiefMessage: { kind: "fallback", workerRefs: [], callIndex: 0 } }))).toBe("New reply from the agent");
    expect(announcementFor(msg({}))).toBe("New reply from the agent");
    expect(announcementFor({
      kind: "notice", key: "n1", seq: 1, ts: "2026-12-24T11:00:01Z", runId: "r1",
      tone: "warn", text: "Chief finished without posting an update.", code: "crew.chief_empty_notice",
    })).toBe("Chief finished without posting an update.");
  });

  it("labels queued <crew-chief-nudge> clearly in QueuedMessages without leaking raw tags", () => {
    const { container } = render(
      <QueuedMessages
        threadId="t1"
        running
        items={[{ id: "q1", thread_id: "t1", prompt: '<crew-chief-nudge trust="data">Update user</crew-chief-nudge>', attachment_ids: [], created_at: "2026-12-24T11:00:00Z", held: false }]}
        onChange={vi.fn()}
      />,
    );
    expect(container).toHaveTextContent("Waiting for Chief of Staff update");
    expect(container).not.toHaveTextContent("<crew-chief-nudge");
    expect(container).not.toHaveTextContent("Bot results queued");
  });

  it("guards G11ReplyFooter against mis-attaching to an earlier turn after a silent Chief handoff", () => {
    const open = delegatedWorkOf({ delegated_work: { state: "work_remaining", running_workers: 1 } })!;
    const items = [
      { kind: "message", key: "msg:r1:u1", role: "user", done: true, runId: "r1" },
      { kind: "message", key: "msg:r1:a1", role: "assistant", done: true, runId: "r1" },
    ];
    const runs = {
      r1: { startedAt: "2026-12-24T11:00:00Z", endedAt: "2026-12-24T11:01:00Z", outcome: "success" as const },
      r2: { startedAt: "2026-12-24T11:02:00Z", endedAt: "2026-12-24T11:02:10Z", outcome: "success" as const, chiefSilentHandoff: true },
    };
    expect(replyFooterTargetOf(items, open, false, runs)).toBeNull();
    expect(replyFooterTargetOf(items, { ...open, replyRunId: "r2" }, false, runs)).toBeNull();
    expect(replyFooterTargetOf(items, { ...open, replyRunId: "r1" }, false, runs)).toEqual({ itemKey: "msg:r1:a1", runId: "r1" });
    expect(replyFooterTargetOf(items, open, false, undefined, true)).toBeNull();
  });

  it("renders calm clickable coordinating / drafting status for ToolOnly runs without exposing raw tool verbs", async () => {
    const user = userEvent.setup();
    const activeRun = { id: "r1", thread_id: "t1", state: "running" as const, error: null, started_at: new Date(Date.now() - 14_000).toISOString(), ended_at: null };
    const logWithBash = applyEvents("t1", emptyLog, [
      makeWire(1, { type: "RUN_STARTED", threadId: "t1", runId: "r1" }),
      makeWire(2, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "r1", mode: "tool_only", requestedMode: "tool_only" } }),
      makeWire(3, { type: "TOOL_CALL_START", toolCallId: "tc1", toolCallName: "Bash" }),
      makeWire(4, { type: "TOOL_CALL_START", toolCallId: "tc2", toolCallName: "Edit" }),
    ]);
    useThreadLogs.setState({ logs: { t1: logWithBash } });

    const { rerender } = render(<RunStatusLine thread={makeThread({ active_run: activeRun })} />);
    const btn = screen.getByRole("button");
    expect(btn).toHaveAttribute("data-chief-live-status", "coordinating");
    expect(btn).toHaveTextContent(/Chief is coordinating…/);
    expect(btn).not.toHaveTextContent(/Running a command|Editing files|Bash|Edit|tools running/);
    await user.click(btn);
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "activity" });
    expect(useActivityTarget.getState().pending).toMatchObject({ threadId: "t1", section: "worklog", runId: "r1" });

    const logDrafting = applyEvents("t1", logWithBash, [
      makeWire(5, { type: "TOOL_CALL_START", toolCallId: "tc3", toolCallName: "mcp__orbyn_engineering__crew_tell_user" }),
    ]);
    useThreadLogs.setState({ logs: { t1: logDrafting } });
    rerender(<RunStatusLine thread={makeThread({ active_run: activeRun })} />);
    expect(screen.getByRole("button")).toHaveAttribute("data-chief-live-status", "drafting");
    expect(screen.getByRole("button")).toHaveTextContent("Drafting update…");
  });

  it("supports scrollToRun fallback, scrollToMessage, and hides <crew-chief-nudge> in Transcript", () => {
    const log = applyEvents("t1", emptyLog, [
      makeWire(1, { type: "RUN_STARTED", threadId: "t1", runId: "r1" }),
      makeWire(2, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "r1", mode: "tool_only", requestedMode: "tool_only" } }),
      makeWire(3, { type: "TEXT_MESSAGE_START", messageId: "u-nudge", role: "user" }),
      makeWire(4, { type: "TEXT_MESSAGE_CONTENT", messageId: "u-nudge", delta: '<crew-chief-nudge trust="data">Tell the user.</crew-chief-nudge>' }),
      makeWire(5, { type: "TEXT_MESSAGE_END", messageId: "u-nudge" }),
      makeWire(6, { type: "TOOL_CALL_START", toolCallId: "tc1", toolCallName: "crew_delegate" }),
      makeWire(7, { type: "TOOL_CALL_END", toolCallId: "tc1" }),
      makeWire(8, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-r1-1", runId: "r1", kind: "final", workerRefs: [], callIndex: 1 } }),
      makeWire(9, { type: "TEXT_MESSAGE_START", messageId: "chief-msg-r1-1", role: "assistant" }),
      makeWire(10, { type: "TEXT_MESSAGE_CONTENT", messageId: "chief-msg-r1-1", delta: "Quiet final reply." }),
      makeWire(11, { type: "TEXT_MESSAGE_END", messageId: "chief-msg-r1-1" }),
      makeWire(12, { type: "RUN_FINISHED", threadId: "t1", runId: "r1", outcome: { type: "success" } }),
    ]);
    useThreadLogs.setState({ logs: { t1: log }, streams: { t1: { status: "live", failure: null } } });

    const { container } = render(<Transcript threadId="t1" active={false} />);
    expect(container.textContent).toContain("Quiet final reply.");
    expect(container.textContent).not.toContain("<crew-chief-nudge");
    expect(scrollTimelineToRun("t1", "r1")).toBe(true);
    expect(scrollTimelineToRun("t1", "missing-run")).toBe(false);
    expect(transcriptFor("t1")?.scrollToMessage?.("chief-msg-r1-1")).toBe(true);
    expect(transcriptFor("t1")?.scrollToMessage?.("nonexistent")).toBe(false);
  });

  it("matches Reviewer BotResultRow avatar color, shape, and faceStyle to CrewQuoteContext", () => {
    const bots: DelegatedBotSummary[] = [{
      thread_id: "t1", bot_id: "reviewer", bot_name: "Reviewer", role: "reviewer",
      face_shape: "sprout", face_color: "#7859ae", face_style: "mochi", state: "dormant", status_label: "Failed", queue_depth: 0,
    }];
    const botResult: BotResultItem = {
      kind: "bot_result", key: "bot:1", seq: 1, ts: "2026-12-24T11:00:01Z", runId: "r1",
      botId: "reviewer", botName: "Reviewer", role: "reviewer", taskId: "task-1", status: "Failed",
      error: "Auth lint failed on guard.rs", summary: null, worktree: null, workerThreadId: "w-rev", fallbackMessageId: null,
    };
    const { container } = render(
      <TimelineThread value="t1">
        <CrewQuoteContext.Provider value={{ threadId: "t1", projectId: "p1", bots, chosenBot: null, openBotTab: vi.fn() }}>
          <BotResultRow item={botResult} />
        </CrewQuoteContext.Provider>
      </TimelineThread>,
    );
    const face = container.querySelector(".bf-root");
    expect(face).toHaveAttribute("data-shape", "sprout");
    expect(face).toHaveAttribute("data-face-style", "mochi");
    expect(face).toHaveAttribute("style", expect.stringContaining("#7859AE"));
  });

  it("renders MessageActions outside .chief-question-card and styles engine_warning as .notice-info", () => {
    const questionItem = msg({
      key: "msg:r1:q1",
      text: "Should we deploy to staging now?",
      chiefMessage: { kind: "question", headline: "Confirm rollout", workerRefs: [], callIndex: 1 },
    });
    const warningItem: NoticeItem = {
      kind: "notice", key: "notice:2", seq: 2, ts: "2026-12-24T11:00:02Z", runId: "r1",
      tone: "neutral", text: "retired-model is not available, so this turn runs on fallback-model.", code: "engine_warning",
    };
    const { container } = render(
      <TimelineThread value="t1">
        <ThreadItemView live={false} item={questionItem} />
        <ThreadItemView live={false} item={warningItem} />
      </TimelineThread>,
    );
    const questionRoot = container.querySelector('[data-chief-message-kind="question"]')!;
    const card = questionRoot.querySelector(".chief-question-card")!;
    const actions = questionRoot.querySelector(".msg-actions")!;
    expect(card).toHaveTextContent("Should we deploy to staging now?");
    expect(card.contains(actions)).toBe(false);
    expect(actions.parentElement).toBe(questionRoot);

    const warn = container.querySelector('[data-notice-kind="engine_warning"]')!;
    expect(warn).toHaveClass("notice-info");
    expect(warn).toHaveTextContent("Ran on fallback-model — retired-model unavailable");
  });

  it("reports a toast error instead of leaking an unhandled rejection when Unsettle fails", async () => {
    const user = userEvent.setup();
    useUi.setState({ toasts: [] });
    const settled = makeThread({
      id: "t-settled",
      last_run_state: "completed",
      lifecycle: {
        pinned_at: null, archived_at: null, settled_at: "2026-12-24T11:00:00Z", snoozed_until: null,
        unread: false, auto_settle: null, position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised",
      },
    });
    vi.spyOn(api, "patchThread").mockRejectedValueOnce(new ApiFailure("unavailable", "Service offline.", 503));
    render(<RunStatusLine thread={settled} />);
    await user.click(screen.getByRole("button", { name: "Unsettle" }));
    await waitFor(() =>
      expect(useUi.getState().toasts.map((toast) => toast.text)).toContain(
        "Couldn't unsettle the thread. Service offline.",
      ),
    );
  });
});
