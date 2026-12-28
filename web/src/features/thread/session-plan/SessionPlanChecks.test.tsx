import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import type { SessionPlanStep } from "../../../generated/SessionPlanStep";
import { carryChecks, changedRequirements, checkLimitProblem, checkProblem, clearStaleOpenNotes, continuationSteps } from "../../../lib/planChecks";
import { installMockFetch } from "../../../test-support";
import { SessionPlanDialog } from "./SessionPlanDialog";

const path = "/api/threads/t-done/session-plan";
const first: SessionPlanStep = { id: "first", title: "Inspect CSV", completed: false };
const checked = { ...first, completed: true, acceptance: "CSV opens", evidence: "Reviewed locally" };
let mock: ReturnType<typeof installMockFetch>;
beforeEach(() => { mock = installMockFetch(); });
const current = () => mock.handle("GET", path).body as SessionPlanState;
const button = (name: string) => screen.getByRole("button", { name });

async function revise(steps: SessionPlanStep[]) {
  const user = userEvent.setup();
  mock.handle("POST", path, { expected_revision: 0, plan: { id: "", title: "Invoices", markdown: "", constraints: "", steps } });
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await user.click(await screen.findByRole("button", { name: "Revise plan" }));
  await user.click(button("Check and evidence for step 1"));
  return user;
}

it("requires a nonblank note for a checked requirement and keeps notes private in the saved disclosure", async () => {
  const user = await revise([first]);
  const done = screen.getByLabelText("Complete step 1");
  await user.type(screen.getByLabelText("Acceptance check"), "CSV opens");
  await user.type(screen.getByLabelText("Evidence note"), "  ");
  expect(done).toBeDisabled();
  expect(screen.getByText(/Add an evidence note before marking/)).toBeVisible();
  expect(button("Save revision")).toBeEnabled();
  await user.type(screen.getByLabelText("Evidence note"), "Reviewed locally");
  await user.click(done);
  await user.click(button("Save revision"));
  await screen.findByText("Revision 2 saved");
  expect(current().plan?.steps[0]).toMatchObject({ completed: true, acceptance: "CSV opens" });
  expect(screen.getByText("Reviewed locally")).not.toBeVisible();
  await user.click(screen.getByLabelText("Step details for Inspect CSV"));
  expect(screen.getByText("Reviewed locally")).toBeVisible();
  expect(screen.getByText("Private note for this session only.")).toBeVisible();
});

it("requires explicit reopen or fresh evidence after a requirement changes", async () => {
  const user = await revise([checked]);
  await user.type(screen.getByLabelText("Step 1"), " again");
  expect(button("Save revision")).toBeDisabled();
  expect(screen.getByText(/Reopen this step or add a fresh evidence note/)).toBeVisible();
  await user.type(screen.getByLabelText("Evidence note"), " ");
  expect(button("Save revision")).toBeDisabled();
  await user.type(screen.getByLabelText("Evidence note"), "again");
  expect(button("Save revision")).toBeEnabled();
  await user.clear(screen.getByLabelText("Evidence note"));
  expect(button("Save revision")).toBeDisabled();
  await user.click(screen.getByLabelText("Complete step 1"));
  await user.clear(screen.getByLabelText("Acceptance check"));
  await user.click(button("Save revision"));
  await screen.findByText("Revision 2 saved");
  expect(current().plan?.steps[0]).toMatchObject({ completed: false, evidence: "", acceptance: "" });
});

it("counts UTF-8 bytes per field and across the entire plan, even with the disclosure closed", async () => {
  const user = await revise([first]);
  fireEvent.change(screen.getByLabelText("Acceptance check"), { target: { value: "é".repeat(1025) } });
  await user.click(button("Check and evidence for step 1"));
  expect(button("Save revision")).toBeDisabled();
  expect(screen.getByRole("alert")).toHaveTextContent("2 KiB");
  for (const field of ["acceptance", "evidence"]) {
    const full = Array.from({ length: 8 }, (_, i) => ({ ...first, id: String(i), [field]: "é".repeat(1024) }));
    expect(checkLimitProblem(full)).toBeNull();
    expect(checkLimitProblem([...full, { ...first, [field]: "x" }])).toMatch(/16 KiB/);
  }
});

