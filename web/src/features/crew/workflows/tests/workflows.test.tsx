import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SessionPlan } from "../../../../generated/SessionPlan";
import type { Thread } from "../../../../api/types";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { ChiefPlanDock } from "../../../thread/crew/todos/ChiefPlanDock";
import { WorkflowPlanActions } from "../WorkflowPlanActions";
import { WORKFLOW_COPY } from "../workflowContract";

interface Call { method: string; url: string; body?: unknown; }

const plan: SessionPlan = {
  id: "plan-1", title: "Fix the approval timeout", markdown: "", constraints: "",
  steps: [
    { id: "plan-step-1", title: "Reproduce the approval timeout", completed: false },
    { id: "plan-step-2", title: "Implement the timeout handling", completed: false },
    { id: "plan-step-3", title: "Verify the timeout checks", completed: false },
  ],
};

const parent: Thread = {
  id: "lead", project_id: "p1", title: "Fix the approval timeout", engine: "claude", model: "sonnet-4-6",
  cwd: "/repo", worktree: null, skill_profile: null, scratch: false,
  created_at: "2026-12-16T09:00:00Z", updated_at: "2026-12-16T10:00:00Z", active_run: null, last_run_state: null,
};

const step = (over: Record<string, unknown> = {}) => ({
  id: "step-fix", label: "Reproduce the failing case", kind: "work", role: "builder", depends_on: [], review: false, ...over,
});
const bugFix = () => ({
  id: "wf-qa-1", project_id: "p1", name: "Bug fix", step_count: 3,
  counts: { work: 1, check: 1, review: 1, delivery: 0 },
  steps: [
    step(),
    step({ id: "step-check", label: "Run the focused checks", kind: "check", role: "tester", depends_on: ["step-fix"], check: { kind: "command", commands: ["SECRET COMMAND"] } }),
    step({ id: "step-review", label: "Review the fix", kind: "review", role: "reviewer", review: true, review_kind: "independent", depends_on: ["step-fix", "step-check"], prompt_template: "SECRET PROMPT {objective}" }),
  ],
  created_at: "2026-12-16T09:00:00Z", updated_at: "2026-12-16T10:00:00Z",
});
const release = () => ({
  id: "wf-qa-2", project_id: "p1", name: "Release", step_count: 4,
  counts: { work: 1, check: 1, review: 1, delivery: 1 },
  steps: [
    step({ id: "step-notes", label: "Write the release notes" }),
    step({ id: "step-checks", label: "Run the release checks", kind: "check", role: "tester", depends_on: ["step-notes"] }),
    step({ id: "step-review", label: "Review the release", kind: "review", role: "reviewer", review: true, review_kind: "independent" }),
    step({ id: "step-deliver", label: "Open the release PR", kind: "delivery", role: "lead" }),
  ],
  created_at: "2026-12-15T09:00:00Z", updated_at: "2026-12-15T10:00:00Z",
});

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

let calls: Call[];
let list: Array<Record<string, unknown>>;
let failure: { status: number; body: unknown } | null;
let getDelay: Promise<void> | null;
let deleteStatus: number;

beforeEach(() => {
  calls = [];
  list = [bugFix(), release()];
  failure = null;
  getDelay = null;
  deleteStatus = 200;
  localStorage.clear();
  useUi.setState({ drafts: {} });
  useWorkspace.setState({ threads: {} });
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = (init?.method ?? "GET").toUpperCase();
    const body = init?.body ? JSON.parse(String(init.body)) : undefined;
    calls.push({ method, url: input, ...(body !== undefined ? { body } : {}) });
    if (getDelay) await getDelay;
    if (failure && method === "GET") return json(failure.body, failure.status);
    if (method === "GET" && /^\/api\/threads\/[^/]+\/session-plan$/.test(input)) {
      const id = input.split("/")[3];
      return json({ revision: 1, plan: id === "lead" ? plan : null });
    }
    if (method === "GET" && /^\/api\/crew\/projects\/[^/]+\/workflows$/.test(input)) {
      const projectId = input.split("/")[4]!;
      const rows = list.filter((row) => row.project_id === projectId);
      return json({ project_id: projectId, workflows: rows });
    }
    if (method === "DELETE" && /^\/api\/crew\/projects\/[^/]+\/workflows\/[^/]+$/.test(input)) {
      if (deleteStatus !== 200) return json({ code: "not_found", message: "workflow not found" }, deleteStatus);
      const id = input.split("/")[6];
      list = list.filter((row) => row.id !== id);
      return json(null);
    }
    return json({ code: "not_found", message: "Not found" }, 404);
  }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  deleteStatus = 200;
  localStorage.clear();
  useUi.setState({ drafts: {} });
  useWorkspace.setState({ threads: {} });
});

