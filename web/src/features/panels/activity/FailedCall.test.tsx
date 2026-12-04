import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { emptyLog } from "../../../product/timeline/projection";
import type { ThreadItem, TimelineEntry } from "../../../product/timeline/types";
import { ActivityPanel } from "./ActivityPanel";

const LOG = '✗ e2e/login.spec.ts › returns to the page after sign-in\nExpected "/settings", received "/home"\n1 failed | 47 passed (48)';
const tool = (id: string, over: Partial<Extract<ThreadItem, { kind: "tool" }>>): ThreadItem => ({
  kind: "tool", key: `tool:r:${id}`, callId: id, seq: Number(id), runId: "r", ts: "2026-11-08T10:00:00Z", name: "Bash",
  args: JSON.stringify({ command: "npm test" }), output: "", result: "ok", done: true, endedAt: "2026-11-08T10:00:38Z", exitCode: 0, ...over,
});
const entry = (id: string): TimelineEntry => ({ seq: Number(id), ts: "2026-11-08T10:00:00Z", label: "Tool: Bash", detail: null, tone: "neutral", call: `tool:r:${id}` });
const load = (items: ThreadItem[]) =>
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, t: { ...emptyLog, items, timeline: items.map((item) => entry(String(item.seq))) } } }));

beforeEach(() => {
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  useComposerChips.setState({ chips: {} });
  useUi.setState({ toasts: [] } as never);
});

it("x-activity-failed: a failed call is red with its time and exit code, and its log is open beneath it", () => {
  load([tool("1", {}), tool("2", { exitCode: 1, result: LOG })]);
  render(<ActivityPanel threadId="t" />);
  const failed = screen.getByRole("group", { name: "Failed: npm test" });
  expect(failed).toHaveTextContent("38s · exit 1");
  expect(failed).toHaveTextContent('Expected "/settings", received "/home"');
  expect(failed.closest("li")).toHaveAttribute("data-tone", "error");
  expect(screen.getAllByRole("group")).toHaveLength(1);
});

it("x-activity-failed: a call that succeeded shows no log or actions", () => {
  load([tool("1", {})]);
  render(<ActivityPanel threadId="t" />);
  expect(screen.queryByRole("button", { name: "Copy log" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Send to the agent" })).toBeNull();
});

it("x-activity-failed: Copy log puts the log on the clipboard", async () => {
  const user = userEvent.setup();
  load([tool("2", { exitCode: 1, result: LOG })]);
  render(<ActivityPanel threadId="t" />);
  const writeText = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
  await user.click(screen.getByRole("button", { name: "Copy log" }));
  expect(writeText).toHaveBeenCalledWith(LOG);
});

it("x-activity-failed: Send to the agent adds the log to the next message with its exit code", async () => {
  const user = userEvent.setup();
  load([tool("2", { exitCode: 1, output: LOG, result: null, done: true })]);
  render(<ActivityPanel threadId="t" />);
  await user.click(within(screen.getByRole("group", { name: "Failed: npm test" })).getByRole("button", { name: "Send to the agent" }));
  expect(useComposerChips.getState().chips["t"]).toEqual([expect.objectContaining({ kind: "terminal", output: LOG, exitCode: 1, command: "npm test" })]);
});

it("x-activity-failed: shows the streamed output when the final result is empty", () => {
  load([tool("2", { exitCode: 1, output: "command failed\n", result: "" })]);
  render(<ActivityPanel threadId="t" />);
  expect(screen.getByRole("group", { name: "Failed: npm test" })).toHaveTextContent("command failed");
  expect(screen.getByRole("button", { name: "Copy log" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Send to the agent" })).toBeInTheDocument();
});
