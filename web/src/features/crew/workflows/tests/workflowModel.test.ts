import { describe, expect, it } from "vitest";
import { ApiFailure } from "../../../../api/client";
import {
  appendInstruction,
  deleteFailureCopy,
  listFailureCopy,
  readWorkflowsResponse,
  saveWorkflowInstruction,
  workflowUseInstruction,
  validateWorkflowName,
  validateWorkflowObjective,
  workflowCountsLine,
  workflowStepMeta,
  workflowUpdatedLabel,
  WORKFLOW_COPY,
} from "../workflowContract";

const step = (over: Record<string, unknown> = {}) => ({
  id: "step-fix", label: "Reproduce the failing case", kind: "work", role: "builder",
  depends_on: [], review: false, ...over,
});
const workflow = (over: Record<string, unknown> = {}) => ({
  id: "wf-qa-1", project_id: "p1", name: "Bug fix", step_count: 3,
  counts: { work: 1, check: 1, review: 1, delivery: 0 },
  steps: [
    step(),
    step({ id: "step-check", label: "Run the focused checks", kind: "check", role: "tester", depends_on: ["step-fix"], check: { kind: "command", commands: ["SECRET COMMAND --token"] } }),
    step({ id: "step-review", label: "Review the fix", kind: "review", role: "reviewer", review: true, review_kind: "independent", prompt_template: "SECRET PROMPT {objective}" }),
  ],
  created_at: "2026-12-16T09:00:00Z", updated_at: "2026-12-16T10:00:00Z", ...over,
});

describe("workflow contract adapter", () => {
  it("keeps only a safe step view: prompt templates and check commands never enter the view", () => {
    const view = readWorkflowsResponse({ project_id: "p1", workflows: [workflow()] }, "p1");
    expect(view.workflows).toHaveLength(1);
    const saved = view.workflows[0]!;
    expect(saved.name).toBe("Bug fix");
    expect(saved.has_prompts).toBe(true);
    expect(saved.steps.map((entry) => entry.label)).toEqual(["Reproduce the failing case", "Run the focused checks", "Review the fix"]);
    expect(saved.steps[1]!.check_kind).toBe("command");
    expect(saved.steps[2]!.review_kind).toBe("independent");
    const serialized = JSON.stringify(saved);
    expect(serialized).not.toContain("SECRET");
    expect(serialized).not.toContain("prompt_template");
    expect(serialized).not.toContain("commands");
  });

  it("sorts by name and derives counts/steps when the service omits or zeroes them", () => {
    const view = readWorkflowsResponse({ workflows: [workflow({ id: "wf-2", name: "Release" }), workflow({ id: "wf-1", name: "bug fix" })], project_id: "p1" }, "p1");
    expect(view.workflows.map((entry) => entry.name)).toEqual(["bug fix", "Release"]);
    const derived = readWorkflowsResponse({ project_id: "p1", workflows: [{ id: "wf-3", name: "Derived", steps: [step()] }] }, "p1").workflows[0]!;
    expect(derived.counts).toEqual({ work: 1, check: 0, review: 0, delivery: 0 });
    expect(derived.step_count).toBe(1);
    expect(derived.has_prompts).toBe(false);
  });

  it("handles malformed responses without inventing workflows", () => {
    expect(readWorkflowsResponse(null, "p1")).toEqual({ project_id: "p1", workflows: [] });
    expect(readWorkflowsResponse({ workflows: [{ id: "", name: "" }, step()] }, "p2")).toEqual({ project_id: "p2", workflows: [] });
  });
});

