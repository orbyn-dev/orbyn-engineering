// Round-17 mock for W2's reusable Crew workflows contract v1: GET list + Person DELETE only.
// No Person save/use route exists (save/use are Chief-only crew_delegate actions); request bodies are
// ignored and never stored. Types are generated from W2's Rust contract (aaf943ea5).
import type { CrewWorkflow } from "../../src/generated/CrewWorkflow.ts";
import type { CrewWorkflowCheck } from "../../src/generated/CrewWorkflowCheck.ts";
import type { CrewWorkflowCounts } from "../../src/generated/CrewWorkflowCounts.ts";
import type { CrewWorkflowRole } from "../../src/generated/CrewWorkflowRole.ts";
import type { CrewWorkflowStep } from "../../src/generated/CrewWorkflowStep.ts";
import type { CrewWorkflowStepKind } from "../../src/generated/CrewWorkflowStepKind.ts";
import type { CrewWorkflowSummary } from "../../src/generated/CrewWorkflowSummary.ts";
import type { CrewWorkflowsResponse } from "../../src/generated/CrewWorkflowsResponse.ts";
import type { MockResponse } from "./types.ts";
export type { CrewWorkflow, CrewWorkflowCheck, CrewWorkflowCounts, CrewWorkflowRole, CrewWorkflowStep, CrewWorkflowStepKind, CrewWorkflowSummary, CrewWorkflowsResponse };

const AT = "2026-12-16T09:15:00Z";
const step = (input: CrewWorkflowStep): CrewWorkflowStep => input;
const counts = (steps: CrewWorkflowStep[]): CrewWorkflowCounts => ({
  work: steps.filter((one) => one.kind === "work").length,
  check: steps.filter((one) => one.kind === "check").length,
  review: steps.filter((one) => one.kind === "review").length,
  delivery: steps.filter((one) => one.kind === "delivery").length,
});
const workflow = (id: string, projectId: string, name: string, steps: CrewWorkflowStep[], at = AT): CrewWorkflowSummary => ({
  id, project_id: projectId, name, version: 1, revision: `mock-${id}`, step_count: steps.length, counts: counts(steps), steps, created_at: at, updated_at: at,
});

const BUG_FIX_STEPS: CrewWorkflowStep[] = [
  step({ id: "step-fix", label: "Reproduce the failing case", kind: "work", role: "builder", depends_on: [], review: false,
    prompt_template: "Reproduce the failing case for {objective} and record the smallest failure." }),
  step({ id: "step-check", label: "Run the focused checks", kind: "check", role: "tester", depends_on: ["step-fix"], review: false,
    check: { kind: "command", commands: ["npm test -- approval"] },
    prompt_template: "Run the focused checks for {objective} and report each result." }),
  step({ id: "step-review", label: "Review the fix", kind: "review", role: "reviewer", depends_on: ["step-fix", "step-check"], review: true, review_kind: "independent",
    prompt_template: "Review the fix for {objective} independently and name any remaining risk." }),
];
const RELEASE_STEPS: CrewWorkflowStep[] = [
  step({ id: "step-notes", label: "Write the release notes", kind: "work", role: "builder", depends_on: [], review: false }),
  step({ id: "step-checks", label: "Run the release checks", kind: "check", role: "tester", depends_on: ["step-notes"], review: false,
    check: { kind: "project", commands: [] } }),
  step({ id: "step-review", label: "Review the release", kind: "review", role: "reviewer", depends_on: ["step-notes", "step-checks"], review: true, review_kind: "independent" }),
  step({ id: "step-deliver", label: "Open the release PR", kind: "delivery", role: "lead", depends_on: ["step-notes", "step-checks", "step-review"], review: false }),
];
const CHANGELOG_STEPS: CrewWorkflowStep[] = [
  step({ id: "step-notes", label: "Write the changelog entry", kind: "work", role: "builder", depends_on: [], review: false }),
  step({ id: "step-check", label: "Check the changelog entry", kind: "check", role: "tester", depends_on: ["step-notes"], review: false,
    check: { kind: "command", commands: ["npm test -- changelog"] } }),
  step({ id: "step-review", label: "Review the changelog entry", kind: "review", role: "reviewer", depends_on: ["step-notes", "step-check"], review: true, review_kind: "independent" }),
];

/** The workflows of a project: p-app has three (none in crew-empty); other known projects are empty. */
function rowsOf(scenario: string, projectId: string, known: readonly string[]): CrewWorkflowSummary[] | null {
  if (projectId === "locked") return [];
  if (!known.includes(projectId) && projectId !== "p-app") return null;
  if (projectId !== "p-app") return [];
  if (scenario === "crew-empty") return [];
  return [
    workflow("wf-qa-1", projectId, "Bug fix", BUG_FIX_STEPS, "2026-12-16T10:00:00Z"),
    workflow("wf-qa-3", projectId, "Changelog only", CHANGELOG_STEPS, "2026-12-16T09:20:00Z"),
    workflow("wf-qa-2", projectId, "Release", RELEASE_STEPS, "2026-12-15T10:00:00Z"),
  ].sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
}

/**
 * Mock for GET /api/crew/projects/{id}/workflows and DELETE .../workflows/{workflow_id}.
 * Unknown project -> 404; project "locked" -> 403; a crew preview off -> route absent.
 * A delete removes the workflow; a second delete or another project's id -> 404.
 */
export function createWorkflowsMock(knownProjects: () => readonly string[]) {
  const deleted = new Set<string>();
  return {
    reset() {
      deleted.clear();
    },
    handle(scenario: string, method: string, path: string, _body?: unknown): MockResponse | null {
      if (!(scenario === "crew" || scenario.startsWith("crew-"))) return null;
      const list = /^\/api\/crew\/projects\/([^/]+)\/workflows$/.exec(path);
      const one = /^\/api\/crew\/projects\/([^/]+)\/workflows\/([^/]+)$/.exec(path);
      if (!list && !one) return null;
      const projectId = decodeURIComponent((list ?? one)![1] ?? "");
      if (projectId === "locked") return { status: 403, body: { code: "forbidden", message: "You can't manage workflows in this project." } };
      const rows = rowsOf(scenario, projectId, knownProjects());
      if (rows === null) return { status: 404, body: { code: "not_found", message: "Project not found." } };
      if (list) {
        if (method !== "GET") return null;
        const workflows = rows.filter((row) => !deleted.has(row.id));
        const response: CrewWorkflowsResponse = { project_id: projectId, workflows };
        return { status: 200, body: response };
      }
      if (method !== "DELETE") return null;
      const workflowId = decodeURIComponent(one![2] ?? "");
      const found = rows.some((row) => row.id === workflowId) && !deleted.has(workflowId);
      if (!found) return { status: 404, body: { code: "not_found", message: "workflow " + workflowId + " not found" } };
      deleted.add(workflowId);
      return { status: 200, body: null };
    },
  };
}
