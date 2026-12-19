import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../../api/types";
import type { CrewGoal } from "../../../../../generated/CrewGoal";
import type { SessionJob } from "../../../../../generated/SessionJob";
import type { SessionTask } from "../../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { emptyLog } from "../../../../../product/timeline/projection";
import { useConnection } from "../../../../../product/state/connection";
import { useThreadLogs } from "../../../../../product/state/threadLogs";
import { useUi } from "../../../../../product/state/ui";
import { SessionPanel } from "../SessionPanel";

const now = Date.now();
const ago = (minutes: number) => new Date(now - minutes * 60_000).toISOString();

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
const secs = (n: number) => n as unknown as bigint;
const job = (over: Partial<SessionJob> & Pick<SessionJob, "task_id" | "title">): SessionJob => ({
  kind: "shell",
  state: "finished",
  started_at: ago(10),
  elapsed_secs: secs(38),
  stoppable: false,
  ...over,
});

function sampleView(threadId = "lead"): ThreadSessionView {
  const workers: SessionWorker[] = [
    worker({ bot_id: "U3", bot_name: "U3", role: "reviewer", worker_thread_id: "w3", group: "attention", status_label: "Needs permission", last_activity_at: ago(2), task_id: "T2" }),
    worker({ bot_id: "U2", bot_name: "U2", role: "builder", worker_thread_id: "w2", group: "running", status_label: "Working", last_activity_at: ago(1), task_id: "T1", context_percent: 51, cumulative_tokens: 5_800_000 as unknown as bigint, mode: "supervised" }),
    worker({ bot_id: "U4", bot_name: "U4", role: "reviewer", group: "waiting", status_label: "Waiting for U2", last_activity_at: ago(8) }),
  ];
  const tasks: SessionTask[] = [
    task({ id: "T1", title: "Shared controls", state: "in_progress", owner_bot_id: "U2", owner_bot_name: "U2", verification: "pending",
      attempts: [{ task_id: "a2", bot_id: "U2", bot_name: "U2", state: "running", started_at: ago(11.6), worker_thread_id: "w2", superseded: false, writer_head: "e421c7abcdef" }] }),
    task({ id: "T2", title: "Keyboard check", state: "blocked", blocked_by: ["T1"] }),
    task({ id: "T3", title: "Focus order review", state: "blocked", blocked_by: ["T1"] }),
    task({ id: "T4", title: "Escape behaviour review", state: "blocked", blocked_by: ["T1"] }),
    task({ id: "T5", title: "Integration", state: "blocked", blocked_by: ["T1"] }),
    task({ id: "T6", title: "Final check", state: "blocked", blocked_by: ["T1"] }),
    task({ id: "T7", title: "Read dialog code", state: "completed", verification: "not_required", owner_bot_name: "U2", attempts: [{ task_id: "a1", bot_id: "U2", bot_name: "U2", state: "succeeded", ended_at: ago(20), superseded: false }] }),
    task({ id: "T8", title: "Map Escape", state: "completed", verification: "not_required" }),
  ];
  const jobs: SessionJob[] = [
    job({ task_id: "j1", title: "npm test -- keyboard", state: "running", elapsed_secs: secs(120), stoppable: true, worker_thread_id: "w2" }),
    job({ task_id: "j2", title: "vitest run settings", state: "running", elapsed_secs: secs(240), stoppable: true }),
    job({ task_id: "j3", title: "docs link check", state: "running", elapsed_secs: secs(360), stoppable: false }),
    ...Array.from({ length: 6 }, (_, n) => job({ task_id: "jc" + n, title: "done " + n, state: "finished" })),
    ...Array.from({ length: 2 }, (_, n) => job({ task_id: "jf" + n, title: "failed " + n, state: "failed" })),
    job({ task_id: "js", title: "stopped job", state: "stopped" }),
  ];
  return {
    thread_id: threadId,
    project_id: "p1",
    generated_at: ago(0),
    environment: { project_name: "Atlas", trusted: true, branch: "main", baseline_head: "e421c7abcdef" },
    workers,
    shared_tasks: tasks,
    background_jobs: jobs,
    notices: [
      { code: "verification_pending", tone: "warning", reason: "Checklist complete · Verification pending.", task_id: "T1", attempt_id: "a2", bot_id: "U2", worker_thread_id: "w2" },
    ],
  };
}

