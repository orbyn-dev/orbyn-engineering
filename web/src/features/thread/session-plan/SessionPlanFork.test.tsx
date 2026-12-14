import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { saveTextFile } from "../../../lib/download";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { SessionPlanDialog } from "./SessionPlanDialog";
import { sessionPlanMarkdown } from "./sessionPlanMarkdown";
import { forkMarkdown, freshForkSteps, parseFork } from "./planForkFormat";

vi.mock("../../../lib/download", () => ({ saveTextFile: vi.fn() }));
const path = "/api/threads/t-done/session-plan";
const plan = {
  id: "", title: "Invoice export", markdown: "Inspect the CSV.", constraints: "Use local files.",
  steps: [{ id: "old-step", title: "Review dates", completed: true }],
};
let api: ReturnType<typeof installMockFetch>;
beforeEach(() => {
  vi.mocked(saveTextFile).mockReset();
  api = installMockFetch();
});
afterEach(() => { vi.unstubAllGlobals(); });

async function open(markdown = plan.markdown) {
  const user = userEvent.setup();
  const saved = api.handle("POST", path, { expected_revision: 0, plan: { ...plan, markdown } }).body as SessionPlanState;
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await screen.findByText(plan.title);
  return { user, saved };
}
const fork = () => screen.getByRole("button", { name: "Fork plan…" });

it("previews a pinned, independent copy and downloads only the reviewed text without starting work", async () => {
  const { user, saved } = await open();
  await user.click(fork());
  const preview = await screen.findByRole("region", { name: "Fork preview" });
  expect(preview).toHaveTextContent(`Forked from thread t-done · plan ${saved.plan!.id} · revision 1`);
  expect(preview.textContent).toContain('"Review dates"');
  expect(preview.textContent).not.toContain("old-step");
  expect(preview.textContent).toContain(plan.constraints);
  expect(preview.textContent).toContain(plan.markdown);
  expect(saveTextFile).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Download fork draft" }));
  expect(saveTextFile).toHaveBeenCalledWith("plan-fork-r1.md", preview.textContent, "text/markdown;charset=utf-8");
  await user.click(screen.getByRole("button", { name: "Back to plan" }));
  expect(screen.getByText("1 of 1 complete")).toBeVisible();
  expect(wireWrites()).toEqual([]);
});

