import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { SessionPlan } from "../../../../../generated/SessionPlan";
import { planTodoSteps } from "../ChiefPlanDock";
import { ToDoDock, todoStateOf, todoSummary } from "../ToDoDock";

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

describe("ToDoDock", () => {
  it("reserves no space for zero items", () => {
    const { container } = render(<ToDoDock steps={[]} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("starts collapsed and summarises ten items, omitting zero counts", () => {
    render(<ToDoDock steps={items} />);
    const head = screen.getByRole("button", { name: /To-dos · 3 complete · 1 in progress · 6 pending/ });
    expect(head).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByText("3 complete · 1 in progress · 6 pending")).toHaveAttribute("aria-live", "polite");
    expect(screen.queryByRole("list")).toBeNull();
    expect(todoSummary(items)).toBe("3 complete · 1 in progress · 6 pending");
    expect(todoSummary([{ text: "a", status: "completed" }, { text: "b", status: "pending" }])).toBe("1 complete · 1 pending");
    expect(todoSummary([{ text: "a", status: "completed" }, { text: "b", status: "completed" }])).toBe("2 complete");
  });

  it("expands in source order with text states and keeps the completed count when all finish", async () => {
    const user = userEvent.setup();
    const { rerender } = render(<ToDoDock steps={items} />);
    await user.click(screen.getByRole("button", { name: /To-dos ·/ }));
    expect(screen.getByRole("button", { name: /To-dos ·/ })).toHaveAttribute("aria-expanded", "true");
    const list = screen.getByRole("list", { name: "To-dos in source order" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows).toHaveLength(10);
    expect(rows[0]).toHaveTextContent("Read the dialog code and keyboard fixture");
    expect(rows[0]).toHaveTextContent("Complete");
    expect(rows[3]).toHaveTextContent("In progress");
    expect(rows[4]).toHaveTextContent("Pending");
    expect(rows[9]).toHaveTextContent("Report evidence and open questions to Chief");
    expect(rows.map((row) => row.getAttribute("data-status"))).toEqual([
      "completed", "completed", "completed", "in_progress", "pending", "pending", "pending", "pending", "pending", "pending",
    ]);

    // A second active task updates both header and rows without reopening the dock.
    const second = items.map((item, index) => (index === 4 ? { ...item, status: "in_progress" } : item));
    rerender(<ToDoDock steps={second} />);
    expect(screen.getByText("3 complete · 2 in progress · 5 pending")).toBeInTheDocument();
    expect(within(screen.getByRole("list", { name: "To-dos in source order" })).getAllByRole("listitem")[4]).toHaveTextContent("In progress");
    expect(screen.getByRole("button", { name: /To-dos ·/ })).toHaveAttribute("aria-expanded", "true");

    // All complete: the completed count stays, zero segments go.
    rerender(<ToDoDock steps={items.map((item) => ({ ...item, status: "completed" }))} />);
    expect(screen.getByText("10 complete")).toBeInTheDocument();
  });

  it("reads completed, failed and stopped states without colour-only meaning", () => {
    expect(todoStateOf({ text: "a", status: "completed" })).toBe("completed");
    expect(todoStateOf({ text: "a", status: "in_progress" })).toBe("in_progress");
    expect(todoStateOf({ text: "a", status: "failed" })).toBe("failed");
    expect(todoStateOf({ text: "a", status: "cancelled" })).toBe("stopped");
    expect(todoStateOf({ text: "a", status: null })).toBe("pending");
    render(<ToDoDock steps={[{ text: "failed step", status: "failed" }, { text: "stopped step", status: "cancelled" }]} />);
    expect(screen.getByText("1 failed · 1 stopped")).toBeInTheDocument();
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

  it("renders owner chips, expandable detail notes, and inline header actions", async () => {
    const user = userEvent.setup();
    render(
      <ToDoDock
        steps={[
          { id: "step-1", text: "Short step title", owner: "builder", detail: "Longer original prompt detail", status: "in_progress" },
        ]}
        actions={<button type="button">Custom action</button>}
      />,
    );
    expect(screen.getByRole("button", { name: "Custom action" })).toBeInTheDocument();
    const head = screen.getByRole("button", { name: /To-dos ·/ });
    expect(head).not.toHaveAttribute("aria-controls");
    await user.click(head);
    const list = screen.getByRole("list", { name: "To-dos in source order" });
    expect(head).toHaveAttribute("aria-controls", list.id);
    expect(screen.getByText("@builder")).toBeInTheDocument();
    expect(screen.queryByText("Longer original prompt detail")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Show note for Short step title" }));
    expect(screen.getByRole("button", { name: "Hide note for Short step title" })).toBeInTheDocument();
    expect(screen.getByText("Longer original prompt detail")).toBeInTheDocument();
  });
});
