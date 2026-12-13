import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../api/types";
import * as origin from "../../api/origin";
import { useThreadLogs } from "../../product/state/threadLogs";
import { applyEvents, emptyLog } from "../../product/timeline/projection";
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
