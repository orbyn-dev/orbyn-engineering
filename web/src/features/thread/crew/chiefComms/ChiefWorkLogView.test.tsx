import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../../../api/types";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import { applyEvents, emptyLog } from "../../../../product/timeline/projection";
import { openActivityWorkLog, useActivityTarget } from "../../../panels/activity/activityTarget";
import { Transcript } from "../../Transcript";
import { registerTranscript } from "../../timeline/transcriptRegistry";
import { ChiefWorkLogView } from "./ChiefWorkLogView";

const wire = (seq: number, event: AgUiEvent, runId: string | null = "r2"): WireThreadEvent => ({
  seq, thread_id: "t1", run_id: runId, ts: `2026-12-24T11:42:${String(seq).padStart(2, "0")}Z`, event,
});

function buildSampleLog() {
  return applyEvents("t1", emptyLog, [
    wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "r1" }, "r1"),
    wire(2, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "r1", mode: "standard", requestedMode: "tool_only", downgradeReason: "engine_without_mcp" } }, "r1"),
    wire(3, { type: "TEXT_MESSAGE_START", messageId: "m-old", role: "assistant" }, "r1"),
    wire(4, { type: "TEXT_MESSAGE_CONTENT", messageId: "m-old", delta: "Legacy standard answer." }, "r1"),
    wire(5, { type: "TEXT_MESSAGE_END", messageId: "m-old" }, "r1"),
    wire(6, { type: "RUN_FINISHED", threadId: "t1", runId: "r1", outcome: { type: "success" } }, "r1"),
    wire(10, { type: "RUN_STARTED", threadId: "t1", runId: "r2" }, "r2"),
    wire(11, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "r2", mode: "tool_only", requestedMode: "tool_only" } }, "r2"),
    wire(12, { type: "CUSTOM", name: "chief.internal_text", value: { runId: "r2", internalMessageId: "int-1", seqChunk: 0, text: "Check callers of resolveSettings before delegating to Builder.", done: true, truncated: true } }, "r2"),
    wire(13, { type: "REASONING_MESSAGE_START", messageId: "rsn-1", role: "assistant" }, "r2"),
    wire(14, { type: "REASONING_MESSAGE_CONTENT", messageId: "rsn-1", delta: "Comparing local override precedence." }, "r2"),
    wire(15, { type: "REASONING_MESSAGE_END", messageId: "rsn-1" }, "r2"),
    wire(16, { type: "TOOL_CALL_START", toolCallId: "tc-sem", toolCallName: "sem_impact" }, "r2"),
    wire(17, { type: "TOOL_CALL_ARGS", toolCallId: "tc-sem", delta: '{"path":"src/settings.ts"}' }, "r2"),
    wire(18, { type: "TOOL_CALL_RESULT", toolCallId: "tc-sem", messageId: "tc-sem", content: "3 callers found", role: "tool" }, "r2"),
    wire(19, { type: "TOOL_CALL_START", toolCallId: "tc-fail", toolCallName: "Bash" }, "r2"),
    wire(20, { type: "TOOL_CALL_ARGS", toolCallId: "tc-fail", delta: '{"command":"npm test"}' }, "r2"),
    wire(21, { type: "CUSTOM", name: "tool.finished", value: { toolCallId: "tc-fail", exitCode: 1 } }, "r2"),
    wire(22, { type: "CUSTOM", name: "tool.outcome", value: { toolCallId: "tc-fail", outcome: "failure" } }, "r2"),
    wire(23, { type: "TOOL_CALL_RESULT", toolCallId: "tc-fail", messageId: "tc-fail", content: "1 test failed", role: "tool" }, "r2"),
    wire(24, { type: "TEXT_MESSAGE_START", messageId: "u-wake", role: "user" }, "r2"),
    wire(25, { type: "TEXT_MESSAGE_CONTENT", messageId: "u-wake", delta: '<crew-bot-results trust="data">Builder completed (42/42 tests)</crew-bot-results>' }, "r2"),
    wire(26, { type: "TEXT_MESSAGE_END", messageId: "u-wake" }, "r2"),
    wire(27, { type: "CUSTOM", name: "crew.bot_result", value: { botId: "builder", botName: "Builder", role: "builder", taskId: "task-1", status: "done", summary: "All 42 preference tests pass.", callerRunId: "r2" } }, null),
    wire(28, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-r2-1", runId: "r2", kind: "final", headline: "Preferences verified", workerRefs: ["builder"], callIndex: 1 } }, "r2"),
    wire(29, { type: "TEXT_MESSAGE_START", messageId: "chief-msg-r2-1", role: "assistant" }, "r2"),
    wire(30, { type: "TEXT_MESSAGE_CONTENT", messageId: "chief-msg-r2-1", delta: "Explicit local choices now survive team default syncs." }, "r2"),
    wire(31, { type: "TEXT_MESSAGE_END", messageId: "chief-msg-r2-1" }, "r2"),
    wire(32, { type: "RUN_FINISHED", threadId: "t1", runId: "r2", outcome: { type: "success" } }, "r2"),
  ]);
}

