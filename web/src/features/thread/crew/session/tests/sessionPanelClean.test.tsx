import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../../api/types";
import type { SessionTask } from "../../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { useConnection } from "../../../../../product/state/connection";
import { useThreadLogs } from "../../../../../product/state/threadLogs";
import { useUi } from "../../../../../product/state/ui";
import { useActivityTarget } from "../../../../panels/activity/activityTarget";
import { SessionPanel } from "../SessionPanel";

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();

const worker = (over: Partial<SessionWorker> & Pick<SessionWorker, "bot_id" | "bot_name">): SessionWorker => ({
  group: "settled",
  status_label: "Idle",
  queue_depth: 0,
  source: "goal",
  ...over,
});

const task = (over: Partial<SessionTask> & Pick<SessionTask, "id" | "title">): SessionTask => ({
  kind: "work",
  state: "pending",
  depends_on: [],
  blocked_by: [],
  verification: "not_required",
  attempts: [],
  ...over,
});

const thread = (): Thread => ({
  id: "lead",
  project_id: "p1",
  title: "Remember notifications",
  engine: "claude",
  model: "sonnet-4-6",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  created_at: ago(60),
  updated_at: ago(1),
  active_run: null,
  last_run_state: null,
});

function sampleView(): ThreadSessionView {
  return {
    thread_id: "lead",
    project_id: "p1",
    generated_at: ago(0),
    environment: { project_name: "Atlas", trusted: true, branch: "main" },
    workers: [worker({ bot_id: "U2", bot_name: "U2", role: "builder", worker_thread_id: "w2", group: "running", status_label: "Working", last_activity_at: ago(1), context_percent: 51, cumulative_tokens: 5_800_000 as unknown as bigint })],
    shared_tasks: [task({ id: "T1", title: "Shared controls", state: "in_progress" })],
    background_jobs: [],
    notices: [],
    questions: [],
    deliverables: [],
  };
}

let requests: Array<{ url: string; method: string; body?: unknown }>;

function installFetch(handler: (url: string, method: string, body?: unknown) => Promise<Response> | Response | null) {
  requests = [];
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
    requests.push({ url: input, method, body });
    const handled = handler(input, method, body);
    if (handled) return handled;
    if (input === "/api/crew/threads/lead/session") return new Response(JSON.stringify(sampleView()), { status: 200 });
    if (/^\/api\/threads\/[^/]+\/diff(?:\?.*)?$/.test(input)) return new Response(JSON.stringify([]), { status: 200 });
    return new Response(JSON.stringify({ code: "not_found", message: "Not found" }), { status: 404 });
  }));
}

