import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import type { JsonValue, WireThreadEvent } from "../../../api/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { ActivityPanel } from "./ActivityPanel";
import { activityRows, filterActivity, summarizeActivity } from "./activityView";

const id = "t-done";
const thread = threads().find((item) => item.id === id)!;
const stamp = { plan_id: "private-plan-id", revision: 2, attempt: 1, constraints_masked: false };
const prepared = "session_plan.prepared";
const included = "session_plan.included";
function event(seq: number, name: string, value: JsonValue = stamp, run = "run-a"): WireThreadEvent {
  return { thread_id: id, run_id: run, seq, ts: "2026-12-13T08:00:00Z", event: { type: "CUSTOM", name, value } };
}
const rows = (...events: WireThreadEvent[]) => activityRows(applyEvents(id, emptyLog, events), id);

beforeEach(() => {
  useWorkspace.setState({ threads: { [id]: thread }, projects: { data: projects, loading: false, error: null } });
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
});

it("matches only one run and attempt, even when earlier events arrive later", () => {
  const retry = { ...stamp, attempt: 2, constraints_masked: true };
  const partial = applyEvents(id, emptyLog, [event(6, included, retry), event(10, prepared, stamp, "run-b")]);
  expect(activityRows(partial, id).map((row) => row.entry.detail)).toEqual([
    "Attempt 2 · Inclusion unconfirmed", "Attempt 1 · Inclusion unconfirmed",
  ]);
  expect(activityRows(partial, id)[0]?.label).toBe("Plan revision 2 · Incomplete receipt");
  const log = applyEvents(id, partial, [event(2, prepared), event(4, prepared, retry)]);
  const all = activityRows(log, id);
  expect(all.map((row) => [row.runId, row.entry.seq, row.label])).toEqual([
    ["run-a", 2, "Plan revision 2 · Prepared"], ["run-a", 6, "Plan revision 2 · Included"], ["run-b", 10, "Plan revision 2 · Prepared"],
  ]);
  expect(summarizeActivity(all)).toEqual({ count: 0, span: null });
  expect(filterActivity(all, "failures")).toEqual([]);
  expect(filterActivity(all, "all", "constraints masked")).toHaveLength(1);
  expect(JSON.stringify(all)).not.toContain(stamp.plan_id);
  expect(activityRows(log)).toEqual([]);
});

it("rejects malformed, foreign, ambiguous and rewound receipts", () => {
  expect(rows(
    { ...event(1, included), thread_id: "other" }, { ...event(2, included), run_id: null },
    event(3, included, { ...stamp, constraints_masked: "yes" }), event(4, included, { ...stamp, revision: -1 }),
    event(5, included, { ...stamp, attempt: 3 }), event(6, included, { ...stamp, plan_id: "" }),
    event(7, prepared), event(8, included, { ...stamp, revision: 3 }),
  )).toEqual([]);
  expect(rows(event(1, included), event(2, prepared))).toEqual([]);
  expect(rows(event(1, prepared), event(2, included, stamp, "run-b")).some((row) => row.receipt?.status === "Included")).toBe(false);
  const after = rows(event(1, prepared), event(2, included), event(3, "thread.rewound", { through: 1 }));
  expect(after.filter((row) => row.receipt).map((row) => row.label)).toEqual(["Plan revision 2 · Prepared"]);
});

it("eng2-plan-receipt: explains adapter startup without showing the plan or implying verification", async () => {
  const user = userEvent.setup();
  const retry = { ...stamp, attempt: 2, constraints_masked: true };
  useThreadLogs.setState({ logs: { [id]: applyEvents(id, emptyLog, [
    event(8, prepared), event(9, prepared, retry), event(10, included, { ...retry, constraints: "never display this" }),
  ]) } });
  render(<ActivityPanel threadId={id} />);
  const list = within(screen.getByRole("list"));
  await user.click(list.getAllByText("Plan receipt")[0]!);
  expect(list.getByText("Attempt 2 · Constraints masked")).toBeVisible();
  expect(list.getByText(/The adapter started with this plan revision/)).toHaveTextContent("does not confirm model understanding or verification");
  await user.click(list.getAllByText("Plan receipt")[1]!);
  expect(list.getByText(/No adapter start is confirmed/)).toBeVisible();
  expect(list.getByText("No constraints masked")).toBeVisible();
  expect(document.body).not.toHaveTextContent(/never display this|private-plan-id|run-a/);
  act(() => useWorkspace.setState({ projects: { data: projects.map((project) => ({ ...project, trusted: false })), error: null, loading: false } }));
  expect(screen.queryByText(/Plan revision/)).toBeNull();
});

it.each([{ imported_at: "2026-12-01" }, { source: "orbyn-transcript" }, { project_removed: true }])(
  "hides plan receipts on imported and removed threads (%o)", (fields) => {
    useWorkspace.setState({ threads: { [id]: { ...thread, ...fields } } });
    useThreadLogs.setState({ logs: { [id]: applyEvents(id, emptyLog, [event(1, included)]) } });
    render(<ActivityPanel threadId={id} />);
    expect(screen.queryByText(/Plan revision/)).toBeNull();
  },
);