const openList = async (user: ReturnType<typeof userEvent.setup>) => {
  await user.click(screen.getByRole("button", { name: "Workflows" }));
  await screen.findByRole("heading", { name: "Workflows" });
};
const rowOf = (name: string) => screen.getByText(name).closest("li") as HTMLElement;
const nonGetCalls = () => calls.filter((call) => call.method !== "GET");

describe("workflows list", () => {
  it("loads project workflows, expands safe steps, and never shows prompt templates or check commands", async () => {
    const user = userEvent.setup();
    render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    expect(await screen.findByText("Bug fix")).toBeInTheDocument();
    expect(calls.some((call) => call.method === "GET" && call.url === "/api/crew/projects/p1/workflows")).toBe(true);
    expect(screen.getByText("Release")).toBeInTheDocument();
    const bug = rowOf("Bug fix");
    expect(within(bug).getByText("3 steps · 1 work · 1 check · 1 review")).toBeInTheDocument();
    expect(within(bug).getByText("Updated 16 Dec 2026")).toBeInTheDocument();
    expect(within(bug).getByText("Prompts included")).toBeInTheDocument();
    expect(within(rowOf("Release")).getByText("4 steps · 1 work · 1 check · 1 review · 1 delivery")).toBeInTheDocument();
    expect(within(rowOf("Release")).queryByText("Prompts included")).toBeNull();
    await user.click(within(bug).getByRole("button", { name: /^Bug fix/ }));
    expect(await screen.findByText("Reproduce the failing case")).toBeInTheDocument();
    expect(screen.getByText("Run the focused checks")).toBeInTheDocument();
    expect(screen.getByText("Review the fix")).toBeInTheDocument();
    expect(screen.getByText("Check · Tester · Command check")).toBeInTheDocument();
    expect(screen.getByText("Review · Reviewer · Independent review")).toBeInTheDocument();
    expect(document.body.textContent).not.toContain("SECRET");
    expect(screen.queryByText(/prompt_template|commands/)).toBeNull();
  });

  it("shows honest loading, empty, error, missing and forbidden states", async () => {
    const user = userEvent.setup();
    let releaseGet!: () => void;
    getDelay = new Promise<void>((resolve) => { releaseGet = resolve; });
    const view = render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    expect(screen.getByText("Loading workflows…")).toBeInTheDocument();
    releaseGet();
    await screen.findByText("Bug fix");
    view.unmount();

    calls = []; getDelay = null; list = [];
    const emptyView = render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    expect(await screen.findByRole("heading", { name: "No saved workflows yet" })).toBeInTheDocument();
    expect(screen.getByText("Save a plan as a workflow from a Chief to-do list to reuse it in this project.")).toBeInTheDocument();
    emptyView.unmount();

    failure = { status: 500, body: { code: "unavailable", message: "The workflows service didn't answer." } };
    const errorView = render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    expect(await screen.findByRole("heading", { name: "Couldn't load workflows" })).toBeInTheDocument();
    expect(screen.getByText("The workflows service didn't answer.")).toBeInTheDocument();
    failure = null;
    list = [bugFix(), release()];
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Bug fix")).toBeInTheDocument();
    errorView.unmount();

    failure = { status: 403, body: { code: "forbidden", message: "You can't manage workflows in this project." } };
    const forbiddenView = render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    expect(await screen.findByRole("heading", { name: "You can't view workflows in this project" })).toBeInTheDocument();
    expect(screen.getByText("You can't manage workflows in this project.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    forbiddenView.unmount();

    failure = { status: 404, body: { code: "not_found", message: "project p1 not found" } };
    render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    expect(await screen.findByRole("heading", { name: WORKFLOW_COPY.projectUnavailable })).toBeInTheDocument();
    expect(screen.getByText("project p1 not found")).toBeInTheDocument();
  });

  it("isolates workflows per project when the project changes", async () => {
    const user = userEvent.setup();
    list = [bugFix(), { ...release(), project_id: "p2", id: "wf-p2-1", name: "Other project flow" }];
    const view = render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    expect(await screen.findByText("Bug fix")).toBeInTheDocument();
    expect(screen.queryByText("Other project flow")).toBeNull();
    view.rerender(<WorkflowPlanActions threadId="lead" projectId="p2" plan={plan} />);
    expect(await screen.findByText("Other project flow")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByText("Bug fix")).toBeNull());
    expect(calls.filter((call) => call.method === "GET").map((call) => call.url)).toEqual(expect.arrayContaining(["/api/crew/projects/p1/workflows", "/api/crew/projects/p2/workflows"]));
  });
});

describe("delete workflow", () => {
  it("confirms before deleting, calls the Person route, then refreshes; cancel makes no request", async () => {
    const user = userEvent.setup();
    render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    await screen.findByText("Release");
    await user.click(screen.getByRole("button", { name: "Delete workflow “Release”" }));
    expect(await screen.findByRole("heading", { name: "Delete workflow “Release”?" })).toBeInTheDocument();
    expect(screen.getByText("This removes it for everyone in this project. Existing goals keep their plan.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(nonGetCalls()).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Delete workflow “Release”" }));
    await user.click(await screen.findByRole("button", { name: "Delete workflow" }));
    expect(await screen.findByText("Deleted workflow “Release”.")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByText("Release")).toBeNull());
    expect(nonGetCalls()).toEqual([{ method: "DELETE", url: "/api/crew/projects/p1/workflows/wf-qa-2" }]);
    expect(screen.getByText("Bug fix")).toBeInTheDocument();
  });

  it("surfaces a second delete as W2's not-found copy and refreshes the list", async () => {
    const user = userEvent.setup();
    deleteStatus = 404;
    render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    await screen.findByText("Bug fix");
    await user.click(screen.getByRole("button", { name: "Delete workflow “Bug fix”" }));
    await user.click(await screen.findByRole("button", { name: "Delete workflow" }));
    expect(await screen.findByText(WORKFLOW_COPY.notFound)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Delete workflow “Bug fix”?" })).toBeInTheDocument();
    const gets = calls.filter((call) => call.method === "GET" && call.url === "/api/crew/projects/p1/workflows");
    await waitFor(() => expect(gets.length).toBeGreaterThanOrEqual(2));
  });
});

