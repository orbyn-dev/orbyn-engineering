import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";

const path = "/api/threads/t-done/session-plan";
const steps = [
  { id: "dates", title: "Check invoice dates", completed: true, acceptance: "Check UTC", evidence: "PRIVATE sample row" },
  { id: "csv", title: "Generate CSV", completed: true, depends_on: ["dates"], evidence: "PRIVATE export" },
  { id: "verify", title: "Verify download", completed: true, depends_on: ["csv"] },
  { id: "docs", title: "Read docs", completed: true, evidence: "PRIVATE independent" },
];
const button = (name: string) => screen.getByRole("button", { name });
const done = (n: number) => screen.getByLabelText("Complete step " + n);
const impact = () => screen.getByRole("region", { name: "Affected steps" });
const change = (name: string, value: string) => fireEvent.change(screen.getByLabelText(name), { target: { value } });

async function revise() {
  const api = installMockFetch();
  const saved = api.handle("POST", path, {
    expected_revision: 0, plan: { id: "", title: "Invoices", markdown: "Check the CSV", constraints: "", steps },
  });
  expect(saved.status).toBe(200);
  const user = userEvent.setup();
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await user.click(await screen.findByRole("button", { name: "Revise plan" }));
  return { user, current: () => api.handle("GET", path).body as SessionPlanState };
}

it("compares changed requirements and counts each dependent once without showing private notes", async () => {
  const { user } = await revise();
  change("Markdown", "Clarify the introduction");
  await user.click(button("Check and evidence for step 1"));
  change("Evidence note", "PRIVATE new observation");
  change("Acceptance check", "  Check UTC  ");
  expect(screen.queryByRole("region", { name: "Affected steps" })).toBeNull();
  change("Step 1", "Check both date boundaries");
  change("Acceptance check", "Check local time");
  const panel = within(impact());
  expect(within(panel.getByRole("list", { name: "Changed requirements" })).getByRole("listitem"))
    .toHaveTextContent("Step 1 · Check both date boundaries");
  expect(within(panel.getByRole("list", { name: "Dependent steps" })).getAllByRole("listitem")).toHaveLength(2);
  for (const label of ["Affected steps · 3", "Previous title",
    "Proposed title", "Previous acceptance check", "Proposed acceptance check"]) {
    expect(panel.getByText(label)).toBeVisible();
  }
  for (const value of ["Check invoice dates", "Check both date boundaries", "Check UTC", "Check local time", "Generate CSV", "Verify download"]) {
    expect(impact()).toHaveTextContent(value);
  }
  expect(impact()).not.toHaveTextContent(/PRIVATE|Read docs/);
  expect(button("Save revision")).toBeDisabled();
  await user.click(button("Reopen affected steps"));
  expect(button("Reopen affected steps")).toBeDisabled();
  expect(screen.getByLabelText("Evidence note")).toHaveValue("PRIVATE new observation");
  change("Step 1", steps[0]!.title);
  change("Acceptance check", "Check UTC");
  expect(screen.queryByRole("region", { name: "Affected steps" })).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("reopens a changed prerequisite chain in the draft only and cancel restores the saved steps", async () => {
  const { user, current } = await revise();
  const before = current();
  await user.click(button("Prerequisites for step 2"));
  await user.click(screen.getByRole("checkbox", { name: "Read docs" }));
  expect(impact()).toHaveTextContent("Affected steps · 2");
  expect(impact()).toHaveTextContent("Prerequisites changed");
  expect(impact()).toHaveTextContent("Verify download");
  expect(impact()).not.toHaveTextContent("PRIVATE");
  expect(button("Save revision")).toBeDisabled();
  await user.click(button("Reopen affected steps"));
  expect(done(1)).toBeChecked();
  expect(done(2)).not.toBeChecked();
  expect(done(3)).not.toBeChecked();
  expect(done(4)).toBeChecked();
  expect(button("Save revision")).toBeEnabled();
  expect(current()).toEqual(before);
  await user.click(button("Cancel"));
  await user.click(button("Revise plan"));
  for (const n of [1, 2, 3, 4]) expect(done(n)).toBeChecked();
  expect(screen.queryByRole("region", { name: "Affected steps" })).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("saves the affected chain only by explicit revision and clears stale notes without touching other progress", async () => {
  const { user, current } = await revise();
  await user.click(button("Check and evidence for step 1"));
  change("Acceptance check", "Check local time");
  expect(impact()).toHaveTextContent("Affected steps · 3");
  expect(impact()).not.toHaveTextContent("PRIVATE");
  await user.click(button("Reopen affected steps"));
  for (const n of [1, 2, 3]) expect(done(n)).not.toBeChecked();
  expect(done(4)).toBeChecked();
  expect(wireWrites()).toEqual([]);
  await user.click(button("Save revision"));
  await screen.findByText("Revision 2 saved");
  expect(wireWrites()).toMatchObject([{ method: "POST", path, body: { expected_revision: 1 } }]);
  const saved = current().plan!.steps;
  expect(saved.map((step) => step.completed)).toEqual([false, false, false, true]);
  expect(saved[0]?.acceptance).toBe("Check local time");
  expect(saved.slice(0, 3).every((step) => !step.evidence)).toBe(true);
  expect(saved[3]).toMatchObject(steps[3]!);
});

it("lists a dependent with its own change only once and leaves fresh checks intact when reopening", async () => {
  const { user } = await revise();
  change("Step 1", "Check invoice date boundaries");
  change("Step 2", "Generate UTC CSV");
  const panel = within(impact());
  const direct = within(panel.getByRole("list", { name: "Changed requirements" }));
  expect(direct.getAllByRole("listitem")).toHaveLength(2);
  expect(direct.getByText("Step 2 · Generate UTC CSV")).toBeVisible();
  expect(within(panel.getByRole("list", { name: "Dependent steps" })).getByRole("listitem"))
    .toHaveTextContent("Step 3 · Verify download");
  expect(panel.getByText("Affected steps · 3")).toBeVisible();
  expect(panel.getByText("Reopening changes this draft only. Save revision to apply it. Crew tasks keep running.")).toBeVisible();
  await user.click(button("Reopen affected steps"));
  expect(panel.getAllByText("Open")).toHaveLength(3);
  expect(screen.getByLabelText("Step 2")).toHaveValue("Generate UTC CSV");
  expect(wireWrites()).toEqual([]);
});