beforeEach(() => {
  installFetch(() => null);
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
  useUi.setState({ panelOpen: true, panelTab: null });
  useThreadLogs.setState({ logs: {} });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const panel = () => render(<SessionPanel thread={thread()} goal={null} />);

describe("SessionPanel clean Solo and disclosure", () => {
  it("renders a calm Solo session: inline plan steps with Edit, changed files and one collapsed Details", async () => {
    const soloView = {
      thread_id: "lead",
      project_id: "p1",
      generated_at: ago(0),
      environment: { project_name: "Atlas", trusted: true, branch: "main" },
      workers: [],
      shared_tasks: [],
      background_jobs: [],
      notices: [],
      questions: [],
      deliverables: [],
      stats: { turns: null, steps_completed: null, cache_hit_percent: null, tokens_per_second: null, effective_model: null, effective_effort: null, measured_zero: false, unknown: true },
    } as unknown as ThreadSessionView;
    const plan = {
      revision: 1,
      plan: {
        id: "plan-1",
        title: "Remember notifications",
        markdown: "Plan notes",
        constraints: "",
        steps: [
          { id: "s1", title: "Read existing preferences in settings.ts", completed: true },
          { id: "s2", title: "Keep explicit Off when team defaults sync", completed: false, status: "in_progress" },
          { id: "s3", title: "Run notification preference tests", completed: false },
        ],
      },
    };
    const diff = [{ path: "src/settings.ts", status: "modified", additions: 12, deletions: 3, patch: "" }];
    installFetch((url) => {
      if (url === "/api/crew/threads/lead/session") return new Response(JSON.stringify(soloView), { status: 200 });
      if (url === "/api/threads/lead/session-plan") return new Response(JSON.stringify(plan), { status: 200 });
      if (url === "/api/threads/lead/diff") return new Response(JSON.stringify(diff), { status: 200 });
      return null;
    });
    const user = userEvent.setup();
    panel();
    const planSection = await screen.findByRole("region", { name: "Plan" });
    expect(planSection).toHaveTextContent("3 steps");
    expect(within(planSection).getByText("Read existing preferences in settings.ts")).toBeInTheDocument();
    expect(within(planSection).getByText("Keep explicit Off when team defaults sync")).toBeInTheDocument();
    expect(within(planSection).getByText("Run notification preference tests")).toBeInTheDocument();
    expect(within(planSection).getByRole("button", { name: "Edit" })).toBeInTheDocument();

    const filesSection = await screen.findByRole("region", { name: "Files" });
    expect(within(filesSection).getByText("1 changed")).toBeInTheDocument();
    expect(within(filesSection).getByText("src/settings.ts")).toBeInTheDocument();
    expect(within(filesSection).getByText("Modified")).toBeInTheDocument();
    expect(within(filesSection).getByText("Changed")).toBeInTheDocument();

    const details = document.querySelector("details.crew-sp-details");
    expect(details).not.toHaveAttribute("open");
    expect(details?.querySelector("summary")).toHaveTextContent("Details");
    expect(document.querySelectorAll("details.crew-sp-details")).toHaveLength(1);

    // No Unknown stats wall and no empty Crew placeholders on a Solo thread.
    expect(screen.queryByText("Session stats")).toBeNull();
    expect(screen.queryByRole("group", { name: "Session statistics" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Workers" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Shared tasks" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Deliverables" })).toBeNull();
    expect(screen.queryByText("No workers")).toBeNull();
    expect(screen.queryByText("No shared tasks")).toBeNull();

    await user.click(within(planSection).getByRole("button", { name: "Edit" }));
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
  });

  it("keeps Continue reachable in a click-expanded worker disclosure without hover unmounting", async () => {
    const view = sampleView();
    view.workers = [worker({
      bot_id: "U2", bot_name: "U2", role: "builder", worker_thread_id: "w2", group: "waiting",
      status_label: "Stopped · Stopped by you", stop_code: "stopped_by_you", turns_used: 20,
      last_activity_at: ago(1), context_percent: 51, cumulative_tokens: 5_800_000 as unknown as bigint,
      policy: {
        saved_policy: { mode: "continuous", version: 1 },
        effective_policy: { mode: "continuous", version: 1 },
        fallback: false,
        turn_budget: 20,
        chief_wake_ceiling: 4,
      } as SessionWorker["policy"],
    })];
    installFetch((url, method) => {
      if (url === "/api/crew/threads/lead/session") return new Response(JSON.stringify(view), { status: 200 });
      if (method === "POST" && url === "/api/crew/threads/lead/bots/U2/messages") {
        return new Response(JSON.stringify({ message: { status: "queued" } }), { status: 200 });
      }
      return null;
    });
    const user = userEvent.setup();
    panel();
    const workers = await screen.findByRole("region", { name: "Workers" });
    const row = within(workers).getByRole("button", { name: /U2 · Builder/ });
    await user.hover(row);
    expect(within(workers).queryByRole("note")).toBeNull();
    await user.click(row);
    expect(row).toHaveAttribute("aria-expanded", "true");
    const detail = await within(workers).findByRole("note", { name: "Details for U2 · Builder" });
    const cont = within(detail).getByRole("button", { name: /Continue/ });
    // Hovering the detail or moving the pointer away never unmounts it or the Continue control.
    await user.hover(cont);
    await user.unhover(cont);
    expect(within(workers).getByRole("note", { name: "Details for U2 · Builder" })).toBeInTheDocument();
    await user.click(within(detail).getByRole("button", { name: /Continue/ }));
    await waitFor(() => expect(requests.some((request) => request.method === "POST" && request.url === "/api/crew/threads/lead/bots/U2/messages")).toBe(true));
  });

  it("keeps a Team Session to Workers, Shared tasks and Deliverables with Delegated work only inside Details", async () => {
    const teamView = {
      ...sampleView(),
      delegated_work: {
        state: "work_remaining", at: ago(0),
        running_workers: 1, waiting_workers: 0, open_tasks: 1, awaiting_verification: 0,
        blocked_tasks: 0, ready_tasks: 0, running_jobs: 0, queued_direct_messages: 0,
      },
    } as ThreadSessionView;
    installFetch((url) => (url === "/api/crew/threads/lead/session" ? new Response(JSON.stringify(teamView), { status: 200 }) : null));
    panel();
    await screen.findByRole("region", { name: "Workers" });
    const topLevel = Array.from(document.querySelectorAll(".crew-sp-scroll > section")).map((el) => el.getAttribute("aria-label"));
    expect(topLevel).toEqual(["Workers", "Shared tasks", "Deliverables"]);
    const details = document.querySelector(".crew-sp-scroll > details.crew-sp-details");
    expect(details).not.toHaveAttribute("open");
    expect(details?.querySelector("summary")).toHaveTextContent("Details");
    // G11 status stays available inside the collapsed Details, never as a fourth top-level section.
    expect(details?.querySelector("[data-g11-session-status]")).not.toBeNull();
    expect(screen.queryByRole("region", { name: "Delegated work" })?.closest("details")).toBe(details);
  });

  it("keeps real jobs, questions, notices and recovery visible on a Solo thread", async () => {
    const soloWithActivity = {
      thread_id: "lead",
      project_id: "p1",
      generated_at: ago(0),
      environment: { project_name: "Atlas", trusted: true, branch: "main", goal_state: "paused" },
      workers: [],
      shared_tasks: [],
      background_jobs: [{
        task_id: "j1", title: "npm test", kind: "shell", state: "running",
        started_at: ago(2), elapsed_secs: 120 as unknown as bigint, stoppable: false,
      }],
      notices: [{ code: "stuck_quiet", tone: "warning", reason: "Quiet for a while.", bot_id: "U9" }],
      questions: [{
        id: "q-pending", thread_id: "lead", worker_thread_id: null, task_id: null, state: "pending",
        asked_at: ago(2), decided_at: null, answer_option_labels: [],
        prompts: [{ header: "Plan", question: "Include the migration note?", options: ["Yes", "No"], multi_select: false, allow_other: false, secret: false }],
      }],
      deliverables: [],
    } as unknown as ThreadSessionView;
    installFetch((url) => (url === "/api/crew/threads/lead/session" ? new Response(JSON.stringify(soloWithActivity), { status: 200 }) : null));
    panel();
    expect(await screen.findByRole("region", { name: "Background jobs" })).toHaveTextContent("npm test");
    expect(screen.getByRole("region", { name: "Questions" })).toHaveTextContent("Include the migration note?");
    expect(screen.getByRole("region", { name: "Monitoring notices" })).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Recovery" })).toHaveTextContent("The goal is paused");
    expect(screen.queryByRole("region", { name: "Workers" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Shared tasks" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Deliverables" })).toBeNull();
    expect(document.querySelectorAll(".crew-sp-scroll > details.crew-sp-details")).toHaveLength(1);
  });

  it("shows a quiet Chief work log jump row separate from Workers and opens Activity -> Work log in one click", async () => {
    const user = userEvent.setup();
    useActivityTarget.setState({ pending: null, workLogTarget: null });
    panel();
    const workers = await screen.findByRole("region", { name: "Workers" });
    const jump = screen.getByRole("button", { name: /Chief work log/i });
    expect(jump).toBeVisible();
    // Never conflates Chief with delegated child workers inside the Workers section.
    expect(within(workers).queryByRole("button", { name: /Chief work log/i })).toBeNull();

    await user.click(jump);
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "activity" });
    expect(useActivityTarget.getState().pending).toMatchObject({ threadId: "lead", section: "worklog" });
  });

  it("UX-686: announces semantic step statuses (including Stopped for cancelled/canceled/stopped/skipped) while keeping dot classes unchanged", async () => {
    const soloView = {
      thread_id: "lead",
      project_id: "p1",
      generated_at: ago(0),
      environment: { project_name: "Atlas", trusted: true, branch: "main" },
      workers: [],
      shared_tasks: [],
      background_jobs: [],
      notices: [],
      questions: [],
      deliverables: [],
      stats: { turns: null, steps_completed: null, cache_hit_percent: null, tokens_per_second: null, effective_model: null, effective_effort: null, measured_zero: false, unknown: true },
    } as unknown as ThreadSessionView;
    const cases: Array<{ id: string; title: string; completed: boolean; status?: string; label: string; dot: string }> = [
      { id: "s-pending", title: "Explicit pending step", completed: false, status: "pending", label: "Pending", dot: "idle" },
      { id: "s-implicit", title: "Implicit pending step", completed: false, label: "Pending", dot: "idle" },
      { id: "s-active", title: "Active step", completed: false, status: "active", label: "Active", dot: "ongoing" },
      { id: "s-in-progress", title: "In progress step", completed: false, status: "in_progress", label: "Active", dot: "ongoing" },
      { id: "s-cancelled", title: "Cancelled step", completed: false, status: "cancelled", label: "Stopped", dot: "idle" },
      { id: "s-canceled", title: "Canceled step", completed: false, status: "canceled", label: "Stopped", dot: "idle" },
      { id: "s-stopped", title: "Stopped step", completed: false, status: "stopped", label: "Stopped", dot: "idle" },
      { id: "s-skipped", title: "Skipped step", completed: false, status: "skipped", label: "Stopped", dot: "idle" },
      { id: "s-failed", title: "Failed step", completed: false, status: "failed", label: "Failed", dot: "failed" },
      { id: "s-completed", title: "Completed step", completed: true, status: "completed", label: "Done", dot: "done" },
      { id: "s-stale-cancelled", title: "Completed with stale cancelled", completed: true, status: "cancelled", label: "Done", dot: "done" },
      { id: "s-stale-failed", title: "Completed with stale failed", completed: true, status: "failed", label: "Done", dot: "done" },
    ];
    const plan = {
      revision: 1,
      plan: {
        id: "plan-1",
        title: "Remember notifications",
        markdown: "Plan notes",
        constraints: "",
        steps: cases.map(({ id, title, completed, status }) => ({ id, title, completed, ...(status !== undefined ? { status } : {}) })),
      },
    };
    installFetch((url) => {
      if (url === "/api/crew/threads/lead/session") return new Response(JSON.stringify(soloView), { status: 200 });
      if (url === "/api/threads/lead/session-plan") return new Response(JSON.stringify(plan), { status: 200 });
      return null;
    });
    panel();
    const planSection = await screen.findByRole("region", { name: "Plan" });
    expect(within(planSection).getAllByRole("img")).toHaveLength(cases.length);
    for (const item of cases) {
      const row = within(planSection).getByText(item.title).closest<HTMLElement>(".crew-sp-step");
      expect(row).not.toBeNull();
      if (!row) throw new Error(`Missing step row for ${item.title}`);
      const glyph = within(row).getByRole("img");
      expect(glyph).toHaveAccessibleName(item.label);
      expect(glyph.querySelector(`.crew-sp-step-dot.${item.dot}`)).not.toBeNull();
    }
  });
});
