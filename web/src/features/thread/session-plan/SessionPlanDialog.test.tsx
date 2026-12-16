import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import * as assignments from "../../../api/planAssignments";
import { dataChanged } from "../../../api/shell";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { startDataRefresh } from "../../../lib/dataRefresh";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { SessionPlanDialog } from "./SessionPlanDialog";
import { TimelineThread } from "../timeline/timelineThread";
import { PlanCard } from "../plan/PlanCard";

const path = "/api/threads/t-done/session-plan";
let api: ReturnType<typeof installMockFetch>;
const state = () => api.handle("GET", path).body as SessionPlanState;
const writes = () => vi.mocked(fetch).mock.calls.filter(([url, init]) => url === path && init?.method === "POST");
const proposal = "# Invoice exports\n\nVerify the CSV.";
const button = (name: string) => screen.findByRole("button", { name });
const initial = { id: "", title: "Invoice exports", markdown: proposal, constraints: "Read only", steps: [{ id: "step-a", title: "Check CSV", completed: false }] };

beforeEach(() => { api = installMockFetch(); });
afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ crewPreview: false });
});

it("eng2-plan-attach: reviews a proposal, saves explicitly and keeps step IDs through a revision", async () => {
  const user = userEvent.setup();
  render(<TimelineThread value="t-done"><PlanCard text={proposal} /></TimelineThread>);
  await user.click(await button("Plan actions"));
  await user.click(await screen.findByRole("menuitem", { name: "Use as session plan" }));
  expect(await screen.findByLabelText("Title")).toHaveValue("Invoice exports");
  expect(screen.getByLabelText("Markdown")).toHaveValue(proposal);
  expect(writes()).toHaveLength(0);
  await user.click(await button("Add step"));
  expect(await button("Use as session plan")).toBeDisabled();
  await user.type(screen.getByRole("textbox", { name: "Step 1" }), "Check CSV");
  await user.click(await button("Use as session plan"));
  expect(await screen.findByText("0 of 1 complete")).toBeVisible();
  const first = state();
  await user.click(await button("Revise plan"));
  await user.click(screen.getByRole("checkbox", { name: "Complete step 1" }));
  await user.click(await button("Save revision"));
  expect(await screen.findByText("1 of 1 complete")).toBeVisible();
  expect(state()).toMatchObject({ revision: 2, plan: { id: first.plan!.id, steps: [{ id: first.plan!.steps[0]!.id, completed: true }] } });
  await user.click(await button("Compare revisions"));
  expect(await screen.findByLabelText("From revision")).toHaveTextContent("Revision 1");
  expect(screen.getByLabelText("To revision")).toHaveTextContent("Revision 2");
  expect(screen.getAllByText(/Changed/)).toHaveLength(2);
  expect(writes()).toHaveLength(2);
});

it("eng2-plan-detach: cancelling leaves the active plan, confirming records an explicit null", async () => {
  const user = userEvent.setup();
  api.handle("POST", path, { expected_revision: 0, plan: initial });
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await user.click(await button("Detach plan"));
  await user.click(await button("Cancel"));
  expect(writes()).toHaveLength(0);
  await user.click(await button("Detach plan"));
  await user.click(await button("Detach plan"));
  expect(await screen.findByText("Plan detached")).toBeVisible();
  expect(state()).toEqual({ revision: 2, plan: null });
  expect(writes()).toHaveLength(1);
});

it("eng2-plan-conflict: compares a stale draft and the server revision without replaying it", async () => {
  const user = userEvent.setup();
  api.handle("POST", path, { expected_revision: 0, plan: initial });
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await user.click(await button("Revise plan"));
  await user.type(screen.getByLabelText("Title"), " — draft");
  api.handle("POST", path, { expected_revision: 1, plan: { ...state().plan!, title: "Newer title" } });
  await user.click(await button("Save revision"));
  await user.click(await button("Compare revisions"));
  expect(screen.getByText("Invoice exports — draft")).toBeVisible();
  expect(screen.getByText("Newer title")).toBeVisible();
  await user.click(await button("Cancel"));
  expect(screen.getByLabelText("Title")).toHaveValue("Invoice exports — draft");
  await user.click(await button("Save revision"));
  await user.click(await button("Use latest revision"));
  expect(screen.getByText("Newer title")).toBeVisible();
  expect(writes()).toHaveLength(2);
  expect(state().revision).toBe(2);
});

it("eng2-plan-active: failed reads offer retry and failed saves preserve the draft", async () => {
  const user = userEvent.setup();
  api.fail(path, 1, 503, "unavailable", "Plan unavailable", "GET");
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  const error = await screen.findByRole("alert");
  expect(screen.queryByText("No plan attached")).toBeNull();
  await user.click(within(error).getByRole("button", { name: "Retry" }));
  await user.click(await button("Attach plan"));
  await user.type(screen.getByLabelText("Title"), "Check invoices");
  api.fail(path, 1, 503, "unavailable", "Could not save", "POST");
  await user.click(await button("Use as session plan"));
  await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Could not save"));
  expect(screen.getByLabelText("Title")).toHaveValue("Check invoices");
  expect(state().revision).toBe(0);
});

