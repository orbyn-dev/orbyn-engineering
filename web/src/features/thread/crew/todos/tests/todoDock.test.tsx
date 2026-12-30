import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SessionPlan } from "../../../../../generated/SessionPlan";
import type { WireThreadEvent } from "../../../../../api/types";
import { applyEvents, emptyLog } from "../../../../../product/timeline/projection";
import { useThreadLogs } from "../../../../../product/state/threadLogs";
import { ChiefPlanDock, planTodoSteps } from "../ChiefPlanDock";
import { ToDoDock, todoPillSummary, todoStateOf, todoSummary, type TodoStep } from "../ToDoDock";

const items = [
  { text: "Read the dialog code and keyboard fixture", status: "completed" },
  { text: "Audit the current focus order", status: "completed" },
  { text: "Map Escape and close behaviour", status: "completed" },
  { text: "Add the focus trap to the settings dialog", status: "in_progress" },
  { text: "Update the keyboard handler for Escape", status: "pending" },
  { text: "Verify Escape returns focus to the trigger", status: "pending" },
  { text: "Check the narrow dialog layout", status: "pending" },
  { text: "Run the keyboard fixture for the current revision", status: "pending" },
  { text: "Compare with the settings dialog", status: "pending" },
  { text: "Report evidence and open questions to Chief", status: "pending" },
];

const wire = (seq: number, event: WireThreadEvent["event"], runId = "run-1"): WireThreadEvent => ({
  seq,
  thread_id: "t-live",
  run_id: runId,
  ts: "2026-12-19T10:00:00.000Z",
  event,
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
});

