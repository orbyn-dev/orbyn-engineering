// DEVELOPMENT ONLY. Round-17 reusable-workflows preview frames: project list, save request, use request,
// delete confirm, empty and forbidden states, and the narrow sheet at 420 px.
import { click, sessionFixture } from "./crewSessionFrames.mjs";

// U2's finished conversation with the plan dock visible; the plan is the save dialog's preview source.
const workflowSessionRoute = {
  route: "**/api/crew/threads/t-approval/session",
  json: {
    ...sessionFixture,
    context: null,
    questions: [],
    shared_tasks: [],
    background_jobs: [],
    notices: [],
    deliverables: [],
    workers: sessionFixture.workers.map((worker, index) => index === 0
      ? { ...worker, group: "settled", status_label: "Idle", plan: [] }
      : worker),
  },
};
const workflowPlanRoute = {
  route: "**/api/threads/t-approval/session-plan",
  json: {
    revision: 3,
    plan: {
      id: "plan-t-approval-1",
      title: "Fix the approval timeout",
      markdown: "",
      constraints: "",
      steps: [
        { id: "plan-step-repro", title: "Reproduce the approval timeout", completed: false, owner_bot: "builder", status: "pending" },
        { id: "plan-step-fix", title: "Implement the timeout handling", completed: false, owner_bot: "builder", status: "pending" },
        { id: "plan-step-verify", title: "Verify the timeout checks", completed: false, owner_bot: "tester", status: "pending" },
      ],
    },
  },
};
const workflowStep = (over) => ({
  id: "step-fix", label: "Reproduce the failing case", kind: "work", role: "builder", depends_on: [], review: false, ...over,
});
const bugFix = {
  id: "wf-qa-1", project_id: "p-app", name: "Bug fix", step_count: 3,
  counts: { work: 1, check: 1, review: 1, delivery: 0 },
  steps: [
    workflowStep({ prompt_template: "Reproduce the failing approval case for {objective}." }),
    workflowStep({ id: "step-check", label: "Run the focused checks", kind: "check", role: "tester", depends_on: ["step-fix"], check: { kind: "command", commands: ["npm test -- approval"] }, prompt_template: "Run the focused checks for {objective}." }),
    workflowStep({ id: "step-review", label: "Review the fix", kind: "review", role: "reviewer", review: true, review_kind: "independent", depends_on: ["step-fix", "step-check"], prompt_template: "Review the fix against {objective}." }),
  ],
  created_at: "2026-12-10T09:00:00Z", updated_at: "2026-12-16T10:00:00Z",
};
const release = {
  id: "wf-qa-2", project_id: "p-app", name: "Release", step_count: 4,
  counts: { work: 1, check: 1, review: 1, delivery: 1 },
  steps: [
    workflowStep({ id: "step-notes", label: "Write the release notes" }),
    workflowStep({ id: "step-checks", label: "Run the release checks", kind: "check", role: "tester", depends_on: ["step-notes"], check: { kind: "project", commands: [] } }),
    workflowStep({ id: "step-review", label: "Review the release", kind: "review", role: "reviewer", review: true, review_kind: "independent", depends_on: ["step-notes", "step-checks"] }),
    workflowStep({ id: "step-deliver", label: "Open the release PR", kind: "delivery", role: "lead", depends_on: ["step-notes", "step-checks", "step-review"] }),
  ],
  created_at: "2026-12-11T09:00:00Z", updated_at: "2026-12-15T10:00:00Z",
};
const workflowsListRoute = {
  route: "**/api/crew/projects/p-app/workflows",
  json: { project_id: "p-app", workflows: [bugFix, release] },
};
const workflowsEmptyRoute = {
  route: "**/api/crew/projects/p-app/workflows",
  json: { project_id: "p-app", workflows: [] },
};
const workflowsForbiddenRoute = {
  route: "**/api/crew/projects/p-app/workflows",
  status: 403,
  json: { code: "forbidden", message: "You can't manage workflows in this project." },
};
const workflowPre = [workflowSessionRoute, workflowPlanRoute];
const openList = [
  click("button", "Workflows", { exact: true }),
  { do: "wait", ms: 700 },
];
const single = (more) => ({ ...more, route: "#/threads/t-approval", scenario: "crew" });

export const crewWorkflowFrames = {
  // crew-workflows-list: project workflows with counts, updated, prompts badge and Bug fix expanded.
  "crew-workflows-list": single({
    pre: [...workflowPre, workflowsListRoute],
    steps: [...openList, click("button", "Bug fix", { prefix: true })],
    wait: 1400,
  }),
  // crew-workflow-save: save-as-workflow request built from the Chief plan (no POST; instruction goes to composer).
  "crew-workflow-save": single({
    pre: [...workflowPre, workflowsListRoute],
    steps: [click("button", "Save as workflow", { exact: true }), { do: "fill", label: "Workflow name", value: "Approval triage" }],
    wait: 1500,
  }),
  // crew-workflow-use: objective input and the exact instruction placed in the Chief composer; nothing auto-runs.
  "crew-workflow-use": single({
    pre: [...workflowPre, workflowsListRoute],
    steps: [
      ...openList,
      click("button", "Use workflow “Bug fix”"),
      { do: "fill", label: "Objective", value: "Fix the approval timeout without changing the default limit" },
    ],
    wait: 1400,
  }),
  // crew-workflow-delete-confirm: Person DELETE confirmation for Release.
  "crew-workflow-delete-confirm": single({
    pre: [...workflowPre, workflowsListRoute],
    steps: [...openList, click("button", "Delete workflow “Release”")],
    wait: 1400,
  }),
  // crew-workflows-empty: no saved workflows in this project.
  "crew-workflows-empty": single({
    pre: [...workflowPre, workflowsEmptyRoute],
    steps: [...openList],
    wait: 1400,
  }),
  // crew-workflows-forbidden: honest 403 state, no list and no fake rows.
  "crew-workflows-forbidden": single({
    pre: [...workflowPre, workflowsForbiddenRoute],
    steps: [...openList],
    wait: 1400,
  }),
  // crew-workflows-narrow: the same list sheet at a 420 px window.
  "crew-workflows-narrow": single({
    width: 420,
    pre: [...workflowPre, workflowsListRoute],
    steps: [...openList, click("button", "Bug fix", { prefix: true })],
    wait: 1400,
  }),
};