describe("save workflow request", () => {
  it("validates the name, places the exact Chief instruction without POSTing, and confirms only after a refreshed list shows it", async () => {
    const user = userEvent.setup();
    render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await user.click(screen.getByRole("button", { name: "Save as workflow" }));
    expect(await screen.findByRole("heading", { name: "Save as workflow" })).toBeInTheDocument();
    expect(screen.getByText(WORKFLOW_COPY.saveNote)).toBeInTheDocument();
    expect(screen.getByText("Reproduce the approval timeout")).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("button", { name: "Ask Chief to save" })).toBeEnabled());
    await user.click(screen.getByRole("button", { name: "Ask Chief to save" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(WORKFLOW_COPY.nameInvalid);
    expect(useUi.getState().drafts["lead"]).toBeUndefined();
    await user.type(screen.getByLabelText("Workflow name"), "Bug fix");
    await user.click(screen.getByRole("button", { name: "Ask Chief to save" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(WORKFLOW_COPY.duplicate("Bug fix"));
    expect(useUi.getState().drafts["lead"]).toBeUndefined();
    await user.clear(screen.getByLabelText("Workflow name"));
    await user.type(screen.getByLabelText("Workflow name"), "Approval triage");
    await user.click(screen.getByRole("button", { name: "Ask Chief to save" }));
    await waitFor(() => expect(screen.queryByRole("heading", { name: "Save as workflow" })).toBeNull());
    expect(useUi.getState().drafts["lead"]).toBe("Save this plan as a reusable workflow named \"Approval triage\". Include step prompts: yes.");
    expect(nonGetCalls()).toHaveLength(0);
    expect(screen.getByText("Save request for “Approval triage” is in the Chief composer. Send it to save this plan.")).toBeInTheDocument();
    expect(screen.queryByText("Saved workflow “Approval triage”.")).toBeNull();
    // Chief has not saved it yet: opening the list shows the request waiting, never a fake saved row.
    await user.click(screen.getByRole("button", { name: "View workflows" }));
    await screen.findByRole("heading", { name: "Workflows" });
    expect(await screen.findByText(/Save request for “Approval triage” is waiting for Chief/)).toBeInTheDocument();
    expect(screen.queryByText("Approval triage")).toBeNull();
    // Now the Chief saved it: a refreshed list confirms it.
    list = [...list, { ...bugFix(), id: "wf-qa-3", name: "Approval triage", step_count: 3 }];
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    expect((await screen.findAllByText("Saved workflow “Approval triage”.")).length).toBeGreaterThan(0);
    expect(screen.getAllByText("Approval triage").length).toBeGreaterThan(0);
    expect(nonGetCalls()).toHaveLength(0);
  });

  it("keeps an existing Chief draft and records include-prompts=no when the toggle is off", async () => {
    const user = userEvent.setup();
    useUi.setState({ drafts: { lead: "Existing draft" } });
    render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await user.click(screen.getByRole("button", { name: "Save as workflow" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Ask Chief to save" })).toBeEnabled());
    await user.type(screen.getByLabelText("Workflow name"), "Second try");
    await user.click(screen.getByLabelText("Include step prompts"));
    await user.click(screen.getByRole("button", { name: "Ask Chief to save" }));
    await waitFor(() => expect(screen.queryByRole("heading", { name: "Save as workflow" })).toBeNull());
    expect(useUi.getState().drafts["lead"]).toBe(
      "Existing draft\n\nSave this plan as a reusable workflow named \"Second try\". Include step prompts: no.");
    expect(nonGetCalls()).toHaveLength(0);
  });
});

describe("use workflow request", () => {
  it("requires a one-line objective, shows the exact instruction, and places it in the Chief composer without sending or running", async () => {
    const user = userEvent.setup();
    render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    await user.click(await screen.findByRole("button", { name: "Use workflow “Bug fix”" }));
    expect(await screen.findByRole("heading", { name: "Use workflow" })).toBeInTheDocument();
    expect(screen.getByText(WORKFLOW_COPY.useNote)).toBeInTheDocument();
    const primary = screen.getByRole("button", { name: "Put request in Chief composer" });
    expect(primary).toBeDisabled();
    expect(screen.getByText(/Use the saved workflow "Bug fix" \(wf-qa-1\) for this goal's plan\. Objective: …/)).toBeInTheDocument();
    await user.type(screen.getByLabelText("Objective"), "Fix the approval timeout");
    expect(await screen.findByText("Use the saved workflow \"Bug fix\" (wf-qa-1) for this goal's plan. Objective: Fix the approval timeout")).toBeInTheDocument();
    expect(primary).toBeEnabled();
    await user.click(primary);
    await waitFor(() => expect(screen.queryByRole("heading", { name: "Use workflow" })).toBeNull());
    expect(useUi.getState().drafts["lead"]).toBe("Use the saved workflow \"Bug fix\" (wf-qa-1) for this goal's plan. Objective: Fix the approval timeout");
    expect(nonGetCalls()).toHaveLength(0);
    expect(screen.getByText("Workflow request is in the Chief composer. Review and send it to start the plan.")).toBeInTheDocument();
  });

  it("rejects an over-long objective, appends to an existing draft, and returns to the list on Cancel", async () => {
    const user = userEvent.setup();
    useUi.setState({ drafts: { lead: "Existing draft" } });
    render(<WorkflowPlanActions threadId="lead" projectId="p1" plan={plan} />);
    await openList(user);
    await user.click(await screen.findByRole("button", { name: "Use workflow “Bug fix”" }));
    const input = await screen.findByLabelText("Objective");
    fireEvent.change(input, { target: { value: "a".repeat(201) } });
    expect(await screen.findByRole("alert")).toHaveTextContent(WORKFLOW_COPY.objectiveInvalid);
    expect(screen.getByRole("button", { name: "Put request in Chief composer" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(await screen.findByRole("heading", { name: "Workflows" })).toBeInTheDocument();
    expect(useUi.getState().drafts["lead"]).toBe("Existing draft");
    await user.click(screen.getByRole("button", { name: "Use workflow “Bug fix”" }));
    await user.type(await screen.findByLabelText("Objective"), "Fix it");
    await user.click(screen.getByRole("button", { name: "Put request in Chief composer" }));
    await waitFor(() => expect(screen.queryByRole("heading", { name: "Use workflow" })).toBeNull());
    expect(useUi.getState().drafts["lead"]).toBe("Existing draft\n\nUse the saved workflow \"Bug fix\" (wf-qa-1) for this goal's plan. Objective: Fix it");
    expect(nonGetCalls()).toHaveLength(0);
  });
});

describe("Chief plan dock mount", () => {
  it("shows Save as workflow and Workflows only when a current plan has steps and the thread's project is known", async () => {
    useWorkspace.setState({ threads: { lead: parent } });
    const view = render(<ChiefPlanDock threadId="lead" />);
    expect(await screen.findByRole("button", { name: "Workflows" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save as workflow" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^To-dos/ })).toBeInTheDocument();
    view.unmount();

    useWorkspace.setState({ threads: {} });
    render(<ChiefPlanDock threadId="lead" />);
    await flush();
    expect(screen.queryByRole("button", { name: "Workflows" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Save as workflow" })).toBeNull();
  });
});