describe("workflow copy and labels", () => {
  it("formats counts and step metadata from the safe fields only", () => {
    const saved = readWorkflowsResponse({ project_id: "p1", workflows: [workflow()] }, "p1").workflows[0]!;
    expect(workflowCountsLine(saved)).toBe("3 steps · 1 work · 1 check · 1 review");
    expect(workflowCountsLine({ step_count: 4, counts: { work: 2, check: 2, review: 0, delivery: 1 } })).toBe("4 steps · 2 work · 2 checks · 1 delivery");
    expect(workflowStepMeta(saved.steps[1]!)).toBe("Check · Tester · Command check");
    expect(workflowStepMeta(saved.steps[2]!)).toBe("Review · Reviewer · Independent review");
    expect(workflowUpdatedLabel("2026-12-16T10:00:00Z")).toBe("Updated 16 Dec 2026");
    expect(workflowUpdatedLabel("not a date")).toBe("");
  });

  it("prechecks names with W2's exact copy: blank/too long/multiline, duplicate, and cap", () => {
    expect(validateWorkflowName("  ", [])).toEqual({ ok: false, error: WORKFLOW_COPY.nameInvalid });
    expect(validateWorkflowName("x".repeat(81), [])).toEqual({ ok: false, error: WORKFLOW_COPY.nameInvalid });
    expect(validateWorkflowName("a\nb", [])).toEqual({ ok: false, error: WORKFLOW_COPY.nameInvalid });
    expect(validateWorkflowName("  Bug fix  ", ["BUG FIX"])).toEqual({ ok: false, error: WORKFLOW_COPY.duplicate("Bug fix") });
    expect(validateWorkflowName("New name", Array.from({ length: 20 }, (_, i) => "wf" + i))).toEqual({ ok: false, error: WORKFLOW_COPY.cap });
    expect(validateWorkflowName("  New name  ", ["Bug fix"])).toEqual({ ok: true, name: "New name" });
  });

  it("requires a one-line objective up to 200 characters", () => {
    expect(validateWorkflowObjective(" ")).toEqual({ ok: false, error: WORKFLOW_COPY.objectiveInvalid });
    expect(validateWorkflowObjective("a".repeat(201))).toEqual({ ok: false, error: WORKFLOW_COPY.objectiveInvalid });
    expect(validateWorkflowObjective("a\nb")).toEqual({ ok: false, error: WORKFLOW_COPY.objectiveInvalid });
    expect(validateWorkflowObjective("  Fix the timeout  ")).toEqual({ ok: true, objective: "Fix the timeout" });
  });

  it("builds the exact Chief-composer instructions W2 accepts, never a POST", () => {
    expect(saveWorkflowInstruction("Bug fix", true)).toBe("Save this plan as a reusable workflow named \"Bug fix\". Include step prompts: yes.");
    expect(saveWorkflowInstruction("Bug fix", false)).toBe("Save this plan as a reusable workflow named \"Bug fix\". Include step prompts: no.");
    expect(workflowUseInstruction({ id: "wf-qa-1", name: "Bug fix" }, "  Fix the approval timeout  ")).toBe(
      "Use the saved workflow \"Bug fix\" (wf-qa-1) for this goal's plan. Objective: Fix the approval timeout");
    expect(appendInstruction("", "one")).toBe("one");
    expect(appendInstruction("Existing draft\n", "one")).toBe("Existing draft\n\none");
  });

  it("maps failures honestly: 403 forbidden, 404 missing project, 500 retryable, delete 404 as not found", () => {
    expect(listFailureCopy(new ApiFailure("forbidden", "You can't manage workflows.", 403))).toEqual({ kind: "forbidden", title: "You can't view workflows in this project", body: "You can't manage workflows." });
    expect(listFailureCopy(new ApiFailure("not_found", "project p1 not found", 404))).toEqual({ kind: "missing", title: "This project isn't available.", body: "project p1 not found" });
    expect(listFailureCopy(new ApiFailure("boom", "Service down.", 500))).toEqual({ kind: "error", title: "Couldn't load workflows", body: "Service down." });
    const mapped = deleteFailureCopy(new ApiFailure("not_found", "workflow wf-1 not found", 404));
    expect(mapped.message).toBe("That workflow was not found in this project.");
    expect(mapped.status).toBe(404);
    const forbidden = new ApiFailure("local_only", "Do this from the computer the app runs on.", 403);
    expect(deleteFailureCopy(forbidden)).toBe(forbidden);
  });
});