it("previews inert Markdown and requires both using the draft and saving before replacing the pinned copy", async () => {
  const user = userEvent.setup();
  const local = "# Invoice exports\n\n<script>neverRun()</script>";
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  await user.click(await button("Attach plan"));
  await user.upload(screen.getByLabelText("Local Markdown file"), new File([local], "invoice.md"));
  const preview = await screen.findByLabelText("Markdown preview");
  expect(preview).toHaveTextContent("<script>neverRun()</script>");
  expect(preview.querySelector("script")).toBeNull();
  expect(screen.getByLabelText("Markdown")).toHaveValue("");
  await user.click(await button("Use file in draft"));
  expect(screen.getByLabelText("Markdown")).toHaveValue(local);
  expect(writes()).toHaveLength(0);
  await user.click(await button("Use as session plan"));
  await user.click(await button("Revise plan"));
  await user.upload(screen.getByLabelText("Local Markdown file"), new File(["# Invoice exports\n\nNew text"], "invoice.md"));
  expect(await screen.findByText("Current draft · line 3")).toBeVisible();
  expect(screen.getByText("New text")).toBeVisible();
  expect(state().plan?.markdown).toBe(local);
  await user.click(await button("Use file in draft"));
  await user.click(await button("Save revision"));
  expect(await screen.findByText("Revision 2 saved")).toBeVisible();
  expect(state().plan?.markdown).toBe("# Invoice exports\n\nNew text");
});

it.each([
  [new File(["x"], "plan.sh"), "Choose a .md or .markdown file."],
  [new File(["x".repeat(65537)], "plan.md"), "Choose a Markdown file no larger than 64 KiB."],
  [new File([new Uint8Array([255])], "plan.md"), "Choose a UTF-8 Markdown file."],
  [new File(["\0"], "plan.md"), "Choose a non-empty Markdown text file."],
] as const)("rejects invalid imports without replacing the draft (%#)", async (file, message) => {
  const user = userEvent.setup({ applyAccept: false });
  render(<SessionPlanDialog threadId="t-done" proposal={proposal} onClose={vi.fn()} />);
  await user.upload(await screen.findByLabelText("Local Markdown file"), file);
  expect(await screen.findByRole("alert")).toHaveTextContent(message);
  expect(screen.getByLabelText("Markdown")).toHaveValue(proposal);
  expect(writes()).toHaveLength(0);
});

it.each(["desktop_required", "person_required"])("explains %s and preserves the unsaved plan", async (code) => {
  const user = userEvent.setup();
  api.fail(path, 1, 403, code, "Forbidden", "POST");
  render(<SessionPlanDialog threadId="t-done" proposal={proposal} onClose={vi.fn()} />);
  await user.click(await button("Use as session plan"));
  expect(await screen.findByRole("alert")).toHaveTextContent("Open this session in the desktop app to change its plan. Nothing was saved.");
  expect(screen.getByLabelText("Markdown")).toHaveValue(proposal);
  expect(state().revision).toBe(0);
});

it("keeps saved plans readable in a browser without offering person-only actions", async () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  try {
    api.handle("POST", path, { expected_revision: 0, plan: initial });
    render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
    expect(await screen.findByText(initial.title)).toBeVisible();
    expect(screen.getByText(/desktop app to attach/)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Revise plan" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Detach plan" })).toBeNull();
    expect(writes()).toHaveLength(0);
  } finally {
    vi.stubGlobal("__ORBYN_PREVIEWS__", true);
  }
});

it("refuses a step if its revision changes after selection was confirmed", async () => {
  api.handle("POST", path, { expected_revision: 0, plan: initial });
  const first = state();
  const target = { projectId: "p-app", thread_id: "t-done", plan_id: first.plan!.id,
    revision: first.revision, step_id: first.plan!.steps[0]!.id };
  api.handle("POST", path, { expected_revision: first.revision, plan: { ...first.plan!, title: "Changed after selection" } });
  render(<SessionPlanDialog threadId="t-done" target={target} onClose={vi.fn()} />);
  expect(await screen.findByRole("alert")).toHaveTextContent("This step changed");
  expect(screen.queryByText("Changed after selection")).toBeNull();
});

it("refreshes the displayed plan live when a session_plan data_changed event arrives", async () => {
  const stop = startDataRefresh();
  try {
    api.handle("POST", path, { expected_revision: 0, plan: initial });
    render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
    expect(await screen.findByText("0 of 1 complete")).toBeVisible();
    const saved = state().plan!;
    api.handle("POST", path, {
      expected_revision: 1,
      plan: {
        ...saved,
        steps: [{ ...saved.steps[0]!, completed: true, owner_bot: "builder", status: "completed" }],
      },
    });
    act(() => {
      dataChanged("session_plan:t-done");
    });
    expect(await screen.findByText("1 of 1 complete", {}, { timeout: 2000 })).toBeVisible();
  } finally {
    stop();
  }
});

