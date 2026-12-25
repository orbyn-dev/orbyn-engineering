import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { EngineStatus, Run, Thread, WireThreadEvent } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useModelStore } from "../../../product/state/modelStore";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { engines as mockEngines } from "../../../../mock/fixtures";
import { Transcript } from "../Transcript";
import { ThreadErrorBanner } from "../banners/ThreadBanners";
import { Composer } from "../composer/Composer";
import { installComposerTransport, jsonResponse } from "../composer/support/composerTransport";
import { ORBYN_HARNESS_ENGINE_ID } from "./harnessStatus";

const mockEnginesWithoutHarness = mockEngines.filter((engine) => engine.id !== ORBYN_HARNESS_ENGINE_ID);

const harnessEngine: EngineStatus = {
  ...mockEngines[0]!,
  id: ORBYN_HARNESS_ENGINE_ID,
  name: "Orbyn Harness (Read-only Beta)",
  tier: "native",
  installed: true,
  auth: "logged_in",
  problem: null,
  version: null,
  capabilities: {
    ...mockEngines[0]!.capabilities,
    streaming: true,
    steer: false,
    approvals: false,
    goal_control: false,
    decline_feedback: false,
  },
};

const baseThread: Thread = {
  id: "t-stream",
  project_id: "p1",
  title: "Harness stream",
  engine: ORBYN_HARNESS_ENGINE_ID,
  model: "qwen2.5-coder:7b",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

const wire = (seq: number, event: WireThreadEvent["event"], runId = "r1"): WireThreadEvent => ({
  seq,
  thread_id: baseThread.id,
  run_id: runId,
  ts: `2026-01-01T00:00:${String(seq).padStart(2, "0")}Z`,
  event,
});

describe("Orbyn Harness stream, tools, reconnect deduplication, failure/retry, stop, and disabled history", () => {
  beforeEach(() => {
    useComposerChips.setState({ chips: {}, reviewDrafts: {} });
    useModelStore.setState(useModelStore.getInitialState(), true);
    useUi.setState({ drafts: {} });
    useThreadLogs.setState({ logs: {}, streams: {}, prompts: {}, diffVersion: {}, queueVersion: {} });
    useWorkspace.setState({
      threads: { [baseThread.id]: baseThread },
      engines: { data: [...mockEnginesWithoutHarness, harnessEngine], error: null, loading: false },
      approvals: { data: [], error: null, loading: false },
    });
  });

  it("renders streamed text, scoped read_file & search tools, tool denial, and deduplicates reconnected events by seq", async () => {
    const initialBatch: WireThreadEvent[] = [
      wire(1, { type: "RUN_STARTED", threadId: baseThread.id, runId: "r1" }),
      wire(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
      wire(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Inspect README.md" }),
      wire(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
      wire(5, { type: "TOOL_CALL_START", toolCallId: "tc-read", toolCallName: "read_file" }),
      wire(6, { type: "TOOL_CALL_ARGS", toolCallId: "tc-read", delta: '{"path":"README.md"}' }),
      wire(7, { type: "TOOL_CALL_END", toolCallId: "tc-read" }),
      wire(8, { type: "TOOL_CALL_RESULT", toolCallId: "tc-read", messageId: "tr-read", role: "tool", content: "# Orbyn Harness" }),
      wire(9, { type: "TOOL_CALL_START", toolCallId: "tc-search", toolCallName: "search" }),
      wire(10, { type: "TOOL_CALL_ARGS", toolCallId: "tc-search", delta: '{"query":"read_file"}' }),
      wire(11, { type: "TOOL_CALL_END", toolCallId: "tc-search" }),
      wire(12, { type: "TOOL_CALL_RESULT", toolCallId: "tc-search", messageId: "tr-search", role: "tool", content: "Error: tool denied in read-only mode" }),
      wire(13, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
      wire(14, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "Checked README.md. " }),
    ];

    act(() => {
      useThreadLogs.getState().ingest(baseThread.id, initialBatch);
    });

    // Simulate SSE reconnect replaying overlapping seq 12..14 plus fresh seq 15..17.
    const reconnectBatch: WireThreadEvent[] = [
      initialBatch[11]!,
      initialBatch[12]!,
      initialBatch[13]!,
      wire(15, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "Summary complete." }),
      wire(16, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
      wire(17, { type: "RUN_FINISHED", threadId: baseThread.id, runId: "r1", outcome: "completed" }),
    ];

    act(() => {
      useThreadLogs.getState().ingest(baseThread.id, reconnectBatch);
    });

    const log = useThreadLogs.getState().logs[baseThread.id]!;
    expect(log.lastSeq).toBe(17);
    const assistantMessages = log.items.filter(
      (item): item is Extract<typeof item, { kind: "message" }> => item.kind === "message" && item.role === "assistant",
    );
    expect(assistantMessages).toHaveLength(1);
    expect(assistantMessages[0]!.text).toBe("Checked README.md. Summary complete.");
    const toolItems = log.items.filter((item) => item.kind === "tool");
    expect(toolItems).toHaveLength(2);

    render(<Transcript threadId={baseThread.id} active={false} />);

    expect(screen.getByText("Inspect README.md")).toBeInTheDocument();
    expect(screen.getByText("Checked README.md. Summary complete.")).toBeInTheDocument();
    expect(screen.getAllByText(/Checked README\.md\./)).toHaveLength(1);

    const summaryToggle = screen.getByRole("button", { name: /2 tool calls/i });
    await userEvent.click(summaryToggle);
    const activity = screen.getByRole("region", { name: "Activity" });
    expect(activity.textContent).toContain("README.md");
    expect(activity.textContent).toContain("read_file");

    const searchRow = within(activity).getByRole("button", { name: /read_file/i });
    await userEvent.click(searchRow);
    expect(within(activity).getByText(/Error: tool denied in read-only mode/i)).toBeInTheDocument();
  });

  it("renders failure banner with Retry when enabled and hides Retry when orbyn-harness is disabled", async () => {
    const failedThread: Thread = { ...baseThread, last_run_state: "failed" };
    const transport = installComposerTransport({ threads: { [baseThread.id]: failedThread } });
    useWorkspace.setState({
      threads: { [baseThread.id]: failedThread },
      engines: { data: [...mockEnginesWithoutHarness, harnessEngine], error: null, loading: false },
    });

    act(() => {
      useThreadLogs.getState().ingest(baseThread.id, [
        wire(1, { type: "RUN_STARTED", threadId: baseThread.id, runId: "r1" }),
        wire(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
        wire(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Check status" }),
        wire(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
        wire(5, { type: "RUN_ERROR", message: "Local endpoint timed out.", code: "engine_failed" }),
      ]);
    });

    const { rerender } = render(<ThreadErrorBanner thread={failedThread} />);
    expect(screen.getByRole("alert")).toHaveTextContent("Local endpoint timed out.");
    const retryButton = screen.getByRole("button", { name: "Retry" });
    await userEvent.click(retryButton);
    await waitFor(() => expect(transport.requestsFor("POST", `/api/threads/${baseThread.id}/runs`)).toHaveLength(1));

    // Disable orbyn-harness: error stays readable, Retry is hidden, Provider settings button is offered.
    act(() => {
      useWorkspace.setState({
        engines: { data: mockEnginesWithoutHarness, error: null, loading: false },
      });
    });
    rerender(<ThreadErrorBanner thread={failedThread} />);
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open provider settings" })).toBeInTheDocument();
  });

  it("stops an active orbyn-harness run when Stop is clicked", async () => {
    const activeRun = { id: "r-active", state: "running" } as Run;
    const runningThread: Thread = { ...baseThread, active_run: activeRun };
    const transport = installComposerTransport({ threads: { [baseThread.id]: runningThread }, run: activeRun });
    transport.handle("GET", "/api/harness/effective-model", () =>
      jsonResponse({ scope: { kind: "project", project_id: "p1" }, effective: null }),
    );
    transport.handle("GET", "/api/harness/profiles", () => jsonResponse({ profiles: [] }));

    render(<Composer thread={runningThread} engine={harnessEngine} showContext />);

    const stopButton = screen.getByRole("button", { name: "Stop" });
    await userEvent.click(stopButton);
    await waitFor(() => expect(transport.requestsFor("POST", `/api/runs/${activeRun.id}/cancel`)).toHaveLength(1));
  });

  it("keeps existing orbyn-harness transcript readable without converting when disabled", () => {
    act(() => {
      useWorkspace.setState({
        engines: { data: mockEnginesWithoutHarness, error: null, loading: false },
      });
      useThreadLogs.getState().ingest(baseThread.id, [
        wire(1, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
        wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Previous question" }),
        wire(3, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
        wire(4, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
        wire(5, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "Previous harness answer" }),
        wire(6, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
      ]);
    });

    render(<Transcript threadId={baseThread.id} active={false} />);
    expect(screen.getByText("Previous question")).toBeInTheDocument();
    expect(screen.getByText("Previous harness answer")).toBeInTheDocument();
    expect(useWorkspace.getState().threads[baseThread.id]?.engine).toBe(ORBYN_HARNESS_ENGINE_ID);
  });
});
