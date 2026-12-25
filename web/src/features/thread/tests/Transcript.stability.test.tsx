import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Thread } from "../../../api/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { Transcript } from "../Transcript";

const makeThread = (id: string, title = id): Thread => ({
  id, project_id: "p1", title, engine: "codex", model: null, cwd: "/repo",
  worktree: null, skill_profile: null, scratch: false, active_run: null,
  last_run_state: null, created_at: "2026-11-01T00:00:00Z", updated_at: "2026-11-01T00:00:00Z",
});

afterEach(() => {
  useWorkspace.setState({ threads: {} });
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
});

describe("Transcript memoized derivation stability", () => {
  it("renders assistant replies without copying items and ignores unrelated thread updates", () => {
    const log = applyEvents("t-stable", emptyLog, [
      { seq: 1, thread_id: "t-stable", run_id: "r1", ts: "2026-11-01T00:00:00Z", event: { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" } },
      { seq: 2, thread_id: "t-stable", run_id: "r1", ts: "2026-11-01T00:00:00Z", event: { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Hello" } },
      { seq: 3, thread_id: "t-stable", run_id: "r1", ts: "2026-11-01T00:00:00Z", event: { type: "TEXT_MESSAGE_END", messageId: "u1" } },
      { seq: 4, thread_id: "t-stable", run_id: "r1", ts: "2026-11-01T00:00:01Z", event: { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" } },
      { seq: 5, thread_id: "t-stable", run_id: "r1", ts: "2026-11-01T00:00:01Z", event: { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "Stable reply" } },
      { seq: 6, thread_id: "t-stable", run_id: "r1", ts: "2026-11-01T00:00:01Z", event: { type: "TEXT_MESSAGE_END", messageId: "a1" } },
    ]);
    useWorkspace.setState({ threads: { "t-stable": makeThread("t-stable"), "t-other": makeThread("t-other") } });
    useThreadLogs.setState({ logs: { "t-stable": log } });
    render(<Transcript threadId="t-stable" active={false} />);
    expect(screen.getByText("Stable reply")).toBeInTheDocument();
    act(() => { useWorkspace.getState().putThread(makeThread("t-other", "Changed elsewhere")); });
    expect(screen.getByText("Stable reply")).toBeInTheDocument();
  });
});
