// The Claude task-list frames of the Engineer designs (tasklist-*): projects real AG-UI events (from the Claude driver's
// plan/tool shape) into TimelineRow / PlanRow / ToolCallRow and asserts the strings and behavior the app renders.
// Stage-vs-app differences are noted per test; tasklist-subagent is not built in the app and is omitted.
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../../api/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { arrangeTimeline } from "../../../product/timeline/timeline";
import { forgetOpenState, OpenStateScope } from "../../../ui/openState";
import { TimelineRow } from "../timeline/items";
import { TimelineThread } from "../timeline/timelineThread";

const THREAD = "t1";
const RUN = "r1";
const TS = "2026-11-08T10:00:00.000Z";

const ev = (seq: number, event: AgUiEvent): WireThreadEvent => ({
  seq,
  thread_id: THREAD,
  run_id: RUN,
  ts: TS,
  event,
});

const promptEvents = (text: string): WireThreadEvent[] => [
  ev(1, { type: "RUN_STARTED", threadId: THREAD, runId: RUN }),
  ev(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
  ev(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: text }),
  ev(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
];

const planSnapshot = (seq: number, steps: { title: string; status: string }[]): WireThreadEvent =>
  ev(seq, {
    type: "ACTIVITY_SNAPSHOT",
    messageId: "plan",
    activityType: "plan",
    content: { steps },
    replace: true,
  });

const stepTexts = (block: HTMLElement): string[] =>
  [...block.querySelectorAll(".td li")].map(
    (step) => step.querySelector("span:not(.bx):not(.sr-only)")?.textContent ?? "",
  );

function renderEvents(events: readonly WireThreadEvent[], activeRunId: string | null = RUN) {
  const log = applyEvents(THREAD, emptyLog, events);
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, [THREAD]: log } }));
  const entries = arrangeTimeline(log.items, log.runs, activeRunId);
  return render(
    <TimelineThread value={THREAD}>
      <OpenStateScope value={THREAD}>
        {entries.map((entry) => (
          <TimelineRow key={entry.key} entry={entry} live={activeRunId !== null} tools={[]} />
        ))}
      </OpenStateScope>
    </TimelineThread>,
  );
}

beforeEach(() => {
  forgetOpenState();
  useThreadLogs.setState({ logs: {} });
});

afterEach(() => {
  forgetOpenState();
});

