import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { saveTextFile } from "../../../lib/download";
import { installMockFetch } from "../../../test-support";
import { SessionPlanDialog } from "./SessionPlanDialog";
import { sessionPlanMarkdown } from "./sessionPlanMarkdown";

vi.mock("../../../lib/download", () => ({ saveTextFile: vi.fn() }));

const path = "/api/threads/t-done/session-plan";
const original = {
  id: "", title: "Invoice exports", markdown: "# Invoice exports\n\nKeep UTF-8 ✓", constraints: "Local only\nKeep headers",
  steps: [{ id: "private-step", title: "Check CSV", completed: true }, { id: "second-id", title: "Review", completed: false }],
};
let api: ReturnType<typeof installMockFetch>;
const read = () => api.handle("GET", path).body as SessionPlanState;
const write = (plan: SessionPlanState["plan"]) => api.handle("POST", path, { expected_revision: read().revision, plan });
const button = (name: string) => screen.findByRole("button", { name });
const open = () => {
  const user = userEvent.setup();
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  return user;
};
const revise = () => write({ ...read().plan!, title: "Current title", constraints: "Changed", steps: [] });

beforeEach(() => {
  vi.mocked(saveTextFile).mockReset();
  api = installMockFetch();
  write(original);
});
afterEach(() => { vi.unstubAllGlobals(); });

it("exports only the selected saved snapshot, with a portable checklist and no internal identities", async () => {
  const first = read();
  revise();
  const user = open();
  await user.click(await button("Export Markdown"));
  expect(saveTextFile).toHaveBeenCalledWith("session-plan-r2.md", expect.stringContaining("Current title"), "text/markdown;charset=utf-8");
  await user.click(await button("Compare revisions"));
  await user.click(await button("Export revision 1 as Markdown"));
  const text = sessionPlanMarkdown(first.plan!, 1);
  expect(saveTextFile).toHaveBeenLastCalledWith("session-plan-r1.md", text, "text/markdown;charset=utf-8");
  expect(text.match(/# Invoice exports/g)).toHaveLength(1);
  expect(text).toContain("Local only\n    Keep headers");
  expect(text).toContain("- [x] Check CSV\n- [ ] Review");
  expect(text).toContain("Keep UTF-8 ✓");
  expect(text).not.toContain(first.plan!.id);
  expect(text).not.toContain("private-step");
  expect(read().revision).toBe(2);
});

it("reports a failed download and allows retry without revising the plan", async () => {
  vi.mocked(saveTextFile).mockImplementationOnce(() => { throw new Error("blocked"); });
  const user = open();
  await user.click(await button("Export Markdown"));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t download");
  await user.click(await button("Export Markdown"));
  expect(screen.queryByRole("alert")).toBeNull();
  expect(read().revision).toBe(1);
});

it("restores as an editable draft and appends only after confirmation, retaining plan and step IDs", async () => {
  const first = read();
  revise();
  const user = open();
  await user.click(await button("Compare revisions"));
  await user.click(await button("Restore revision 1 as draft"));
  expect(screen.getByLabelText("Title")).toHaveValue(original.title);
  expect(screen.getByLabelText("Constraints")).toHaveValue(original.constraints);
  expect(screen.getByLabelText("Complete step 1")).toBeChecked();
  expect(read().revision).toBe(2);
  await user.click(await button("Cancel"));
  expect(read().plan?.title).toBe("Current title");
  await user.click(await button("Compare revisions"));
  await user.click(await button("Restore revision 1 as draft"));
  await user.click(await button("Save revision"));
  expect(await screen.findByText("Revision 3 saved")).toBeVisible();
  expect(read()).toEqual({ revision: 3, plan: first.plan });
});

it("never overwrites a concurrent change when saving a restored draft", async () => {
  revise();
  const user = open();
  await user.click(await button("Compare revisions"));
  await user.click(await button("Restore revision 1 as draft"));
  write({ ...read().plan!, title: "Changed elsewhere" });
  await user.click(await button("Save revision"));
  expect(await screen.findByRole("alert")).toHaveTextContent("Nothing was saved");
  await user.click(await button("Cancel"));
  expect(screen.getByLabelText("Title")).toHaveValue(original.title);
  expect(read().plan?.title).toBe("Changed elsewhere");
});

it("allows a detached snapshot to become a new attachment with a fresh identity", async () => {
  const first = read();
  write(null);
  const user = open();
  await user.click(await button("Compare revisions"));
  await user.click(await button("Restore revision 1 as draft"));
  expect(read().plan).toBeNull();
  await user.click(await button("Use as session plan"));
  expect(await screen.findByText("Revision 3 saved")).toBeVisible();
  expect(read().plan?.id).not.toBe(first.plan!.id);
  expect(read().plan?.steps).toEqual(first.plan!.steps);
});

it("blocks tombstones and revisions of unrelated active plans", async () => {
  write(null);
  write({ ...original, title: "Other plan" });
  const user = open();
  await user.click(await button("Compare revisions"));
  expect(await button("Restore revision 2 as draft")).toBeDisabled();
  await user.click(screen.getByLabelText("From revision"));
  await user.click(screen.getByRole("option", { name: "Revision 1" }));
  expect(await button("Restore revision 1 as draft")).toBeDisabled();
  expect(screen.getByText(/different plan is attached/)).toBeVisible();
  expect(read().plan?.title).toBe("Other plan");
});

it("keeps comparison read-only without desktop person capability", async () => {
  revise();
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  const user = open();
  await user.click(await button("Compare revisions"));
  expect(await screen.findByLabelText("From revision")).toBeVisible();
  expect(screen.queryByRole("button", { name: /Restore|Export/ })).toBeNull();
});

it("explicitly clears a new prerequisite when restoring a revision from before it existed", async () => {
  const current = read().plan!;
  write({ ...current, steps: [current.steps[0]!, { ...current.steps[1]!, depends_on: ["private-step"] }] });
  const user = open();
  await user.click(await button("Compare revisions"));
  expect(screen.getByText("Requires Check CSV")).toBeVisible();
  await user.click(await button("Restore revision 1 as draft"));
  await user.click(await button("Save revision"));
  expect(await screen.findByText("Revision 3 saved")).toBeVisible();
  expect(read().plan?.steps[1]?.depends_on).toEqual([]);
});

it("compares acceptance and private notes and clears both when restoring an earlier open step", async () => {
  const current = read().plan!;
  write({ ...current, steps: [current.steps[0]!, { ...current.steps[1]!, acceptance: "Check export", evidence: "Private review" }] });
  const user = open();
  await user.click(await button("Compare revisions"));
  expect(await screen.findByText("Check export")).toBeVisible();
  expect(screen.getByText("Private review")).toBeVisible();
  expect(screen.getAllByText(/Changed/)).toHaveLength(2);
  await user.click(await button("Restore revision 1 as draft"));
  await user.click(await button("Save revision"));
  expect(await screen.findByText("Revision 3 saved")).toBeVisible();
  expect(read().plan?.steps[1]).toMatchObject({ acceptance: "", evidence: "" });
});