it("blocks a changed source instead of silently switching revisions", async () => {
  const { user } = await open();
  api.handle("POST", path, { expected_revision: 1, plan: null });
  await user.click(fork());
  expect(await screen.findByRole("alert")).toHaveTextContent("The source plan changed");
  expect(screen.queryByRole("button", { name: "Download fork draft" })).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("counts source and checklist bytes toward the import limit", async () => {
  const { user } = await open("é".repeat(32767));
  await user.click(fork());
  expect(await screen.findByRole("alert")).toHaveTextContent("exceeds 64 KiB");
  expect(screen.queryByRole("button", { name: "Download fork draft" })).toBeNull();
  expect(wireWrites()).toEqual([]);
});

it("keeps forking behind the desktop person gate", async () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  await open();
  expect(screen.queryByRole("button", { name: "Fork plan…" })).toBeNull();
});

const portable = forkMarkdown("source", {
  ...plan, id: "plan-source", constraints: "Keep quotes \"as is\".\nNo uploads.",
  steps: [...plan.steps, { id: "old-step-2", title: "Check headers", completed: true }],
  markdown: "## Review\n\n- [x] Body only\n\n```json\n{}\n```",
}, 4);

it("previews a structured fork and creates independent open steps only on confirmation", async () => {
  const user = userEvent.setup();
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await user.click(await screen.findByRole("button", { name: "Attach plan" }));
  await user.upload(screen.getByLabelText("Local Markdown file"), new File([portable], "fork.md"));
  const fields = await screen.findByLabelText("Fork fields");
  expect(fields).toHaveTextContent(plan.title);
  expect(fields).toHaveTextContent('Keep quotes "as is". No uploads.');
  expect(fields).toHaveTextContent("Check headers");
  expect(screen.getByLabelText("Markdown")).toHaveValue("");
  await user.click(screen.getByRole("button", { name: "Use fork with checklist" }));
  expect((screen.getByLabelText("Markdown") as HTMLTextAreaElement).value).toContain("Forked from thread source · plan plan-source · revision 4");
  expect(screen.getByLabelText("Constraints")).toHaveValue('Keep quotes "as is".\nNo uploads.');
  expect(screen.getByLabelText("Complete step 1")).not.toBeChecked();
  expect(screen.getByLabelText("Complete step 2")).not.toBeChecked();
  expect(screen.queryByLabelText("Complete step 3")).toBeNull();
  expect(wireWrites()).toEqual([]);
  await user.click(screen.getByRole("button", { name: "Use as session plan" }));
  await screen.findByText("Revision 1 saved");
  const saved = (api.handle("GET", path).body as SessionPlanState).plan!;
  expect(saved.id).not.toBe("plan-source");
  expect(saved.steps.map((step) => step.title)).toEqual(["Review dates", "Check headers"]);
  expect(new Set(saved.steps.map((step) => step.id)).size).toBe(2);
  expect(saved.steps.every((step) => step.id && !step.id.startsWith("old-step") && !step.completed)).toBe(true);
});

it("offers only ordinary Markdown import on a populated draft or attached plan", async () => {
  const { user } = await open();
  await user.click(screen.getByRole("button", { name: "Revise plan" }));
  await user.upload(screen.getByLabelText("Local Markdown file"), new File([portable], "fork.md"));
  await screen.findByLabelText("Markdown preview");
  expect(screen.queryByRole("button", { name: "Use fork with checklist" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Use file in draft" }));
  expect(screen.getByLabelText("Markdown")).toHaveValue(portable);
  expect(screen.getByLabelText("Complete step 1")).toBeChecked();
  expect(screen.getByLabelText("Constraints")).toHaveValue(plan.constraints);
  expect(wireWrites()).toEqual([]);
});

it.each([
  "# Notes\n" + portable, portable.replace("v1", "v2"), portable.replace("revision 4", "revision 0"),
  portable.replace('"title":', '"id": "foreign", "title":'), portable.replace('"title":', '"title": "duplicate", "title":'),
  portable.replace('"Review dates"', '{"completed": true}'), portable.replace("Review dates", "x".repeat(301)),
  portable.replace("Check headers", "   "), portable + "é".repeat(32768),
])("ignores noncanonical or invalid fork fields (%#)", (text) => {
  expect(parseFork(text)).toBeNull();
});

it("exports checks without private notes and remaps v3 fork prerequisites to new open steps", () => {
  const source = { ...plan, id: "original", steps: [
    { ...plan.steps[0]!, acceptance: "Dates match", evidence: "Private reference" },
    { id: "dependent", title: "Export CSV", completed: true, depends_on: ["old-step"] },
  ] };
  const text = forkMarkdown("t-done", source, 3);
  expect(text).toContain("Orbyn plan fork v3");
  for (const copy of [sessionPlanMarkdown(source, 3), text]) {
    expect(copy).toContain("Dates match");
    expect(copy).not.toContain("Private reference");
  }
  const fork = freshForkSteps(parseFork(text)!.steps);
  expect(fork[0]?.acceptance).toBe("Dates match");
  expect(fork[1]?.depends_on).toEqual([fork[0]!.id]);
  expect(fork.every((row) => !row.completed && !("evidence" in row))).toBe(true);
  expect(freshForkSteps(source.steps)[0]).not.toHaveProperty("evidence");
  expect(parseFork(text.replace("Dates match", "é".repeat(1025)))).toBeNull();
  expect(parseFork(text.replace('"acceptance":', '"evidence":'))).toBeNull();
});