beforeEach(() => {
  useUi.setState({ panelOpen: true, panelTab: "activity", panelMaximized: false, messageReveal: null, timestampFormat: "24-hour" });
  useActivityTarget.setState({ pending: null, workLogTarget: null });
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
});

afterEach(() => vi.restoreAllMocks());

describe("ChiefWorkLogView", () => {
  it("shows empty state when no work log runs exist", () => {
    render(<ChiefWorkLogView threadId="t1" activeRunId={null} />);
    expect(screen.getByText("No work log yet")).toBeVisible();
  });

  it("renders per-run headers, private scratchpad with truncation badge, reasoning, tools, wakes, bot results, and comms", async () => {
    const user = userEvent.setup();
    useThreadLogs.setState({ logs: { t1: buildSampleLog() } });
    render(<ChiefWorkLogView threadId="t1" activeRunId={null} />);

    const run2 = screen.getByRole("region", { name: "Run #2" });
    expect(run2).toHaveAttribute("data-open", "true");
    expect(within(run2).queryByText("Tool-only comms")).toBeNull();
    expect(within(run2).getByText("Private scratchpad")).toBeVisible();
    expect(within(run2).getByText("Truncated at 256 KiB")).toBeVisible();
    expect(within(run2).getByText(/Check callers of resolveSettings/)).toBeVisible();
    expect(within(run2).getByText("Thought")).toBeVisible();
    expect(within(run2).getByText("<crew-bot-results>")).toBeVisible();
    expect(within(run2).getByText("Builder completed (42/42 tests)")).toBeVisible();
    expect(within(run2).getByText("Builder")).toBeVisible();
    expect(within(run2).getByText("All 42 preference tests pass.")).toBeVisible();
    expect(within(run2).getByText("Chief message")).toBeVisible();
    expect(within(run2).queryByText("crew_tell_user")).toBeNull();
    expect(within(run2).queryByText("chief.internal_text")).toBeNull();
    expect(within(run2).getByText("Final")).toBeVisible();
    expect(within(run2).getByText("Explicit local choices now survive team default syncs.")).toBeVisible();

    const run1 = screen.getByRole("region", { name: "Run #1" });
    expect(run1).toHaveAttribute("data-open", "false");
    expect(within(run1).getByText("Downgraded: engine lacks MCP")).toBeVisible();
    expect(within(run1).queryByText("Legacy standard answer.")).toBeNull();

    await user.click(within(run1).getByRole("button", { expanded: false }));
    expect(run1).toHaveAttribute("data-open", "true");
    expect(within(run1).getByText("Legacy standard answer.")).toBeVisible();
  });

  it("expands a targeted older run when openActivityWorkLog specifies its runId, clearing active filters", async () => {
    const user = userEvent.setup();
    useThreadLogs.setState({ logs: { t1: buildSampleLog() } });
    render(<ChiefWorkLogView threadId="t1" activeRunId={null} />);
    await user.click(screen.getByRole("radio", { name: "Scratchpad" }));
    await user.type(screen.getByRole("searchbox", { name: "Search work log" }), "resolveSettings");
    expect(screen.queryByRole("region", { name: "Run #1" })).toBeNull();

    act(() => openActivityWorkLog("t1", "r1"));
    expect(screen.getByRole("radio", { name: "All" })).toBeChecked();
    expect(screen.getByRole("searchbox", { name: "Search work log" })).toHaveValue("");
    const run1 = screen.getByRole("region", { name: "Run #1" });
    expect(run1).toHaveAttribute("data-open", "true");
    expect(within(run1).getByText("Legacy standard answer.")).toBeVisible();
  });

  it("filters entries across All, Scratchpad, Tools, Comms, Failures and search text", async () => {
    const user = userEvent.setup();
    useThreadLogs.setState({ logs: { t1: buildSampleLog() } });
    render(<ChiefWorkLogView threadId="t1" activeRunId={null} />);

    const filters = screen.getByRole("radiogroup", { name: "Work log filter" });
    expect(within(filters).getAllByRole("radio").map((r) => r.textContent)).toEqual(["All", "Scratchpad", "Tools", "Comms", "Failures"]);

    await user.click(within(filters).getByRole("radio", { name: "Scratchpad" }));
    expect(screen.getByText("Private scratchpad")).toBeVisible();
    expect(screen.getByText("Thought")).toBeVisible();
    expect(screen.queryByText("Chief message")).toBeNull();

    await user.click(within(filters).getByRole("radio", { name: "Comms" }));
    expect(screen.getByText("Chief message")).toBeVisible();
    expect(screen.queryByText("Private scratchpad")).toBeNull();

    await user.click(within(filters).getByRole("radio", { name: "Failures" }));
    expect(document.querySelector('[data-tool-name="Bash"]')).not.toBeNull();
    expect(document.querySelector('[data-tool-name="sem_impact"]')).toBeNull();

    await user.click(screen.getByRole("button", { name: "Clear filter" }));
    expect(within(filters).getByRole("radio", { name: "All" })).toBeChecked();

    const search = screen.getByRole("searchbox", { name: "Search work log" });
    await user.type(search, "resolveSettings");
    expect(screen.getByText("Private scratchpad")).toBeVisible();
    expect(screen.queryByText("Chief message")).toBeNull();

    await user.clear(search);
    await user.type(search, "no-such-string-xyz");
    expect(screen.getByText("Nothing matches this filter")).toBeVisible();
  });

  it("calls transcriptFor(threadId).scrollToMessage on Jump to chat, closes 390px phone sheet, and matches Transcript keys", async () => {
    const user = userEvent.setup();
    useThreadLogs.setState({ logs: { t1: buildSampleLog() }, streams: { t1: { status: "live", failure: null } } });

    const scrollToMessage = vi.fn().mockReturnValue(true);
    const unregister = registerTranscript("t1", { entries: () => [], root: () => null, reveal: async () => null, scrollToMessage });
    const view = render(<ChiefWorkLogView threadId="t1" activeRunId={null} />);
    await user.click(screen.getByRole("button", { name: /Jump to chat/ }));
    expect(scrollToMessage).toHaveBeenCalledExactlyOnceWith("r2:chief-msg-r2-1");
    expect(useUi.getState().panelOpen).toBe(true);
    view.unmount();

    // At 390px phone width (sheet mode), Jump to chat closes the sheet so the highlighted chat message is visible.
    const origMatchMedia = window.matchMedia;
    vi.stubGlobal("matchMedia", vi.fn((query: string) => ({
      matches: query.includes("max-width: 599px") || query.includes("max-width: 899px"),
      media: query, onchange: null, addEventListener: vi.fn(), removeEventListener: vi.fn(), dispatchEvent: vi.fn(),
    })));
    try {
      const phoneView = render(<ChiefWorkLogView threadId="t1" activeRunId={null} />);
      await user.click(screen.getByRole("button", { name: /Jump to chat/ }));
      expect(useUi.getState().panelOpen).toBe(false);
      phoneView.unmount();
    } finally {
      vi.stubGlobal("matchMedia", origMatchMedia);
      unregister();
    }

    useUi.setState({ panelOpen: true, panelTab: "activity", messageReveal: null });
    render(<><Transcript threadId="t1" active={false} /><ChiefWorkLogView threadId="t1" activeRunId={null} /></>);
    await user.click(screen.getByRole("button", { name: /Jump to chat/ }));
    expect(useUi.getState().messageReveal).toBeNull();
  });

  it("labels promoted fallback entries honestly, drops rewound/post-terminal silent handoffs, and groups forked runs", () => {
    const log = applyEvents("t1", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "r-rw" }, "r-rw"),
      wire(2, { type: "CUSTOM", name: "crew.chief_silent_handoff", value: { runId: "r-rw", delegatedBots: ["GhostBot"] } }, "r-rw"),
      wire(3, { type: "RUN_FINISHED", threadId: "t1", runId: "r-rw", outcome: { type: "success" } }, "r-rw"),
      wire(4, { type: "CUSTOM", name: "thread.rewound", value: { through: 0, native: false } }, null),
      wire(5, { type: "RUN_STARTED", threadId: "t1", runId: "r-fb" }, "r-fb"),
      wire(6, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "r-fb", mode: "tool_only", requestedMode: "tool_only" } }, "r-fb"),
      wire(7, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-r-fb-0", runId: "r-fb", kind: "fallback", fallbackReason: "omitted_comms_tool", workerRefs: [], callIndex: 0 } }, "r-fb"),
      wire(8, { type: "TEXT_MESSAGE_START", messageId: "chief-msg-r-fb-0", role: "assistant" }, "r-fb"),
      wire(9, { type: "TEXT_MESSAGE_CONTENT", messageId: "chief-msg-r-fb-0", delta: "Promoted work log answer." }, "r-fb"),
      wire(10, { type: "TEXT_MESSAGE_END", messageId: "chief-msg-r-fb-0" }, "r-fb"),
      wire(11, { type: "RUN_FINISHED", threadId: "t1", runId: "r-fb", outcome: { type: "success" } }, "r-fb"),
      wire(12, { type: "CUSTOM", name: "crew.chief_silent_handoff", value: { runId: "r-fb", delegatedBots: ["LateBot"] } }, "r-fb"),
    ]);
    useThreadLogs.setState({ logs: { t1: log } });
    const first = render(<ChiefWorkLogView threadId="t1" activeRunId={null} />);
    expect(screen.queryByText(/GhostBot|LateBot/)).toBeNull();
    const commsCard = document.querySelector('[data-worklog-entry="comms"]')!;
    expect(commsCard).not.toHaveAttribute("data-tool-name", "crew_tell_user");
    expect(within(commsCard as HTMLElement).getByText("Fallback")).toBeVisible();
    expect(within(commsCard as HTMLElement).getByText("Promoted fallback")).toBeVisible();
    first.unmount();

    // Forked thread: all wire events carry run_id: null; implicitRunId groups scratchpad & comms under orig-r1.
    const forkedLog = applyEvents("t1", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "orig-r1" }, null),
      wire(2, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "orig-r1", mode: "tool_only", requestedMode: "tool_only" } }, null),
      wire(3, { type: "CUSTOM", name: "chief.internal_text", value: { runId: "orig-r1", internalMessageId: "fi-1", seqChunk: 0, text: "Forked private thought.", done: true } }, null),
      wire(4, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-orig-1", runId: "orig-r1", kind: "final", workerRefs: [], callIndex: 1 } }, null),
      wire(5, { type: "TEXT_MESSAGE_START", messageId: "chief-msg-orig-1", role: "assistant" }, null),
      wire(6, { type: "TEXT_MESSAGE_CONTENT", messageId: "chief-msg-orig-1", delta: "Forked final reply." }, null),
      wire(7, { type: "TEXT_MESSAGE_END", messageId: "chief-msg-orig-1" }, null),
      wire(8, { type: "RUN_FINISHED", threadId: "t1", runId: "orig-r1", outcome: { type: "success" } }, null),
    ]);
    useThreadLogs.setState({ logs: { t1: forkedLog } });
    render(<ChiefWorkLogView threadId="t1" activeRunId={null} />);
    const forkedRun = screen.getByRole("region", { name: "Run #1" });
    expect(forkedRun).toHaveAttribute("data-worklog-run", "orig-r1");
    expect(within(forkedRun).queryByText("Tool-only comms")).toBeNull();
    expect(within(forkedRun).getByText("Forked private thought.")).toBeVisible();
    expect(within(forkedRun).getByText("Forked final reply.")).toBeVisible();
  });

  it("shows MCP bridge downgrade and silent handoff badges cleanly", () => {
    const log = applyEvents("t1", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "r-bridge" }, "r-bridge"),
      wire(2, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "r-bridge", mode: "standard", requestedMode: "tool_only", downgradeReason: "mcp_bridge_unavailable" } }, "r-bridge"),
      wire(3, { type: "CUSTOM", name: "crew.chief_silent_handoff", value: { runId: "r-bridge", delegatedBots: ["Builder", "Reviewer"], activeWorkers: 2, pendingWakeBatches: 0 } }, "r-bridge"),
      wire(4, { type: "RUN_FINISHED", threadId: "t1", runId: "r-bridge", outcome: { type: "success" } }, "r-bridge"),
    ]);
    useThreadLogs.setState({ logs: { t1: log } });
    render(<ChiefWorkLogView threadId="t1" activeRunId={null} />);
    expect(screen.getByText("Downgraded: MCP bridge unavailable")).toBeVisible();
    expect(screen.getAllByText("Silent handoff").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText(/Delegated to Builder, Reviewer/)).toBeVisible();
  });

  it("restores focus when Clear filter unmounts after being activated while focused", async () => {
    const user = userEvent.setup();
    const log = applyEvents("t1", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t1", runId: "r1" }, "r1"),
      wire(2, { type: "CUSTOM", name: "crew.chief_silent_handoff", value: { runId: "r1", delegatedBots: ["Builder"], activeWorkers: 1, pendingWakeBatches: 0 } }, "r1"),
      wire(3, { type: "RUN_FINISHED", threadId: "t1", runId: "r1", outcome: { type: "success" } }, "r1"),
    ]);
    useThreadLogs.setState({ logs: { t1: log } });
    render(<ChiefWorkLogView threadId="t1" activeRunId={null} />);
    await user.type(screen.getByRole("searchbox", { name: "Search work log" }), "alpha");
    const clearBtn = screen.getByRole("button", { name: "Clear filter" });
    clearBtn.focus();
    await user.click(clearBtn);
    expect(screen.getByRole("searchbox", { name: "Search work log" })).toHaveFocus();
  });
});