it("preserves omitted fields, invalidates transitive requirements and reopens linked work without evidence", () => {
  const second = { id: "second", title: "Review", completed: true, depends_on: ["first"] };
  const last = { id: "last", title: "Report", completed: true, depends_on: ["second"] };
  const prior = [checked, second, last];
  expect(carryChecks(prior, [first])[0]).toEqual({ ...checked, completed: false });
  expect(changedRequirements(prior, [{ ...checked, acceptance: " CSV opens " }, second, last]).size).toBe(0);
  const changed = [{ ...checked, acceptance: "CSV exports", evidence: "New report" }, second, last];
  expect(changedRequirements(prior, changed)).toEqual(new Set(["first", "second", "last"]));
  expect(checkProblem(changed, prior)).toMatch(/Review.*fresh evidence/);
  const linked = continuationSteps(prior);
  expect(linked.every((step) => !step.completed && !step.evidence)).toBe(true);
  expect(linked[0]?.acceptance).toBe("CSV opens");
  expect(checked.evidence).toBe("Reviewed locally");
});

it("blocks reuse of a previously open note and warns before clearing it on save", async () => {
  const user = await revise([{ ...checked, completed: false }]);
  await user.type(screen.getByLabelText("Step 1"), " again");
  await user.type(screen.getByLabelText("Evidence note"), " ");
  expect(screen.getByLabelText("Complete step 1")).toBeDisabled();
  expect(screen.getByText("Saving this step open clears the previous evidence note. It stays in revision history.")).toBeVisible();
  const saved = current().plan!;
  const stale = { ...saved, steps: [{ ...checked, title: "Inspect CSV again" }] };
  expect(mock.handle("POST", path, { expected_revision: 1, plan: stale }).status).toBe(400);
  await user.click(button("Save revision"));
  await screen.findByText("Revision 2 saved");
  expect(current().plan?.steps[0]).not.toHaveProperty("evidence");
  const history = mock.handle("GET", path + "/history").body as SessionPlanState[];
  expect(history[1]?.plan?.steps[0]?.evidence).toBe("Reviewed locally");
  await user.click(button("Revise plan"));
  expect(screen.getByLabelText("Complete step 1")).toBeDisabled();
  await user.click(button("Check and evidence for step 1"));
  await user.type(screen.getByLabelText("Evidence note"), "Second review");
  expect(screen.getByLabelText("Complete step 1")).toBeEnabled();
});

it("clears stale dependent notes but preserves fresh notes, explicit clears and plain completion", () => {
  const second = { id: "second", title: "Review", completed: true, depends_on: [checked.id] };
  const last = { id: "last", title: "Report", completed: false, depends_on: [second.id], evidence: "Old report" };
  const previous = [checked, second, last];
  const changed = [{ ...checked, acceptance: "Inspect headers", evidence: "New check" },
    { ...second, evidence: "New review" }, last];
  expect(checkProblem([...changed.slice(0, 2), { ...last, completed: true }], previous)).toMatch(/fresh evidence/);
  const saved = clearStaleOpenNotes(previous, changed);
  expect(saved[2]).not.toHaveProperty("evidence");
  expect(saved[1]?.evidence).toBe("New review");
  for (const evidence of ["", "New report"]) {
    expect(clearStaleOpenNotes(previous, [...changed.slice(0, 2), { ...last, evidence }])[2]?.evidence).toBe(evidence);
  }
  expect(checkProblem([{ ...first, title: "New task", completed: true }], [first])).toBeNull();
});

it("restores focus to the next step or Add step when a focused step is removed", async () => {
  const user = await revise([first, { id: "two", title: "Second step", completed: false }]);
  const removeFirst = button("Remove step 1");
  removeFirst.focus();
  await user.click(removeFirst);
  expect(document.activeElement).not.toBe(document.body);
  const removeLast = button("Remove step 1");
  removeLast.focus();
  await user.click(removeLast);
  expect(button("Add step")).toHaveFocus();
});