describe("ToDoDock", () => {
  it("reserves no space for zero items", () => {
    const { container } = render(<ToDoDock steps={[]} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("starts collapsed with the unified header copy and omits zero counts", () => {
    render(<ToDoDock steps={items} />);
    const head = screen.getByRole("button", { name: "To-dos · 3 done · 1 active · 6 pending" });
    expect(head).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByText("3 done · 1 active · 6 pending")).toHaveAttribute("aria-live", "polite");
    expect(screen.getByRole("region", { name: "To-dos" })).toBeInTheDocument();
    expect(screen.queryByRole("list")).toBeNull();
    expect(todoPillSummary(items)).toBe("3 done · 1 active · 6 pending");
    expect(todoPillSummary([{ text: "a", status: "completed" }, { text: "b", status: "pending" }])).toBe("1 done · 1 pending");
    expect(todoPillSummary([{ text: "a", status: "completed" }, { text: "b", status: "completed" }])).toBe("2 done");
  });

  it("expands in source order with compact status dots and keeps counts current", async () => {
    const user = userEvent.setup();
    const { rerender } = render(<ToDoDock steps={items} />);
    await user.click(screen.getByRole("button", { name: /To-dos ·/ }));
    expect(screen.getByRole("button", { name: /To-dos ·/ })).toHaveAttribute("aria-expanded", "true");
    const list = screen.getByRole("list", { name: "To-dos in source order" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows).toHaveLength(10);
    expect(rows[0]).toHaveTextContent("Read the dialog code and keyboard fixture");
    expect(rows[3]).toHaveTextContent("Add the focus trap to the settings dialog");
    expect(rows[9]).toHaveTextContent("Report evidence and open questions to Chief");
    expect(rows.map((row) => row.getAttribute("data-status"))).toEqual([
      "done", "done", "done", "ongoing", "idle", "idle", "idle", "idle", "idle", "idle",
    ]);
    expect(within(rows[0]!).getByRole("img", { name: "Done" }).querySelector(".crew-todo-dot.done")).not.toBeNull();
    expect(within(rows[3]!).getByRole("img", { name: "Active" }).querySelector(".crew-todo-dot.ongoing")).not.toBeNull();
    expect(within(rows[4]!).getByRole("img", { name: "Pending" }).querySelector(".crew-todo-dot.idle")).not.toBeNull();
    // No desktop status word column and no owner or note controls in the compact rows.
    expect(rows[0]).not.toHaveTextContent("Complete");
    expect(rows[3]).not.toHaveTextContent("In progress");
    expect(within(list).queryByRole("button")).toBeNull();

    // A second active task updates both header and rows without reopening the pill.
    const second = items.map((item, index) => (index === 4 ? { ...item, status: "in_progress" } : item));
    rerender(<ToDoDock steps={second} />);
    expect(screen.getByText("3 done · 2 active · 5 pending")).toBeInTheDocument();
    expect(within(screen.getByRole("list", { name: "To-dos in source order" })).getAllByRole("listitem")[4]).toHaveAttribute("data-status", "ongoing");
    expect(screen.getByRole("button", { name: /To-dos ·/ })).toHaveAttribute("aria-expanded", "true");

    // All complete: the done count stays, zero segments go.
    rerender(<ToDoDock steps={items.map((item) => ({ ...item, status: "completed" }))} />);
    expect(screen.getByText("10 done")).toBeInTheDocument();
  });

  it("reads completed, running, failed and stopped states without a status-word column", () => {
    expect(todoStateOf({ text: "a", status: "completed" })).toBe("completed");
    expect(todoStateOf({ text: "a", status: "done" })).toBe("completed");
    expect(todoStateOf({ text: "a", status: "running" })).toBe("in_progress");
    expect(todoStateOf({ text: "a", status: "failed" })).toBe("failed");
    expect(todoStateOf({ text: "a", status: "error" })).toBe("failed");
    expect(todoStateOf({ text: "a", status: "cancelled" })).toBe("stopped");
    expect(todoStateOf({ text: "a", status: null })).toBe("pending");
    expect(todoSummary(items)).toBe("3 complete · 1 in progress · 6 pending");
    expect(todoPillSummary([{ text: "failed step", status: "failed" }, { text: "stopped step", status: "cancelled" }])).toBe("1 failed · 1 stopped");
    render(<ToDoDock steps={[{ text: "failed step", status: "failed" }, { text: "stopped step", status: "cancelled" }]} />);
    expect(screen.getByRole("button", { name: "To-dos · 1 failed · 1 stopped" })).toBeInTheDocument();
  });

  it("keeps only the pill and its rows: no owner chips, notes or action buttons", async () => {
    const user = userEvent.setup();
    render(
      <ToDoDock
        steps={[
          { id: "step-1", text: "Short step title", owner: "builder", detail: "Longer original prompt detail", status: "in_progress" },
        ]}
      />,
    );
    await user.click(screen.getByRole("button", { name: "To-dos · 1 active" }));
    const dock = screen.getByRole("region", { name: "To-dos" });
    expect(within(dock).getByRole("list", { name: "To-dos in source order" })).toBeInTheDocument();
    expect(within(dock).queryByText("@builder")).toBeNull();
    expect(within(dock).queryByText("Longer original prompt detail")).toBeNull();
    expect(within(dock).queryByRole("button", { name: /note/i })).toBeNull();
    expect(within(dock).getAllByRole("button")).toHaveLength(1);
    expect(within(dock).queryByText(/Policy|Projection|Stop|Continue/)).toBeNull();
  });

  it("maps only the attached Chief plan's steps, never a shared board", () => {
    const plan: SessionPlan = {
      id: "p1", title: "Shared controls", markdown: "", constraints: "",
      steps: [
        { id: "s1", title: "Read the dialog code", completed: true },
        { id: "s2", title: "Add the focus trap", completed: false, status: "in_progress", owner_bot: "builder", evidence: "Full instruction for adding focus trap" },
        { id: "s3", title: "Run the fixture", completed: false },
      ],
    };
    expect(planTodoSteps(plan)).toEqual([
      { id: "s1", text: "Read the dialog code", status: "completed" },
      { id: "s2", text: "Add the focus trap", owner: "builder", detail: "Full instruction for adding focus trap", status: "in_progress" },
      { id: "s3", text: "Run the fixture", status: "pending" },
    ]);
    expect(planTodoSteps(null)).toEqual([]);
  });

  it("UX-686: exposes matching accessible names and dot classes for pending, active, stopped, failed and completed to-do items", async () => {
    const user = userEvent.setup();
    const cases: Array<{ step: TodoStep; label: string; dot: string }> = [
      { step: { id: "t-pending", text: "Explicit pending todo", completed: false, status: "pending" }, label: "Pending", dot: "idle" },
      { step: { id: "t-implicit", text: "Implicit pending todo", completed: false }, label: "Pending", dot: "idle" },
      { step: { id: "t-active", text: "Active todo", completed: false, status: "active" }, label: "Active", dot: "ongoing" },
      { step: { id: "t-in-progress", text: "In progress todo", completed: false, status: "in_progress" }, label: "Active", dot: "ongoing" },
      { step: { id: "t-cancelled", text: "Cancelled todo", completed: false, status: "cancelled" }, label: "Stopped", dot: "idle" },
      { step: { id: "t-canceled", text: "Canceled todo", completed: false, status: "canceled" }, label: "Stopped", dot: "idle" },
      { step: { id: "t-stopped", text: "Stopped todo", completed: false, status: "stopped" }, label: "Stopped", dot: "idle" },
      { step: { id: "t-skipped", text: "Skipped todo", completed: false, status: "skipped" }, label: "Stopped", dot: "idle" },
      { step: { id: "t-failed", text: "Failed todo", completed: false, status: "failed" }, label: "Failed", dot: "failed" },
      { step: { id: "t-completed", text: "Completed todo", completed: true, status: "completed" }, label: "Done", dot: "done" },
      { step: { id: "t-stale-cancelled", text: "Completed stale cancelled todo", completed: true, status: "cancelled" }, label: "Done", dot: "done" },
      { step: { id: "t-stale-failed", text: "Completed stale failed todo", completed: true, status: "failed" }, label: "Done", dot: "done" },
    ];
    render(<ToDoDock steps={cases.map((entry) => entry.step)} />);
    const head = screen.getByRole("button", { name: "To-dos · 3 done · 2 active · 2 pending · 1 failed · 4 stopped" });
    await user.click(head);
    const list = screen.getByRole("list", { name: "To-dos in source order" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(cases.length);
    for (const item of cases) {
      const row = within(list).getByText(item.step.text).closest("li");
      expect(row).not.toBeNull();
      if (!row) throw new Error(`Missing to-do row for ${item.step.text}`);
      expect(row).toHaveAttribute("data-status", item.dot);
      const glyph = within(row).getByRole("img");
      expect(glyph).toHaveAccessibleName(item.label);
      expect(glyph.querySelector(`.crew-todo-dot.${item.dot}`)).not.toBeNull();
    }
  });
});

describe("ChiefPlanDock unified source", () => {
  it("shows the live provider plan above the composer without an attached SessionPlan", async () => {
    const log = applyEvents("t-live", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t-live", runId: "run-1" }),
      wire(2, {
        type: "ACTIVITY_SNAPSHOT", messageId: "plan-1", activityType: "plan",
        content: { steps: [
          { title: "Read settings.ts", status: "completed" },
          { title: "Preserve explicit Off", status: "in_progress" },
          { title: "Run notification tests", status: "pending" },
        ] }, replace: true,
      }),
      wire(3, { type: "RUN_FINISHED", threadId: "t-live", runId: "run-1", outcome: { type: "success" } }),
    ]);
    useThreadLogs.setState({ logs: { "t-live": log } });
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ revision: 0, plan: null }), { status: 200 })));
    render(<ChiefPlanDock threadId="t-live" />);
    const head = await screen.findByRole("button", { name: "To-dos · 1 done · 1 active · 1 pending" });
    expect(head).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByRole("region", { name: "To-dos" })).toBeInTheDocument();
  });

  it("clears a completed live plan when the next turn starts", async () => {
    const log = applyEvents("t-live", emptyLog, [
      wire(1, { type: "RUN_STARTED", threadId: "t-live", runId: "run-1" }),
      wire(2, {
        type: "ACTIVITY_SNAPSHOT", messageId: "plan-1", activityType: "plan",
        content: { steps: [{ title: "Read settings.ts", status: "completed" }] }, replace: true,
      }),
      wire(3, { type: "RUN_FINISHED", threadId: "t-live", runId: "run-1", outcome: { type: "success" } }),
      wire(4, { type: "RUN_STARTED", threadId: "t-live", runId: "run-2" }),
      wire(5, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }, "run-2"),
      wire(6, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Next question" }, "run-2"),
      wire(7, { type: "TEXT_MESSAGE_END", messageId: "u1" }, "run-2"),
    ]);
    useThreadLogs.setState({ logs: { "t-live": log } });
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ revision: 0, plan: null }), { status: 200 })));
    const { container } = render(<ChiefPlanDock threadId="t-live" />);
    await waitFor(() => expect(container).toBeEmptyDOMElement());
  });

  it("UX-686: attached SessionPlan steps in ChiefPlanDock expose identical accessible names to Session", async () => {
    const user = userEvent.setup();
    const cases: Array<{ id: string; title: string; completed: boolean; status?: string; label: string; dot: string }> = [
      { id: "s-pending", title: "Explicit pending plan step", completed: false, status: "pending", label: "Pending", dot: "idle" },
      { id: "s-implicit", title: "Implicit pending plan step", completed: false, label: "Pending", dot: "idle" },
      { id: "s-active", title: "Active plan step", completed: false, status: "active", label: "Active", dot: "ongoing" },
      { id: "s-in-progress", title: "In progress plan step", completed: false, status: "in_progress", label: "Active", dot: "ongoing" },
      { id: "s-cancelled", title: "Cancelled plan step", completed: false, status: "cancelled", label: "Stopped", dot: "idle" },
      { id: "s-canceled", title: "Canceled plan step", completed: false, status: "canceled", label: "Stopped", dot: "idle" },
      { id: "s-stopped", title: "Stopped plan step", completed: false, status: "stopped", label: "Stopped", dot: "idle" },
      { id: "s-skipped", title: "Skipped plan step", completed: false, status: "skipped", label: "Stopped", dot: "idle" },
      { id: "s-failed", title: "Failed plan step", completed: false, status: "failed", label: "Failed", dot: "failed" },
      { id: "s-completed", title: "Completed plan step", completed: true, status: "completed", label: "Done", dot: "done" },
      { id: "s-stale-cancelled", title: "Completed stale cancelled plan step", completed: true, status: "cancelled", label: "Done", dot: "done" },
      { id: "s-stale-failed", title: "Completed stale failed plan step", completed: true, status: "failed", label: "Done", dot: "done" },
    ];
    const plan: SessionPlan = {
      id: "plan-ux686",
      title: "Step statuses",
      markdown: "",
      constraints: "",
      steps: cases.map(({ id, title, completed, status }) => ({ id, title, completed, ...(status !== undefined ? { status } : {}) })),
    };
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ revision: 1, plan }), { status: 200 })));
    render(<ChiefPlanDock threadId="t-ux686" />);
    const head = await screen.findByRole("button", { name: "To-dos · 3 done · 2 active · 2 pending · 1 failed · 4 stopped" });
    await user.click(head);
    const list = screen.getByRole("list", { name: "To-dos in source order" });
    for (const item of cases) {
      const row = within(list).getByText(item.title).closest("li");
      expect(row).not.toBeNull();
      if (!row) throw new Error(`Missing to-do row for ${item.title}`);
      const glyph = within(row).getByRole("img");
      expect(glyph).toHaveAccessibleName(item.label);
      expect(glyph.querySelector(`.crew-todo-dot.${item.dot}`)).not.toBeNull();
    }
  });
});