describe("the tasklist frames", () => {
  it("tasklist-row: shows the prompt and a closed Updated plan · 2 of 5 done row with icon, chevron and no verification pill", () => {
    renderEvents([
      ...promptEvents("Fix the login redirect and keep a task list."),
      planSnapshot(5, [
        { title: "Read the redirect handler", status: "completed" },
        { title: "Write a failing test for /home", status: "completed" },
        { title: "Change the handler to use next", status: "running" },
        { title: "Run the auth tests", status: "pending" },
        { title: "Update the login docs", status: "pending" },
      ]),
    ]);

    expect(screen.getByText("Fix the login redirect and keep a task list.")).toBeInTheDocument();
    const region = screen.getByRole("region", { name: "Plan" });
    const row = region.querySelector<HTMLButtonElement>("button.tcr");
    expect(row).not.toBeNull();
    // Stage puts aria-label and .chev on the row; app derives text from .tla + .tln and uses .tcv.
    expect(row).toHaveAttribute("aria-expanded", "false");
    expect(row?.querySelector(".tic svg")).not.toBeNull();
    expect(row?.querySelector(".tla")).toHaveTextContent("Updated plan");
    expect(row?.querySelector(".tln")).toHaveTextContent("· 2 of 5 done");
    expect(row?.querySelector(".du")).toBeEmptyDOMElement();
    expect(row?.querySelector(".tcv svg")).not.toBeNull();
    expect(region.querySelector(".st")).toBeNull();
    expect(region.querySelector(".collapsible-panel")).toHaveAttribute("hidden");
  });

  it("tasklist-expanded: shows Updated plan · 5 of 5 done closed at first, then opens on click to 5 checked steps and 5 steps", async () => {
    const user = userEvent.setup();
    renderEvents([
      ...promptEvents("Fix the login redirect and keep a task list."),
      planSnapshot(5, [
        { title: "Read the redirect handler", status: "completed" },
        { title: "Write a failing test for /home", status: "completed" },
        { title: "Change the handler to use next", status: "completed" },
        { title: "Run the auth tests", status: "completed" },
        { title: "Update the login docs", status: "completed" },
      ]),
    ]);

    expect(screen.getByText("Fix the login redirect and keep a task list.")).toBeInTheDocument();
    const region = screen.getByRole("region", { name: "Plan" });
    const row = region.querySelector<HTMLButtonElement>("button.tcr");
    expect(row).not.toBeNull();
    expect(row?.querySelector(".tla")).toHaveTextContent("Updated plan");
    expect(row?.querySelector(".tln")).toHaveTextContent("· 5 of 5 done");
    expect(row).toHaveAttribute("aria-expanded", "false");

    await user.click(row!);
    expect(row).toHaveAttribute("aria-expanded", "true");
    const block = region.querySelector<HTMLElement>(".cb");
    expect(block).not.toBeNull();
    expect(block?.querySelector(".cm .cx")).toHaveTextContent("Plan");
    expect(stepTexts(block!)).toEqual([
      "Read the redirect handler",
      "Write a failing test for /home",
      "Change the handler to use next",
      "Run the auth tests",
      "Update the login docs",
    ]);
    const items = [...block!.querySelectorAll(".td li")];
    expect(items.every((item) => item.classList.contains("tdone"))).toBe(true);
    expect(items.some((item) => item.classList.contains("tnow"))).toBe(false);
    expect(items.every((item) => item.querySelector(".bx svg") !== null)).toBe(true);
    expect(items.some((item) => item.querySelector(".spin") !== null)).toBe(false);
    expect(block?.querySelector(".cf")).toHaveTextContent("5 steps");
  });

  it("tasklist-failed: a failed TaskUpdate keeps the 2 of 5 done list intact and shows a failed TaskUpdate tool row with the engine reason", async () => {
    const user = userEvent.setup();
    renderEvents([
      ...promptEvents("Mark the tests task done."),
      planSnapshot(5, [
        { title: "Read the redirect handler", status: "completed" },
        { title: "Write a failing test for /home", status: "completed" },
        { title: "Change the handler to use next", status: "running" },
        { title: "Run the auth tests", status: "pending" },
        { title: "Update the login docs", status: "pending" },
      ]),
      ev(6, { type: "TOOL_CALL_START", toolCallId: "tu1", toolCallName: "TaskUpdate" }),
      ev(7, { type: "TOOL_CALL_ARGS", toolCallId: "tu1", delta: '{"taskId":"4","status":"completed"}' }),
      ev(8, { type: "TOOL_CALL_END", toolCallId: "tu1" }),
      ev(9, {
        type: "TOOL_CALL_RESULT",
        messageId: "m-tu1",
        toolCallId: "tu1",
        content: "Task not found: “Run the auth tests”",
        role: "tool",
      }),
      ev(10, {
        type: "CUSTOM",
        name: "tool.outcome",
        value: { toolCallId: "tu1", outcome: "failure" },
      }),
    ]);

    expect(screen.getByText("Mark the tests task done.")).toBeInTheDocument();

    // Plan checklist stays as it was (2 of 5 done) and starts closed; opens on click.
    const planRegion = screen.getByRole("region", { name: "Plan" });
    const planRow = planRegion.querySelector<HTMLButtonElement>("button.tcr");
    expect(planRow).not.toBeNull();
    expect(planRow?.querySelector(".tla")).toHaveTextContent("Updated plan");
    expect(planRow?.querySelector(".tln")).toHaveTextContent("· 2 of 5 done");
    expect(planRow).toHaveAttribute("aria-expanded", "false");
    await user.click(planRow!);
    expect(planRow).toHaveAttribute("aria-expanded", "true");
    const planBlock = planRegion.querySelector<HTMLElement>(".cb");
    expect(planBlock).not.toBeNull();
    expect(planBlock?.querySelector(".cm .cx")).toHaveTextContent("Plan");
    expect(stepTexts(planBlock!)).toEqual([
      "Read the redirect handler",
      "Write a failing test for /home",
      "Change the handler to use next",
      "Run the auth tests",
      "Update the login docs",
    ]);
    const steps = [...planBlock!.querySelectorAll(".td li")];
    expect(steps.map((step) => step.classList.contains("tdone"))).toEqual([true, true, false, false, false]);
    expect(steps.map((step) => step.classList.contains("tnow"))).toEqual([false, false, true, false, false]);
    expect(steps[2]?.querySelector(".spin")).not.toBeNull();
    expect(planBlock?.querySelector(".cf")).toHaveTextContent("5 steps");

    // Stage draws an inline `.pa-sum` card ("TaskUpdate failed"); app renders a failed ToolCallRow whose opened block holds the reason.
    const failedRow = screen.getByRole("button", { name: "TaskUpdate Failed" });
    expect(failedRow).toHaveClass("s-fail");
    expect(failedRow).toHaveAttribute("aria-expanded", "false");
    expect(failedRow.querySelector(".tic [aria-label='Tool call failed']")).not.toBeNull();
    expect(failedRow.querySelector(".tla")).toHaveTextContent("TaskUpdate");
    expect(failedRow.querySelector(".du .fail")).toHaveTextContent(/^Failed$/);
    await user.click(failedRow);
    expect(failedRow).toHaveAttribute("aria-expanded", "true");
    const failedBlock = failedRow.closest<HTMLElement>(".tcw")?.querySelector<HTMLElement>(".cb");
    expect(failedBlock).not.toBeNull();
    expect(within(failedBlock!).getByText("Task not found: “Run the auth tests”")).toBeInTheDocument();
  });

  it("tasklist-none: shows no Plan/Tasks row when no task tools run or when steps are empty, while keeping plan checklists for engines that emit them", () => {
    const first = renderEvents(promptEvents("Fix the login redirect."));
    expect(screen.getByText("Fix the login redirect.")).toBeInTheDocument();
    // Stage draws "Working… no task list."; app renders the Working status row with no Plan row.
    expect(screen.getByRole("status")).toHaveTextContent(/^Working for /);
    expect(screen.queryByRole("region", { name: "Plan" })).toBeNull();
    expect(screen.queryByText("Updated plan")).toBeNull();
    first.unmount();

    forgetOpenState();
    const emptyPlan = renderEvents([
      ...promptEvents("Fix the login redirect."),
      planSnapshot(5, []),
    ]);
    expect(screen.getByText("Fix the login redirect.")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Plan" })).toBeNull();
    expect(screen.queryByText("Updated plan")).toBeNull();
    emptyPlan.unmount();

    forgetOpenState();
    renderEvents([
      ...promptEvents("Fix the login redirect."),
      planSnapshot(5, [
        { title: "Read the redirect handler", status: "completed" },
        { title: "Update the login docs", status: "pending" },
      ]),
    ]);
    const region = screen.getByRole("region", { name: "Plan" });
    expect(within(region).getByText("Updated plan")).toBeInTheDocument();
    expect(within(region).getByText("· 1 of 2 done")).toBeInTheDocument();
  });
});

describe("provider turn progress", () => {
  it("opens the latest checklist without expanding tool history or hiding the final answer", async () => {
    const user = userEvent.setup();
    renderEvents([
      ...promptEvents("Check invoices"),
      planSnapshot(5, [{ title: "Read CSV", status: "running" }]),
      ev(6, { type: "TOOL_CALL_START", toolCallId: "read", toolCallName: "read" }),
      ev(7, { type: "TOOL_CALL_END", toolCallId: "read" }),
      planSnapshot(8, [
        { title: "Read CSV", status: "completed" },
        { title: "Validate rows", status: "failed" },
        { title: "Publish", status: "skipped" },
        { title: "Notify", status: "cancelled" },
        { title: "Review sample", status: "in_progress" },
      ]),
      ev(9, { type: "TEXT_MESSAGE_START", messageId: "a", role: "assistant" }),
      ev(10, { type: "TEXT_MESSAGE_CONTENT", messageId: "a", delta: "The CSV needs review." }),
      ev(11, { type: "TEXT_MESSAGE_END", messageId: "a" }),
    ], null);
    const tools = screen.getByRole("button", { name: /Worked for/ });
    const plan = screen.getByRole("button", { name: /Updated plan/ });
    expect(plan).toHaveTextContent("1 of 5 done");
    expect(plan).toHaveTextContent("1 failed · 1 skipped · 1 cancelled · 1 remaining");
    expect(screen.getByText("The CSV needs review.")).toBeVisible();
    await user.click(plan);
    expect(tools).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByText("The plan changed from 1 to 5 steps.")).toBeVisible();
    expect(screen.getByText("Last in progress")).toBeVisible();
    expect(screen.queryByText(/paused/i)).toBeNull();
    expect(screen.getByRole("region", { name: "Plan" }).querySelector(".spin")).toBeNull();
    expect(screen.getByText("The CSV needs review.")).toBeVisible();
  });

  it("centers the live step and pages the seven-row window by keyboard while retaining all searchable text", async () => {
    const user = userEvent.setup();
    renderEvents([
      ...promptEvents("Track this turn"),
      planSnapshot(5, Array.from({ length: 24 }, (_, i) => ({
        title: `Check row ${i + 1}`, status: i === 11 ? "running" : i < 11 ? "done" : "pending",
      }))),
    ]);
    const region = screen.getByRole("region", { name: "Plan" });
    const list = region.querySelector<HTMLOListElement>(".plan-window")!;
    const current = list.querySelector<HTMLElement>('[aria-current="step"]')!;
    expect(current).toHaveTextContent("Check row 12");
    Object.defineProperties(list, { clientHeight: { value: 182 }, scrollHeight: { value: 624 } });
    Object.defineProperties(current, { offsetTop: { value: 286 }, offsetHeight: { value: 26 } });
    await user.click(within(region).getByRole("button", { name: /Updated plan/ }));
    await waitFor(() => expect(list.scrollTop).toBe(208));
    expect(within(list).getAllByRole("listitem")).toHaveLength(24);
    const earlier = within(region).getByRole("button", { name: "Earlier steps" });
    await waitFor(() => expect(earlier).toBeEnabled());
    earlier.focus();
    await user.keyboard("{Enter}");
    expect(list.scrollTop).toBe(26);
    await user.tab();
    await user.keyboard("{Enter}");
    expect(list.scrollTop).toBe(208);
  });
});