it("keeps a search-targeted dialog open when a live session_plan refresh bumps revision", async () => {
  const stop = startDataRefresh();
  try {
    api.handle("POST", path, { expected_revision: 0, plan: initial });
    const first = state();
    const target = {
      projectId: "p-app",
      thread_id: "t-done",
      plan_id: first.plan!.id,
      revision: first.revision,
      step_id: first.plan!.steps[0]!.id,
    };
    render(<SessionPlanDialog threadId="t-done" target={target} onClose={vi.fn()} />);
    expect(await screen.findByText("0 of 1 complete")).toBeVisible();
    api.handle("POST", path, {
      expected_revision: 1,
      plan: {
        ...first.plan!,
        steps: [{ ...first.plan!.steps[0]!, completed: true, owner_bot: "builder", status: "completed" }],
      },
    });
    act(() => {
      dataChanged("session_plan:t-done");
    });
    expect(await screen.findByText("1 of 1 complete", {}, { timeout: 2000 })).toBeVisible();
    expect(screen.queryByText(/This step changed/)).toBeNull();
  } finally {
    stop();
  }
});

it("renders header metadata pills, progress bar, owner bot badge, semantic step pills and bottom checkpoint strip", async () => {
  const thread = {
    ...threads().find((t) => t.id === "t-done")!,
    title: "Native session plan polish",
    engine: "Claude",
    model: "Opus 4.6",
    worktree: { path: "/tmp/wt", branch: "feat/native-plan", base: "main" },
  };
  useConnection.setState({ crewPreview: true });
  useWorkspace.setState({ projects: { data: projects, loading: false, error: null }, threads: { [thread.id]: thread } });
  api.handle("POST", path, {
    expected_revision: 0,
    plan: {
      id: "",
      title: "Wave 4 rollout",
      markdown: "# Wave 4",
      constraints: "",
      steps: [
        { id: "s1", title: "Define primitives", completed: true },
        { id: "s2", title: "Redesign dialog", completed: false },
        { id: "s3", title: "Verify contrast", completed: false, depends_on: ["s2"] },
      ],
    },
  });
  const saved = state().plan!;
  vi.spyOn(assignments, "readAssignments").mockResolvedValue([{
    task_id: "task-build-1",
    plan_id: saved.id,
    step_id: "s2",
    revision: 1,
    active: true,
    stale: false,
    task_state: "running",
    claimed_at: null,
    started_at: null,
    accepted_at: null,
  }]);
  const bots: DelegatedBotSummary[] = [{
    thread_id: "t-done",
    bot_id: "build",
    bot_name: "Builder",
    role: "builder",
    face_shape: "squircle",
    face_color: "blue",
    state: "executing",
    status_label: "Working",
    active_task_id: "task-build-1",
    queue_depth: 0,
  }];
  render(<SessionPlanDialog threadId="t-done" bots={bots} onClose={vi.fn()} />);
  const dialog = await screen.findByRole("dialog", { name: "Native session plan polish" });
  const meta = within(dialog).getByLabelText("Session metadata");
  expect(within(meta).getByText("Claude · Opus 4.6")).toBeVisible();
  expect(within(meta).getByText("feat/native-plan")).toBeVisible();
  expect(within(meta).getByText("Rev 1 · Auto-synced")).toBeVisible();
  expect(within(dialog).getByRole("progressbar", { name: "Completed steps" })).toHaveAttribute("value", "1");
  expect(within(dialog).getByText("1 of 3 complete")).toBeVisible();
  await waitFor(() => expect(within(dialog).getAllByText("Builder").length).toBeGreaterThanOrEqual(2));
  expect(within(dialog).getByText("Done")).toBeVisible();
  expect(within(dialog).getAllByText("Working").length).toBeGreaterThanOrEqual(1);
  expect(within(dialog).getByText("Waiting")).toBeVisible();
  const checkpoint = within(dialog).getByRole("region", { name: "Since you left" });
  expect(checkpoint).toBeVisible();
  const summary = within(dialog).getByRole("region", { name: "Session details" });
  expect(summary.compareDocumentPosition(checkpoint) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

it("explains automatic Chief of Staff plan attachment in the empty state with a secondary Attach plan button", async () => {
  render(<SessionPlanDialog threadId="t-done" onClose={vi.fn()} />);
  expect(await screen.findByText("No plan attached")).toBeVisible();
  expect(screen.getByText(/Chief of Staff attaches a session plan automatically/)).toBeVisible();
  const attach = screen.getByRole("button", { name: "Attach plan" });
  expect(attach).toBeVisible();
  expect(attach.className).not.toContain("btn-primary");
  expect(screen.getByText("Rev 0")).toBeVisible();
});
