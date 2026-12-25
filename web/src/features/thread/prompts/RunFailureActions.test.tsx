import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import type { AgUiEvent, EngineStatus, Thread, WireThreadEvent } from "../../../api/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { ThreadItemView } from "../timeline/items";
import { TimelineThread } from "../timeline/timelineThread";

const HOST_STOPPED = "The engine host stopped. Your work in the project is kept; send your message again.";
const START_FAILED = "The engine host is unavailable: the engine host closed its output";

const wire = (seq: number, event: AgUiEvent): WireThreadEvent => ({
  seq, thread_id: "t", run_id: "r", ts: "2026-11-01T00:00:00Z", event,
});
const prompt = [
  wire(1, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
  wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Find out why login sends people back to /home." }),
  wire(3, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
];
const thread = (engine: string): Thread => ({ id: "t", project_id: "p", title: "Failed", engine, model: null, cwd: "/fixture",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: "failed", created_at: "", updated_at: "" });
const engineOf = (id: string) => ({ id, name: id === "claude" ? "Claude Code" : "Codex", installed: true, auth: "logged_in", capabilities: { managed: true } }) as EngineStatus;

function show(message: string, code: string | null, engine = "claude") {
  const log = applyEvents("t", emptyLog, [...prompt, wire(9, { type: "RUN_ERROR", message, code })]);
  const failure = log.items.findLast((item) => item.kind === "notice");
  if (!failure) throw new Error("no failure item");
  useThreadLogs.setState({ logs: { t: log } });
  useWorkspace.setState({
    threads: { t: thread(engine) },
    engines: { data: [engineOf(engine)], error: null, loading: false },
  });
  render(<TimelineThread value="t"><ThreadItemView item={failure} live={false} /></TimelineThread>);
}

afterEach(cleanup);

it("shows Claude host-stopped and start failures as ordinary failures without an SDK path switch", () => {
  show(HOST_STOPPED, "engine_host_stopped");
  expect(screen.getByText(HOST_STOPPED)).toBeVisible();
  expect(screen.queryByRole("button", { name: /Claude \(CLI\)|Claude \(SDK\)|Switch to Claude|Try again/ })).toBeNull();
  cleanup();
  show(START_FAILED, "engine_unavailable");
  expect(screen.getByText(START_FAILED)).toBeVisible();
  expect(screen.queryByRole("button", { name: /Claude \(CLI\)|Claude \(SDK\)|Switch to Claude/ })).toBeNull();
});