const thread = (id = "lead"): Thread => ({
  id,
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

const goal = {
  id: "g1",
  plan: { objective: "Make the notification controls shared across the team.", acceptance: "Escape closes the dialog and returns focus to the trigger.", delivery: "patch", steps: [] },
  checks: ["keyboard fixture"],
  state: "active",
  attempts: [],
  created_at: ago(60),
  updated_at: ago(1),
} as unknown as CrewGoal;

let requests: Array<{ url: string; method: string; body?: unknown }>;

function installFetch(handler?: (url: string, method: string, body?: unknown) => Promise<Response> | Response | null) {
  requests = [];
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
    requests.push({ url: input, method, body });
    const handled = handler?.(input, method, body);
    if (handled) return handled;
    if (input === "/api/crew/threads/lead/session") {
      return new Response(JSON.stringify(sampleView()), { status: 200 });
    }
    // Observed changed files for a task's attempts; tests that need files override this handler.
    if (method === "GET" && /^\/api\/threads\/[^/]+\/diff(?:\?.*)?$/.test(input)) {
      return new Response(JSON.stringify([]), { status: 200 });
    }
    if (method === "POST" && input.includes("/background-tasks/")) {
      return new Response(null, { status: 204 });
    }
    return new Response(JSON.stringify({ code: "not_found", message: "Not found" }), { status: 404 });
  }));
}

