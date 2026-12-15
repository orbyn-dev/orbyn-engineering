import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { installMockFetch } from "../../../test-support";
import { SessionPlanDialog } from "../session-plan/SessionPlanDialog";

const path = "/api/threads/t-done/session-plan";
let api: ReturnType<typeof installMockFetch>;
const read = () => api.handle("GET", path).body as SessionPlanState;
const write = (plan: SessionPlan | null) => api.handle("POST", path, { expected_revision: read().revision, plan });
const writes = () => vi.mocked(fetch).mock.calls.filter(([url, init]) => url === path && init?.method === "POST");
const button = (name: string) => screen.findByRole("button", { name });
const initial = { id: "", title: "Invoice report", markdown: "Inspect", constraints: "Local only",
  steps: [{ id: "one", title: "Read CSV", completed: false }, { id: "two", title: "Verify", completed: false }] };

beforeEach(() => {
  api = installMockFetch();
  write(initial);
});

async function edit() {
  const user = userEvent.setup();
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await user.click(await button("Revise plan"));
  await user.type(screen.getByLabelText("Title"), " draft");
  return user;
}

it("requires each choice and combines independent edits without writing until Save revision", async () => {
  const user = await edit();
  await user.type(screen.getByLabelText("Markdown"), " dates");
  await user.click(screen.getByLabelText("Complete step 1"));
  const latest = read().plan!;
  write({ ...latest, title: "Other title", constraints: "No uploads",
    steps: [{ ...latest.steps[0]!, title: "Read all files" }, latest.steps[1]!] });
  await user.click(await button("Save revision"));
  await user.click(await button("Review combined draft"));
  const review = within(screen.getByRole("dialog", { name: "Review combined draft" }));
  const use = review.getByRole("button", { name: "Use combined draft" });
  expect(use).toBeDisabled();
  const title = within(review.getByRole("group", { name: "Title" }));
  const draft = title.getByRole("radio", { name: "Your draft" });
  expect(draft).toHaveAccessibleDescription("Invoice report draft");
  await user.click(draft);
  expect(use).toBeDisabled();
  const step = within(review.getByRole("group", { name: "Step · Read CSV" }));
  await user.click(step.getByRole("radio", { name: "Revision 2" }));
  await user.click(use);
  expect(screen.getByText("Review the combined draft before saving a new revision.")).toBeVisible();
  expect(screen.getByLabelText("Title")).toHaveValue("Invoice report draft");
  expect(screen.getByLabelText("Markdown")).toHaveValue("Inspect dates");
  expect(screen.getByLabelText("Constraints")).toHaveValue("No uploads");
  expect(screen.getByLabelText("Step 1")).toHaveValue("Read all files");
  expect(screen.getByLabelText("Complete step 1")).not.toBeChecked();
  expect(writes()).toHaveLength(1);
  expect(read().revision).toBe(2);
  await user.click(await button("Save revision"));
  expect(await screen.findByText("Revision 3 saved")).toBeVisible();
  expect(read().plan).toMatchObject({ title: "Invoice report draft", markdown: "Inspect dates", constraints: "No uploads" });
});

it("Back restores comparison and Cancel keeps the attempted edit", async () => {
  const user = await edit();
  write({ ...read().plan!, title: "Latest" });
  await user.click(await button("Save revision"));
  await user.click(await button("Compare revisions"));
  await user.click(await button("Review combined draft"));
  await user.click(screen.getByRole("radio", { name: "Revision 2" }));
  await user.click(await button("Back"));
  expect(await button("Review combined draft")).toHaveFocus();
  expect(screen.getByText("Invoice report draft")).toBeVisible();
  await user.click(await button("Cancel"));
  expect(screen.getByLabelText("Title")).toHaveValue("Invoice report draft");
  expect(writes()).toHaveLength(1);
});

it("combines independent changes but rejects a later concurrent save", async () => {
  const user = await edit();
  write({ ...read().plan!, markdown: "Revised" });
  await user.click(await button("Save revision"));
  await user.click(await button("Review combined draft"));
  expect(screen.queryByRole("radio")).toBeNull();
  await user.click(await button("Use combined draft"));
  expect(screen.getByLabelText("Markdown")).toHaveValue("Revised");
  write({ ...read().plan!, markdown: "Third" });
  await user.click(await button("Save revision"));
  expect(await screen.findByRole("alert")).toHaveTextContent("changed since revision 2");
  expect(read().plan?.markdown).toBe("Third");
  expect(writes()).toHaveLength(2);
});

it.each([false, true])("does not attach a detached or replaced plan (replacement %s)", async (replace) => {
  const user = await edit();
  write(null);
  if (replace) write({ ...initial, title: "Another plan" });
  await user.click(await button("Save revision"));
  expect(await button("Use latest revision")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Review combined draft" })).toBeNull();
  expect(writes()).toHaveLength(1);
});

it("blocks an independently introduced prerequisite cycle", async () => {
  const user = await edit();
  await user.click(await button("Prerequisites for step 1"));
  await user.click(screen.getByRole("checkbox", { name: "Verify" }));
  const latest = read().plan!;
  write({ ...latest, steps: [latest.steps[0]!, { ...latest.steps[1]!, depends_on: ["one"] }] });
  await user.click(await button("Save revision"));
  await user.click(await button("Review combined draft"));
  expect(screen.getByRole("alert")).toHaveTextContent(/prerequisites/);
  expect(await button("Use combined draft")).toBeDisabled();
  expect(writes()).toHaveLength(1);
});
