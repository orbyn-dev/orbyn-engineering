import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../../api/types";
import * as origin from "../../../api/origin";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { SessionCheckpoint } from "./SessionCheckpoint";

const event = (seq: number, payload: AgUiEvent = { type: "RAW", source: null, event: "Private value" }): WireThreadEvent => ({
  seq, event: payload, thread_id: "t", run_id: "r", ts: new Date(1000 * seq).toISOString(),
});
const history = (...events: WireThreadEvent[]) => {
  act(() => useThreadLogs.setState({ logs: { t: applyEvents("t", emptyLog, events) } }));
};
afterEach(() => { vi.restoreAllMocks(); });

it("marks history explicitly, reports only later evidence and never stores its content", async () => {
  const user = userEvent.setup();
  history(event(1));
  const view = render(<SessionCheckpoint threadId="t" />);
  expect(Object.keys(localStorage).some((key) => key.startsWith("orbyn.session-checkpoint."))).toBe(false);
  await user.click(screen.getByRole("button", { name: "Set checkpoint" }));
  const key = Object.keys(localStorage).find((entry) => entry.startsWith("orbyn.session-checkpoint."))!;
  expect(JSON.parse(localStorage.getItem(key)!)).toEqual({ seq: 1, timestamp: 1000 });
  view.unmount();
  history(event(1),
    event(2, { type: "CUSTOM", name: "tool.finished", value: { toolCallId: "a", exitCode: 1 } }),
    event(3, { type: "CUSTOM", name: "tool.outcome", value: { toolCallId: "a", outcome: "failure" } }),
    event(4, { type: "ACTIVITY_SNAPSHOT", messageId: "d", activityType: "diff", content: [{ path: "private.csv" }], replace: null }),
    event(5, { type: "ACTIVITY_SNAPSHOT", messageId: "a", activityType: "approval", content: { id: "approval", state: "allowed" }, replace: null }),
    event(6, { type: "CUSTOM", name: "crew.bot_result", value: { taskId: "task", botId: "bot", status: "Done" } }),
    event(7, { type: "RUN_ERROR", message: "Private details", code: null }));
  render(<SessionCheckpoint threadId="t" />);
  for (const label of ["Run failed", "Failed calls · 1", "Files reported changed · 1", "Approval decisions · 1", "Crew reports · 1"]) {
    expect(screen.getByText(label)).toBeVisible();
  }
  expect(JSON.parse(localStorage.getItem(key)!)).toEqual({ seq: 1, timestamp: 1000 });
  await user.click(screen.getByRole("button", { name: "Update checkpoint" }));
  expect(screen.getByText(/No newer events/)).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Clear checkpoint" }));
  expect(localStorage.getItem(key)).toBeNull();
});

it("never reports a clean result for missing, discontinuous, replaced or rewound history", async () => {
  const user = userEvent.setup();
  render(<SessionCheckpoint threadId="t" />);
  expect(screen.getByText(/history isn’t available/)).toBeVisible();
  history(event(1));
  await user.click(screen.getByRole("button", { name: "Set checkpoint" }));
  for (const batch of [[event(2)], [event(1), event(3)], [{ ...event(1), ts: new Date(9000).toISOString() }],
    [event(1), event(2, { type: "CUSTOM", name: "thread.rewound", value: { through: 0 } })]]) {
    history(...batch);
    expect(screen.getByText(/History is incomplete/)).toBeVisible();
    expect(screen.queryByText(/No newer events/)).toBeNull();
  }
});

it("keeps services and threads separate and reports denied storage", async () => {
  const user = userEvent.setup();
  const service = vi.spyOn(origin, "serviceUrl").mockReturnValue("http://127.0.0.1:1234/");
  history(event(1));
  const view = render(<SessionCheckpoint threadId="t" />);
  await user.click(screen.getByRole("button", { name: "Set checkpoint" }));
  view.rerender(<SessionCheckpoint threadId="second" />);
  expect(screen.queryByText(/Last marked event/)).toBeNull();
  service.mockReturnValue("http://127.0.0.1:1235/");
  view.rerender(<SessionCheckpoint threadId="t" />);
  expect(screen.queryByText(/Last marked event/)).toBeNull();
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("Unavailable"); });
  await user.click(screen.getByRole("button", { name: "Set checkpoint" }));
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t save a checkpoint");
});

const startCall = (seq: number, run = "r") => ({
  ...event(seq, { type: "TOOL_CALL_START", toolCallId: "edit", toolCallName: "Edit" }), run_id: run,
});
const output = (seq: number, content: string, run = "r") => ({
  ...event(seq, { type: "TOOL_CALL_RESULT", toolCallId: "edit", messageId: "result-" + seq, role: "tool", content }), run_id: run,
});
const failed = (seq: number, run = "r") => ({
  ...event(seq, { type: "CUSTOM", name: "tool.outcome", value: { toolCallId: "edit", outcome: "failure" } }), run_id: run,
});
const runError = (seq: number, message: string) => event(seq, { type: "RUN_ERROR", message, code: null });
const review = (name: string) => screen.getByRole("button", { name });
const evidence = () => within(screen.getByRole("dialog", { name: "Activity evidence" }));

async function mark(...events: WireThreadEvent[]) {
  installMockFetch();
  history(...events);
  const user = userEvent.setup();
  render(<SessionCheckpoint threadId="t" />);
  await user.click(review("Set checkpoint"));
  return user;
}