beforeEach(() => {
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
  useUi.setState({ panelOpen: true, panelTab: null });
  useThreadLogs.setState({ logs: {} });
  installFetch();
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const panel = (props: { threadId?: string; goal?: CrewGoal | null } = {}) =>
  render(<SessionPanel thread={thread(props.threadId ?? "lead")} goal={props.goal === undefined ? goal : props.goal} />);

describe("SessionPanel", () => {
  it("renders Environment, Workers, Shared tasks, Background jobs, Monitoring notices and Deliverables in order, folding 23 rows to ten", async () => {
    panel();
    expect(await screen.findByText("Shared controls")).toBeInTheDocument();
    const sections = screen.getAllByRole("region").map((region) => region.getAttribute("aria-label"));
    // Primary sections at top level; diagnostic sections grouped inside Technical details disclosure.
    expect(sections.slice(0, 6)).toEqual(["Workers", "Shared tasks", "Background jobs", "Monitoring notices", "Deliverables", "Environment"]);
    expect(document.querySelector("details.session-tech-details > summary")).toHaveTextContent("Technical details");
    // A pre-R4 payload carries no questions field: no Questions section is drawn, and none is claimed.
    expect(sections).not.toContain("Questions");
    // A pre-R9 payload carries no deliverables field: the section says Unavailable and claims no files.
    expect(screen.getByRole("region", { name: "Deliverables" })).toHaveTextContent("Deliverables were not reported by this service version.");
    const tasksSection = screen.getByRole("region", { name: "Shared tasks" });
    expect(within(tasksSection).getByText("8 · 2 complete · 1 in progress · 5 blocked")).toBeInTheDocument();
    expect(within(tasksSection).getByRole("button", { name: /Show 4 more · 2 blocked, 2 complete/ })).toBeInTheDocument();
    const jobsSection = screen.getByRole("region", { name: "Background jobs" });
    expect(within(jobsSection).getByText("12 · 3 running · 9 settled")).toBeInTheDocument();
    expect(within(jobsSection).getByRole("button", { name: /Show 9 more · 6 complete, 2 failed, 1 stopped/ })).toBeInTheDocument();
    const workersSection = screen.getByRole("region", { name: "Workers" });
    expect(within(workersSection).getByText("3")).toBeInTheDocument();
    // Expanded rows arrive on request.
    const user = userEvent.setup();
    await user.click(within(tasksSection).getByRole("button", { name: /Show 4 more/ }));
    expect(within(tasksSection).getByText("Integration")).toBeInTheDocument();
    expect(within(tasksSection).getByRole("button", { name: /Show fewer/ })).toBeInTheDocument();
  });

  it("expands a worker by click without layout shift on hover, shows one set of metrics and keeps Continue reachable", async () => {
    panel();
    const workersSection = await screen.findByRole("region", { name: "Workers" });
    const rows = within(workersSection).getAllByRole("listitem");
    expect(rows.map((row) => row.getAttribute("aria-label"))).toHaveLength(3);
    const u2 = within(rows[1]!).getByRole("button");
    expect(u2.getAttribute("aria-label")).toContain("U2 · Builder");
    expect(u2.getAttribute("aria-label")).toContain("Ask before changes");
    // Hovering never mounts the detail card, so the layout does not shift under the pointer.
    await userEvent.hover(u2);
    expect(within(workersSection).queryByRole("note")).toBeNull();
    expect(u2).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(u2);
    expect(u2).toHaveAttribute("aria-expanded", "true");
    const detail = await within(workersSection).findByRole("note", { name: /Details for U2 · Builder/ });
    expect(detail).toHaveTextContent("Cumulative usage 5,800,000 tokens");
    expect(detail).toHaveTextContent("Context 51%");
    expect(detail).toHaveTextContent("never the cost of one attempt");
    // Metrics are shown once, in the expanded detail only.
    expect(detail).not.toHaveTextContent("Attributable usage");
    expect(detail.textContent?.match(/Context 51%/g)).toHaveLength(1);
    expect(detail.textContent?.match(/Cumulative usage/g)).toHaveLength(1);
    expect(detail.textContent?.match(/Last activity/g)).toHaveLength(1);
    await userEvent.unhover(u2);
    expect(within(workersSection).getByRole("note", { name: /Details for U2 · Builder/ })).toBeInTheDocument();
    const u3 = within(rows[0]!).getByRole("button");
    await userEvent.click(u3);
    const unknown = await within(workersSection).findByRole("note", { name: /Details for U3 · Reviewer/ });
    expect(unknown).toHaveTextContent("Cumulative usage Unknown");
    expect(unknown).toHaveTextContent("Elapsed: Unknown");
  });

  it("opens a shared task with its brief, planned vs actual owner, verification reading and attempts", async () => {
    panel();
    const tasksSection = await screen.findByRole("region", { name: "Shared tasks" });
    const user = userEvent.setup();
    await user.click(within(tasksSection).getByRole("button", { name: /Shared controls/ }));
    const detail = await within(tasksSection).findByLabelText("Shared task Shared controls");
    expect(detail).toHaveTextContent("Make the notification controls shared across the team.");
    expect(detail).toHaveTextContent("Escape closes the dialog and returns focus to the trigger.");
    expect(detail).toHaveTextContent("keyboard fixture");
    expect(detail).toHaveTextContent("Planned owner");
    expect(detail).toHaveTextContent("Unavailable");
    expect(detail).toHaveTextContent("Actual owner");
    expect(detail).toHaveTextContent("Git candidate e421c7a");
    expect(detail).toHaveTextContent("Checklist complete · Verification pending");
    expect(detail).toHaveTextContent("No evidence recorded");
    expect(detail).toHaveTextContent("Task revision");
  });

  it("keeps a failed job visible collapsed, expands thread-level output, and stops only a stoppable job", async () => {
    useThreadLogs.setState({
      logs: {
        lead: {
          ...emptyLog,
          backgroundTasks: {
            j2: {
              taskId: "j2",
              kind: "shell",
              command: "vitest run settings",
              startedAt: ago(4),
              state: "running",
              stoppable: true,
              outputTail: "RUN v3.2.1\nTest Files 2 passed (2)",
            },
          },
        },
      },
    });
    panel();
    const jobsSection = await screen.findByRole("region", { name: "Background jobs" });
    const user = userEvent.setup();
    const rows = within(jobsSection).getAllByRole("listitem");
    expect(rows).toHaveLength(3);
    // A non-stoppable running job offers no Stop.
    const docsRow = rows.find((row) => row.textContent?.includes("docs link check"))!;
    expect(within(docsRow).queryByRole("button", { name: "Stop" })).toBeNull();
    // Stop the stoppable thread-level job.
    const vitestRow = rows.find((row) => row.textContent?.includes("vitest run settings"))!;
    await user.click(within(vitestRow).getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(requests.some((request) => request.method === "POST" && request.url === "/api/threads/lead/background-tasks/j2/stop")).toBe(true));
    // Expanding shows captured output without opening a new stream.
    await user.click(within(vitestRow).getByRole("button", { name: "Show output" }));
    expect(await within(vitestRow).findByLabelText("Output of vitest run settings")).toHaveTextContent("Test Files 2 passed (2)");
    expect(within(vitestRow).getByText(/Missing lines are not reconstructed/)).toBeInTheDocument();
    // A failed job stays visible collapsed once the section is expanded, and has no Stop.
    await user.click(within(jobsSection).getByRole("button", { name: /Show 9 more/ }));
    const failedRow = within(jobsSection).getAllByRole("listitem").find((row) => row.textContent?.includes("failed 1"))!;
    expect(failedRow.textContent).toContain("Failed");
    expect(within(failedRow).queryByRole("button", { name: "Stop" })).toBeNull();
  });

  it("renders coalesced monitoring notices and the truthful recovery surface", async () => {
    panel();
    const notices = await screen.findByRole("region", { name: "Monitoring notices" });
    expect(within(notices).getByText(/Checklist complete · Verification pending · U2 · Builder · Shared controls/)).toBeInTheDocument();
    expect(within(notices).getByText(/Dependent work stays held until the required check arrives/)).toBeInTheDocument();
    expect(within(notices).queryByText(/checkpoint was requested/i)).toBeNull();
    expect(screen.queryByRole("group", { name: "Recovery" })).toBeNull();
  });

  it("keeps the last-known view on failure and shows offline or disconnected last-activity copy", async () => {
    panel();
    expect(await screen.findByText("Shared controls")).toBeInTheDocument();
    installFetch(() => {
      throw new TypeError("Failed to fetch");
    });
    act(() => {
      useConnection.setState({ offline: true });
    });
    // Trigger a refresh from the header.
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Refresh session" }));
    const banner = await screen.findByText("Offline · Reconnect to refresh sessions");
    expect(banner).toBeInTheDocument();
    expect(screen.getByText(/Showing last activity from \d\d:\d\d/)).toBeInTheDocument();
    // The last-known rows remain readable; nothing is shown as current.
    expect(screen.getByText("Shared controls")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Check again" })).toBeNull();
    // Service down (network up) offers Check again.
    act(() => {
      useConnection.setState({ offline: false, serviceDown: true });
    });
    installFetch(() => {
      throw new TypeError("Failed to fetch");
    });
    await user.click(screen.getByRole("button", { name: "Refresh session" }));
    expect(await screen.findByText("Disconnected")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Check again" })).toBeInTheDocument();
  });

  it("clears the old thread's view and selection when switching threads", async () => {
    let resolveSecond: ((view: ThreadSessionView) => void) | null = null;
    installFetch((url) => {
      if (url === "/api/crew/threads/other/session") {
        return new Promise<Response>((resolve) => {
          resolveSecond = (view) => resolve(new Response(JSON.stringify(view), { status: 200 }));
        });
      }
      return null;
    });
    const user = userEvent.setup();
    const first = panel({ threadId: "lead" });
    const tasksSection = await screen.findByRole("region", { name: "Shared tasks" });
    await user.click(within(tasksSection).getByRole("button", { name: /Shared controls/ }));
    expect(await screen.findByLabelText("Shared task Shared controls")).toBeInTheDocument();
    first.rerender(<SessionPanel thread={thread("other")} goal={goal} />);
    // The old view and the expanded task are gone before the new thread answers.
    expect(screen.queryByText("Shared controls")).toBeNull();
    expect(screen.queryByLabelText("Shared task Shared controls")).toBeNull();
    expect(screen.getByText("Reading session…")).toBeInTheDocument();
    await waitFor(() => expect(resolveSecond).not.toBeNull());
    await act(async () => {
      resolveSecond?.(sampleView("other"));
    });
    expect(await screen.findByText("Shared controls")).toBeInTheDocument();
    expect(screen.queryByLabelText("Shared task Shared controls")).toBeNull();
  });

  it("renders the additive W5 fields: host/runtime/profile, worker attempt/plan/approval/failure/verified, task brief/scope/revision and job exit/output", async () => {
    const baseView = sampleView();
    const rich: ThreadSessionView = {
      ...baseView,
      goal_acceptance: "Escape closes the dialog and returns focus to the trigger.",
      questions: [
        {
          id: "q-pending", thread_id: "w2", worker_thread_id: "w2", task_id: "T1", state: "pending",
          asked_at: ago(2), decided_at: null, answer_option_labels: [],
          prompts: [{ header: "Command approval", question: "Run the keyboard fixture now?", options: ["Allow once", "Deny"], multi_select: false, allow_other: false, secret: false }],
        },
        {
          id: "q-answered", thread_id: "w3", worker_thread_id: "w3", task_id: "T2", state: "answered",
          asked_at: ago(5), decided_at: ago(4), answer_option_labels: ["Dialog focus trap"],
          prompts: [{ header: "Scope", question: "Which keyboard checks should run?", options: ["Dialog focus trap", "Narrow layout"], multi_select: true, allow_other: true, secret: false }],
        },
        {
          id: "q-secret", thread_id: "w2", worker_thread_id: "w2", task_id: "T1", state: "answered",
          asked_at: ago(6), decided_at: ago(5), answer_option_labels: [],
          prompts: [{ header: "Sign-in", question: "Enter the staging passcode", options: [], multi_select: false, allow_other: false, secret: true }],
        },
        {
          id: "q-own", thread_id: "lead", worker_thread_id: null, task_id: null, state: "dismissed",
          asked_at: ago(8), decided_at: ago(7), answer_option_labels: [],
          prompts: [{ header: "Plan", question: "Include the migration note?", options: ["Yes", "No"], multi_select: false, allow_other: false, secret: false }],
        },
      ],
      context: {
        at: ago(2), schema: 1, attempt_id: "run-chief", engine: "claude", context_sent: true, after_compaction: true,
        instructions_complete: false, omitted: ["docs/CLAUDE.md"], required_restored: ["instructions", "brief"],
        history_complete: true, attempts_omitted: 0,
        sources: [
          { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "available", version: "9f2c00000000000041be", bytes: 1200 as unknown as bigint },
          { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", version: "c14d0000000000005a78", bytes: 2000 as unknown as bigint, included: true },
        ],
      },
      environment: {
        ...baseView.environment,
        goal_state: "active",
        execution_host: "local_service",
        execution_host_os: "macos",
        runtime_engine: "claude",
        runtime_name: "Claude Code",
        runtime_version: "2.1.0",
        runtime_tier: "native",
        runtime_installed: true,
        profile_kind: "native",
      },
      workers: [
        worker({
          bot_id: "U2", bot_name: "U2", role: "builder", worker_thread_id: "w2", group: "running", status_label: "Working",
          last_activity_at: ago(1), task_id: "T1", attempt_id: "a2", attempt_number: 2,
          elapsed_secs: 720 as unknown as bigint, context_percent: 51, cumulative_tokens: 5_800_000 as unknown as bigint,
          plan: [
            { text: "Read the dialog code", status: "completed" },
            { text: "Add the focus trap", status: "in_progress" },
            { text: "Run the fixture", status: "pending" },
          ],
          plan_revision: 4, plan_updated_at: ago(2), last_known_at: ago(1),
          approval_id: "approval-1", failure_event_id: "w2:9", verified_result: true, candidate_revision: "e421c7abcdef",
          context: {
            at: ago(1), schema: 1, attempt_id: "run-u2", engine: "claude", context_sent: true, after_compaction: false,
            instructions_complete: true, omitted: [],
            history_complete: true, attempts_omitted: 0,
            sources: [
              { kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "available", bytes: 1200 as unknown as bigint },
              { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", bytes: 1600 as unknown as bigint },
            ],
          },
        }),
        worker({
          bot_id: "U3", bot_name: "U3", role: "reviewer", worker_thread_id: "w3", group: "attention", status_label: "Failed",
          last_activity_at: ago(3), task_id: "T2", attempt_id: "a3", attempt_number: 1,
          question_id: "question-1", failure_event_id: "w3:4", last_known_at: ago(4),
        }),
      ],
      shared_tasks: [
        task({
          id: "T1", title: "Shared controls", state: "in_progress", owner_bot_id: "U2", owner_bot_name: "U2", verification: "pending",
          brief: "Focus the dialog when it opens.", write_scope: ["src/features/settings/**"], planned_role: "builder",
          planned_owner: "U2", task_revision: "rev-7", candidate_revision: "e421c7abcdef",
          acceptance_checks: ["npm test -- keyboard", "npm run lint"],
          attempts: [{ task_id: "a2", bot_id: "U2", bot_name: "U2", state: "running", started_at: ago(11.6), worker_thread_id: "w2", superseded: false, writer_head: "e421c7abcdef" }],
        }),
      ],
      background_jobs: [
        job({ task_id: "jf", title: "npm run build", state: "failed", elapsed_secs: 60 as unknown as bigint, exit_code: 1 as unknown as bigint, failure_reason: "type error in settings.ts", output_available: false }),
      ],
    };
    installFetch((url) => (url === "/api/crew/threads/lead/session" ? new Response(JSON.stringify(rich), { status: 200 }) : null));
    const user = userEvent.setup();
    panel();
    // Environment now carries host, runtime and profile, so no "unreported facts" note is needed.
    expect(await screen.findByText("Local service · this Mac")).toBeInTheDocument();
    expect(screen.getByText("Claude Code · 2.1.0 · native")).toBeInTheDocument();
    expect(screen.getByText("Native engine profile")).toBeInTheDocument();
    expect(screen.queryByText(/Unreported host, runtime or profile facts/)).toBeNull();

    // Thread-scoped context section: metadata only, with discovery state, omissions, restore and honest copy.
    const contextSection = screen.getByRole("region", { name: "Context" });
    expect(contextSection).toHaveTextContent("Attempt run-chief");
    expect(contextSection).toHaveTextContent("Instruction discovery: partial");
    expect(contextSection).toHaveTextContent("Omitted instructions · 1");
    expect(contextSection).toHaveTextContent("docs/CLAUDE.md");
    expect(contextSection).toHaveTextContent("Restored after compaction");
    expect(contextSection).toHaveTextContent("Required restored: instructions, brief.");
    expect(contextSection).toHaveTextContent("AGENTS.md");
    expect(contextSection).toHaveTextContent("1,200 bytes");
    expect(contextSection).toHaveTextContent("2,000 bytes");
    expect(contextSection).toHaveTextContent("Included by Orbyn");
    expect(contextSection).not.toHaveTextContent("Evidence levels");

    // Question/answer outline: recorded markers, advertised choices only, secret prompts answer-free, links when present.
    const questionsSection = screen.getByRole("region", { name: "Questions" });
    expect(questionsSection).toHaveTextContent("4 · 1 pending · 2 answered · 1 closed");
    expect(questionsSection).toHaveTextContent("Command approval");
    expect(questionsSection).toHaveTextContent("Run the keyboard fixture now?");
    expect(questionsSection).toHaveTextContent("Pending");
    expect(questionsSection).toHaveTextContent("Awaiting answer.");
    expect(questionsSection).toHaveTextContent("Which keyboard checks should run?");
    expect(questionsSection).toHaveTextContent("Recorded choice: Dialog focus trap.");
    expect(questionsSection).toHaveTextContent("Multi-select");
    expect(questionsSection).toHaveTextContent("Other allowed");
    expect(questionsSection).toHaveTextContent("Enter the staging passcode");
    expect(questionsSection).toHaveTextContent("Secret · answer never shown");
    expect(questionsSection).toHaveTextContent("Answered · secret prompt; the answer value is masked and never shown.");
    expect(questionsSection).toHaveTextContent("Include the migration note?");
    expect(questionsSection).toHaveTextContent("Dismissed without a recorded answer.");
    expect(questionsSection).toHaveTextContent("Selected thread");
    expect(within(questionsSection).getAllByRole("button", { name: "Worker U2 · Builder" }).length).toBeGreaterThan(0);
    expect(within(questionsSection).getByRole("button", { name: "Worker U3 · Reviewer" })).toBeInTheDocument();
    expect(within(questionsSection).getAllByRole("button", { name: "Task T1" }).length).toBeGreaterThan(0);
    // T2 is not in the loaded shared tasks, so its link stays plain text.
    expect(within(questionsSection).queryByRole("button", { name: "Task T2" })).toBeNull();
    expect(within(questionsSection).getByText("Task T2")).toBeInTheDocument();
    expect(questionsSection).not.toHaveTextContent("staging passcode answer");

    // Worker focus detail: attempt identity, worker plan, approval/failure/verification ids, last known.
    const workers = screen.getByRole("region", { name: "Workers" });
    const u2Row = within(workers).getAllByRole("listitem").find((row) => row.textContent?.includes("U2 · Builder"))!;
    await user.click(within(u2Row).getByRole("button"));
    const u2Detail = await within(workers).findByRole("note", { name: /Details for U2 · Builder/ });
    expect(u2Detail).toHaveTextContent("Attempt 2 · a2");
    expect(u2Detail).toHaveTextContent("Elapsed: 12 min");
    expect(u2Detail).toHaveTextContent("Worker to-dos: 1 complete · 1 in progress · 1 pending · revision 4");
    expect(u2Detail).toHaveTextContent("Waiting on approval · approval-1");
    expect(u2Detail).toHaveTextContent("Latest failure event · w2:9");
    expect(u2Detail).toHaveTextContent("Verified for candidate e421c7a");
    expect(u2Detail).toHaveTextContent("Last activity");
    expect(u2Detail).toHaveTextContent("Context: 2 sources · instructions complete · assembled");
    const u3Row = within(workers).getAllByRole("listitem").find((row) => row.textContent?.includes("U3 · Reviewer"))!;
    await user.click(within(u3Row).getByRole("button"));
    const u3Detail = await within(workers).findByRole("note", { name: /Details for U3 · Reviewer/ });
    expect(u3Detail).toHaveTextContent("Attempt 1 · a3");
    expect(u3Detail).toHaveTextContent("Waiting on an answer · question-1");
    expect(u3Detail).toHaveTextContent("Latest failure event · w3:4");

    // Task detail: task brief, write scope, planned role/owner, task revision, candidate, checks and goal acceptance.
    const tasks = screen.getByRole("region", { name: "Shared tasks" });
    await user.click(within(tasks).getByRole("button", { name: /Shared controls/ }));
    const taskDetail = await within(tasks).findByLabelText("Shared task Shared controls");
    expect(taskDetail).toHaveTextContent("Focus the dialog when it opens.");
    expect(taskDetail).toHaveTextContent("Latest attempt brief");
    expect(taskDetail).toHaveTextContent("src/features/settings/**");
    expect(taskDetail).toHaveTextContent("builder");
    expect(taskDetail).toHaveTextContent("rev-7");
    expect(taskDetail).toHaveTextContent("Git candidate");
    expect(taskDetail).toHaveTextContent("npm test -- keyboard");
    expect(taskDetail).toHaveTextContent("npm run lint");
    expect(taskDetail).toHaveTextContent("Goal acceptance: Escape closes the dialog and returns focus to the trigger.");
    expect(taskDetail).toHaveTextContent("Project checks recorded on the goal: keyboard fixture");

    // Job failure: exit code and reason collapsed; expansion is truthful that output is unavailable.
    const jobs = screen.getByRole("region", { name: "Background jobs" });
    const failedRow = within(jobs).getByRole("listitem");
    expect(failedRow).toHaveTextContent("Failed · exit 1 · 1 min · type error in settings.ts");
    expect(within(failedRow).getByRole("button", { name: "Show output" })).toBeInTheDocument();
    await user.click(within(failedRow).getByRole("button", { name: "Show output" }));
    expect(within(failedRow).getByText(/Output unavailable · the service recorded no output preview or log reference/)).toBeInTheDocument();
    expect(within(failedRow).getByText(/Exit code 1/)).toBeInTheDocument();
  });

  it("hides thread context rows for an untrusted thread and claims nothing about what was included", async () => {
    const baseView = sampleView();
    const untrusted: ThreadSessionView = {
      ...baseView,
      environment: { ...baseView.environment, trusted: false },
      context: {
        at: ago(2), schema: 1, attempt_id: "run-chief", context_sent: true, after_compaction: false, instructions_complete: true,
        history_complete: true, attempts_omitted: 0,
        sources: [{ kind: "instruction", name: "AGENTS.md", origin: "checkout", evidence: "included_by_orbyn", bytes: 1200 as unknown as bigint }],
      },
    };
    installFetch((url) => (url === "/api/crew/threads/lead/session" ? new Response(JSON.stringify(untrusted), { status: 200 }) : null));
    panel();
    const contextSection = await screen.findByRole("region", { name: "Context" });
    expect(contextSection).toHaveTextContent("Context unavailable.");
    expect(contextSection).toHaveTextContent("Hidden for untrusted, imported, or removed-project threads.");
    expect(contextSection).not.toHaveTextContent("AGENTS.md");
    expect(contextSection).not.toHaveTextContent("Included by Orbyn");
    expect(screen.queryByText("Included by Orbyn")).toBeNull();
  });

  it("links question rows to an in-view worker and shared task, and keeps unknown targets as plain text", async () => {
    const base = sampleView();
    const withQuestions: ThreadSessionView = {
      ...base,
      questions: [
        {
          id: "q-link", thread_id: "w2", worker_thread_id: "w2", task_id: "T1", state: "pending",
          asked_at: ago(2), decided_at: null, answer_option_labels: [],
          prompts: [{ header: "Command approval", question: "Run the fixture?", options: ["Allow once"], multi_select: false, allow_other: false, secret: false }],
        },
        {
          id: "q-unknown", thread_id: "w9", worker_thread_id: "w9", task_id: "T9", state: "pending",
          asked_at: ago(3), decided_at: null, answer_option_labels: [],
          prompts: [{ header: "Other", question: "Proceed?", options: ["Yes"], multi_select: false, allow_other: false, secret: false }],
        },
      ],
    };
    installFetch((url) => (url === "/api/crew/threads/lead/session" ? new Response(JSON.stringify(withQuestions), { status: 200 }) : null));
    const user = userEvent.setup();
    panel();
    const section = await screen.findByRole("region", { name: "Questions" });
    expect(within(section).getByText("Worker thread w9")).toBeInTheDocument();
    expect(within(section).getByText("Task T9")).toBeInTheDocument();

    await user.click(within(section).getByRole("button", { name: "Task T1" }));
    expect(await screen.findByLabelText("Shared task Shared controls")).toBeInTheDocument();

    await user.click(within(section).getByRole("button", { name: "Worker U2 · Builder" }));
    expect(useUi.getState().panelTab).toBe("bot:U2");
  });

  it("opens SessionPlanDialog from the View / Edit plan header button", async () => {
    installFetch((url) => {
      if (url === "/api/crew/threads/lead/session") return new Response(JSON.stringify(sampleView()), { status: 200 });
      if (url === "/api/threads/lead/session-plan") {
        return new Response(
          JSON.stringify({
            revision: 1,
            plan: { id: "plan-1", title: "Remember notifications", markdown: "Plan notes", constraints: "", steps: [] },
          }),
          { status: 200 },
        );
      }
      return null;
    });
    const user = userEvent.setup();
    panel();
    const btn = await screen.findByRole("button", { name: "View / Edit plan" });
    await user.click(btn);
    expect(await screen.findByRole("dialog")).toBeInTheDocument();
  });
});
