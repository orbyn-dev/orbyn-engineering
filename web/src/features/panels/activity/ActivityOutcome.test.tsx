import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { useWorkspace } from "../../../product/state/workspace";
import { invoiceOutcomeLog, threads } from "../../../../mock/fixtures";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { ActivityPanel } from "./ActivityPanel";

const log = applyEvents("t-done", emptyLog, invoiceOutcomeLog());
const open = () => render(<div className="tabpanel" role="tabpanel"><ActivityPanel threadId="t-done" /></div>);
const button = (name: string) => screen.getByRole("button", { name });
const title = "Read · invoices.csv × 3";

beforeEach(() => {
  useWorkspace.setState({ threads: {} });
  useThreadLogs.setState({ logs: { "t-done": log }, streams: {} });
});

it("expands original read attempts only in Overview, without combining failures across runs", async () => {
  const user = userEvent.setup();
  open();
  expect(screen.getByText("Latest run · Finished")).toBeVisible();
  expect(screen.getByText("534")).toBeVisible();
  expect(screen.getByText("4h 31m")).toBeVisible();
  expect(screen.getByText("2 recorded failures · Recovery unknown")).toBeVisible();
  await user.click(button(title));
  const group = within(button(title).closest("li")!);
  expect(group.getAllByText("Read invoices.csv")).toHaveLength(3);
  expect(group.getAllByText("Show details")).toHaveLength(3);
  await user.click(group.getAllByText("Show details")[0]!);
  expect(group.getByRole("region", { name: "Call evidence" })).toBeVisible();
  await user.click(button("All events"));
  expect(screen.queryByRole("button", { name: title })).toBeNull();
  expect(screen.getAllByText("Read invoices.csv")).toHaveLength(3);
  await user.click(button("Overview"));
  await user.click(screen.getByLabelText("Activity scope"));
  await user.click(screen.getByRole("option", { name: "This run" }));
  expect(screen.getByText("This run · Finished")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Review failures" })).toBeNull();
  expect(screen.getByText("3")).toBeVisible();
});

it("reviews both scoped failures then restores prior search, filter, focus and scroll", async () => {
  const user = userEvent.setup();
  open();
  await user.click(screen.getByRole("radio", { name: "Commands" }));
  await user.type(screen.getByRole("searchbox", { name: "Search activity" }), "npm");
  const panel = screen.getByRole("tabpanel");
  fireEvent.scroll(panel, { target: { scrollTop: 64 } });
  await user.click(button("Review failures"));
  expect(button("Back to overview")).toHaveFocus();
  expect(screen.getAllByText("Edit failed · invoices.csv")).toHaveLength(2);
  expect(Array.from(panel.querySelectorAll("time"), (el) => el.dateTime)).toEqual([
    "2026-12-13T13:29:00.000Z", "2026-12-13T13:28:00.000Z",
  ]);
  panel.scrollTop = 0;
  await user.click(button("Back to overview"));
  expect(button("Review failures")).toHaveFocus();
  expect(panel.scrollTop).toBe(64);
  expect(screen.getByRole("radio", { name: "Commands" })).toBeChecked();
  expect(screen.getByRole("searchbox", { name: "Search activity" })).toHaveValue("npm");
});

it("qualifies partial failure counts and does not claim recovery", () => {
  useThreadLogs.setState({ streams: { "t-done": { status: "reconnecting", failure: null } } });
  open();
  expect(screen.getByText("2 recorded failures in loaded events · Recovery unknown")).toBeVisible();
});

it("freezes incoming failures independently of the overview and keeps expanded reads on Back", async () => {
  const user = userEvent.setup();
  open();
  await user.click(button(title));
  await user.click(button("Review failures"));
  const next = applyEvents("t-done", log, [{
    thread_id: "t-done", seq: log.lastSeq + 1, ts: "2026-12-13T13:32:00Z", run_id: "r-next",
    event: { type: "RUN_ERROR", message: "Later error", code: null },
  }]);
  act(() => useThreadLogs.setState({ logs: { "t-done": next } }));
  expect(screen.getAllByRole("listitem")).toHaveLength(2);
  await user.click(button("1 newer failure · Jump to live"));
  expect(screen.getAllByRole("listitem")).toHaveLength(3);
  await user.click(button("Back to overview"));
  expect(button(title)).toHaveAttribute("aria-expanded", "true");
  expect(button("1 newer event · Jump to live")).toBeVisible();
});

it("prefers an authoritative live run before its start event arrives", () => {
  const thread = threads().find((item) => item.id === "t-done")!;
  useWorkspace.setState({ threads: { "t-done": { ...thread, active_run: {
    id: "r-active", thread_id: "t-done", state: "running", error: null, started_at: "2026-12-13T13:35:00Z", ended_at: null,
  } } } });
  open();
  expect(screen.getByText("Latest run · Running")).toBeVisible();
  expect(screen.queryByText("Latest run · Finished")).toBeNull();
  expect(screen.getByText("2 recorded failures · Recovery unknown")).toBeVisible();
});