it("reviews the original start before the checkpoint, deduplicates failure reports and separates reused call IDs across runs", async () => {
  const user = await mark(startCall(1), event(2));
  const log = [startCall(1), event(2), output(3, "Invoice date occurs twice."),
    event(4, { type: "CUSTOM", name: "tool.finished", value: { toolCallId: "edit", exitCode: 1 } }),
    failed(5), startCall(6, "retry"), output(7, "Export was replaced.", "retry"), failed(8, "retry")];
  history(...log, failed(8, "retry"));
  expect(screen.getByText("Failed calls · 2")).toBeVisible();
  expect(screen.getAllByRole("button", { name: /Review failed call/ })).toHaveLength(2);
  await user.click(review("Review failed call · Event 1"));
  const call = evidence().getByRole("region", { name: "Call evidence" });
  expect(call).toHaveTextContent("Invoice date occurs twice.");
  expect(call).not.toHaveTextContent("Export was replaced.");
  expect(evidence().queryByRole("button", { name: /Inspect stored item|Draft follow-up/ })).toBeNull();
  history(...log, runError(9, "Unrelated later error"));
  expect(evidence().getByRole("region", { name: "Call evidence" })).toHaveTextContent("Invoice date occurs twice.");
  await user.click(review("Back to Session"));
  await user.click(review("Review failed call · Event 6"));
  expect(evidence().getByRole("region", { name: "Call evidence" })).toHaveTextContent("Export was replaced.");
  expect(evidence().queryByText("Invoice date occurs twice.")).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("retains counts without linking missing, wrong-run or ambiguous starts and hides actions for partial histories", async () => {
  await mark(event(1));
  for (const events of [[failed(2)], [startCall(2, "other"), failed(3)], [startCall(2), startCall(3), failed(4)]]) {
    history(event(1), ...events);
    expect(screen.getByText("Failed calls · 1")).toBeVisible();
    expect(screen.queryByRole("button", { name: /Review failed call/ })).toBeNull();
  }
  for (const events of [[startCall(3), failed(4)], [startCall(2), failed(3), { ...event(4), thread_id: "other" }],
    [startCall(2), failed(3), event(4, { type: "CUSTOM", name: "thread.rewound", value: { through: 1 } })]]) {
    history(event(1), ...events);
    expect(screen.queryByRole("button", { name: /Review failed call/ })).toBeNull();
  }
});

it("drops open evidence on a rewind and returns to the checkpoint when its button is gone", async () => {
  const user = await mark(event(1));
  const log = [event(1), startCall(2), output(3, "Prior output"), failed(4)];
  history(...log);
  await user.click(review("Review failed call · Event 2"));
  expect(evidence().getByText("Prior output")).toBeVisible();
  history(...log, event(5, { type: "CUSTOM", name: "thread.rewound", value: { through: 1 } }));
  expect(evidence().getByText("This event is no longer available in the loaded history.")).toBeVisible();
  expect(evidence().queryByText("Prior output")).toBeNull();
  await user.click(review("Back to Session"));
  expect(screen.getByRole("region", { name: "Since you left" })).toHaveFocus();
  expect(wireWrites()).toEqual([]);
});

it("keeps run errors individually addressable beyond the first batch and refuses a different run at the same sequence", async () => {
  const user = await mark(event(1));
  const errors = Array.from({ length: 9 }, (_, index) => ({
    ...runError(index + 2, "Invoice error number " + index),
    run_id: "r-" + index,
  }));
  history(event(1), ...errors);
  expect(screen.getAllByRole("button", { name: /Review run error/ })).toHaveLength(8);
  await user.click(review("Show more failures"));
  await user.click(review("Review run error · Event 10"));
  expect(evidence().getByText("Invoice error number 8")).toBeVisible();
  expect(evidence().queryByText("Invoice error number 7")).toBeNull();
  history(event(1), ...errors.slice(0, 8), { ...runError(10, "Replacement run"), run_id: "replacement" });
  expect(evidence().getByText("This event is no longer available in the loaded history.")).toBeVisible();
  expect(evidence().queryByText(/Invoice error number 8|Replacement run/)).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("keeps counts without guessing across a gap before the marker or a missing run identity", async () => {
  await mark(startCall(1), event(3));
  history(startCall(1), event(3), failed(4), { ...runError(5, "Unattributed error"), run_id: null });
  expect(screen.getByText("Failed calls · 1")).toBeVisible();
  expect(screen.getByText("Run errors · 1")).toBeVisible();
  expect(screen.queryByRole("button", { name: /Review failed call|Review run error/ })).toBeNull();
});

it.each(["arguments", "result"])("rejects a replacement call with changed %s under the same event identity", async (change) => {
  const user = await mark(event(1));
  const args = (path: string) => event(3, { type: "TOOL_CALL_ARGS", toolCallId: "edit", delta: JSON.stringify({ path }) });
  history(event(1), startCall(2), args("folder/invoices.csv"), output(4, "Prior output"), failed(5));
  await user.click(review("Review failed call · Event 2"));
  expect(evidence().getByText("Prior output")).toBeVisible();
  history(event(1), startCall(2), args(change === "arguments" ? "other/invoices.csv" : "folder/invoices.csv"),
    output(4, change === "result" ? "Replacement output" : "Prior output"), failed(5));
  expect(evidence().getByRole("alert")).toHaveTextContent("This event is no longer available in the loaded history.");
  expect(evidence().queryByText(/Prior output|Replacement output/)).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("moves focus between Set checkpoint and Clear checkpoint when clicked while focused", async () => {
  const user = userEvent.setup();
  history(event(1));
  render(<SessionCheckpoint threadId="t" />);
  const setBtn = screen.getByRole("button", { name: "Set checkpoint" });
  setBtn.focus();
  await user.click(setBtn);
  const clearBtn = screen.getByRole("button", { name: "Clear checkpoint" });
  expect(clearBtn).toHaveFocus();
  await user.click(clearBtn);
  expect(screen.getByRole("button", { name: "Set checkpoint" })).toHaveFocus();
});
