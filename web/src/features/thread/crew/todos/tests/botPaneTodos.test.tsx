import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../../../api/client";
import * as sse from "../../../../../api/sse";
import type { Thread, WireThreadEvent } from "../../../../../api/types";
import type { DelegatedBotSummary } from "../../../../../generated/DelegatedBotSummary";
import { useConnection } from "../../../../../product/state/connection";
import { useUi } from "../../../../../product/state/ui";
import { useWorkspace } from "../../../../../product/state/workspace";
import { BotSessionPanel } from "../../BotSessionPanel";
import { clearBotTranscriptCacheForTest } from "../../useBotSessionTranscript";
import { directDraftKey } from "../../direct/directModel";
import { clearDirectStoreForTest, setDirectDraft } from "../../direct/directStore";

const bot: DelegatedBotSummary = {
  thread_id: "thread-main",
  bot_id: "builder",
  bot_name: "Builder",
  role: "builder",
  face_shape: "hex",
  face_color: "blue",
  state: "executing",
  status_label: "Working",
  active_task_id: "task-build-1",
  queue_depth: 0,
  worker_thread_id: "worker-t-1",
};

const steps = [
  { title: "Read the dialog code and keyboard fixture", status: "completed" },
  { title: "Audit the current focus order", status: "completed" },
  { title: "Map Escape and close behaviour", status: "completed" },
  { title: "Add the focus trap to the settings dialog", status: "in_progress" },
  { title: "Update the keyboard handler for Escape", status: "pending" },
  { title: "Verify Escape returns focus to the trigger", status: "pending" },
  { title: "Check the narrow dialog layout", status: "pending" },
  { title: "Run the keyboard fixture for the current revision", status: "pending" },
  { title: "Compare with the settings dialog", status: "pending" },
  { title: "Report evidence and open questions to Chief", status: "pending" },
];

function wire(seq: number, event: WireThreadEvent["event"]): WireThreadEvent {
  return { seq, thread_id: "worker-t-1", run_id: "run-1", ts: new Date(2026, 11, 16, 10, 5, seq).toISOString(), event };
}

function mockWorkerThread(): Thread {
  const workerThread = {
    id: "worker-t-1", project_id: "proj-1", title: "Builder worker", engine: "claude", model: "sonnet-4-6",
    cwd: "/repo", worktree: null, skill_profile: null, scratch: false,
    created_at: new Date(2026, 11, 16, 10, 0).toISOString(), updated_at: new Date(2026, 11, 16, 10, 5).toISOString(),
    active_run: null, last_run_state: "completed",
  } as Thread;
  vi.spyOn(api, "thread").mockResolvedValue(workerThread);
  return workerThread;
}

const sessionView = {
  thread_id: "thread-main",
  project_id: "proj-1",
  generated_at: new Date(2026, 11, 16, 10, 45).toISOString(),
  environment: { project_name: "Atlas", trusted: true, branch: "main" },
  workers: [{
    bot_id: "builder", bot_name: "U2", role: "builder", group: "running", status_label: "Working",
    queue_depth: 0, context_percent: 51, cumulative_tokens: 5_800_000,
    source: "goal", worker_thread_id: "worker-t-1", task_id: "task-build-1",
  }],
  shared_tasks: [],
  background_jobs: [],
  notices: [],
};

beforeEach(() => {
  clearBotTranscriptCacheForTest();
  clearDirectStoreForTest();
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
  useUi.setState({ panelOpen: true, panelTab: "bot:builder", drafts: {} });
  useWorkspace.setState({ threads: {} });
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (input === "/api/crew/threads/thread-main/session") {
      return new Response(JSON.stringify(sessionView), { status: 200 });
    }
    if (input === "/api/crew/threads/thread-main/bots/builder/messages" && method === "GET") {
      return new Response(JSON.stringify({ thread_id: "thread-main", bot_id: "builder", messages: [] }), { status: 200 });
    }
    return new Response(JSON.stringify({ code: "not_found", message: "Not found" }), { status: 404 });
  }));
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  clearBotTranscriptCacheForTest();
  clearDirectStoreForTest();
});

describe("BotSessionPanel execution view", () => {
  it("shows the worker's own to-dos, stats and explanation from its transcript", async () => {
    let handlers: sse.StreamHandlers | null = null;
    vi.spyOn(sse, "followThread").mockImplementation((_id, captured) => {
      handlers = captured;
      captured.onStatus("live");
      return () => undefined;
    });
    mockWorkerThread();

    render(<BotSessionPanel bot={bot} threadId="thread-main" projectId="proj-1" />);
    act(() => {
      handlers?.onEvents([
        wire(1, { type: "RUN_STARTED", threadId: "worker-t-1", runId: "run-1" }),
        wire(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
        wire(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "You are Crew bot.\n\nTask:\nFocus the dialog on open." }),
        wire(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
        wire(5, { type: "ACTIVITY_SNAPSHOT", messageId: "plan-1", activityType: "plan", content: { steps }, replace: null }),
        wire(6, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
        wire(7, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "Focus order audited; the dialog opens on the trigger." }),
        wire(8, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
        wire(9, { type: "CUSTOM", name: "context.injection", value: { schema: 1, worker: "worker-t-1", attempt: "run-1", sources: [{ kind: "instruction", name: "AGENTS.md", origin: "checkout", path: "AGENTS.md", scope: "root", version: "9f2c00000000000041be", evidence: "available", state: "available" }, { kind: "provider", origin: "claude", evidence: "unknown" }], instructions: { complete: true } } }),
        wire(10, { type: "RUN_FINISHED", threadId: "worker-t-1", runId: "run-1", outcome: { type: "success" } }),
      ]);
    });

    const panel = screen.getByRole("region", { name: "Builder bot session" });
    const user = userEvent.setup();
    // The worker's own list starts collapsed with the ten-item summary.
    const todoHead = await within(panel).findByRole("button", { name: /To-dos · 3 done · 1 active · 6 pending/ });
    expect(todoHead).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("list", { name: "To-dos in source order" })).toBeNull();
    // Policy/run status lives outside the clean To-do pill.
    expect(todoHead.closest(".crew-todo-pill")).not.toHaveTextContent(/Policy|Projection/);
    expect(within(panel).getByText(/Policy:/)).toBeInTheDocument();
    await user.click(todoHead);
    const list = screen.getByRole("list", { name: "To-dos in source order" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(10);
    expect(within(list).getAllByRole("listitem")[0]).toHaveTextContent("Read the dialog code and keyboard fixture");

    // Worker-session statistics and Explain execution live in Details, not in always-on bars.
    await user.click(within(panel).getByRole("button", { name: "Details" }));
    expect(await screen.findByRole("progressbar", { name: "Context usage" })).toHaveAttribute("aria-valuenow", "51");
    expect(screen.queryByText("Context 51%")).toBeNull();
    expect(screen.queryByText(/Context occupancy|Not reported yet/)).toBeNull();
    expect(screen.getByText("Cumulative 5,800,000 tokens")).toBeInTheDocument();
    expect(screen.getByLabelText("Builder session statistics")).not.toHaveTextContent(/Steps|cache hit|tok\/s/);
    expect(screen.getByRole("link", { name: "Usage" })).toHaveAttribute("href", "#/usage");

    // Explain execution reads the loaded transcript and the context-injection event.
    const explain = screen.getByRole("button", { name: /Explain execution/ });
    expect(explain).toHaveTextContent("Context · 2 sources");
    await user.click(explain);
    expect(screen.getByText("AGENTS.md")).toBeInTheDocument();
    expect(screen.getByText(/Context unavailable · provider did not report context/)).toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "Outline" }));
    expect(screen.getByText(/First question · Focus the dialog on open\./)).toBeInTheDocument();
    expect(screen.getByText("Answered")).toBeInTheDocument();
  });

  it("uses the session-view worker plan for its to-dos and shows attempt, elapsed and verification fields", async () => {
    const richView = {
      ...sessionView,
      questions: [
        {
          id: "q-worker", thread_id: "worker-t-1", worker_thread_id: "worker-t-1", task_id: "task-build-1", state: "pending",
          asked_at: new Date(2026, 11, 16, 10, 39).toISOString(), decided_at: null, answer_option_labels: [],
          prompts: [{ header: "Command approval", question: "Run the keyboard fixture?", options: ["Allow once", "Deny"], multi_select: false, allow_other: false, secret: false }],
        },
        {
          id: "q-parent", thread_id: "thread-main", worker_thread_id: null, task_id: null, state: "answered",
          asked_at: new Date(2026, 11, 16, 10, 30).toISOString(), decided_at: new Date(2026, 11, 16, 10, 31).toISOString(),
          answer_option_labels: ["Yes"],
          prompts: [{ header: "Plan", question: "Include the migration note?", options: ["Yes", "No"], multi_select: false, allow_other: false, secret: false }],
        },
      ],
      workers: [{
        ...sessionView.workers[0],
        attempt_id: "task-build-1",
        stats: { turns: 6, steps_completed: 4, cache_hit_percent: 85.87, tokens_per_second: 65, unknown: false, measured_zero: false },
        attempt_number: 2,
        elapsed_secs: 720,
        plan: [
          { text: "Read the dialog code", status: "completed" },
          { text: "Add the focus trap", status: "pending" },
        ],
        plan_revision: 2,
        verified_result: true,
        candidate_revision: "e421c7abcdef",
        last_known_at: new Date(2026, 11, 16, 10, 41).toISOString(),
        context: {
          at: new Date(2026, 11, 16, 10, 40).toISOString(), schema: 1, attempt_id: "run-1", engine: "claude",
          context_sent: true, after_compaction: false, instructions_complete: true, omitted: [],
          sources: [
            { kind: "instruction", name: "worker-notes.md", origin: "checkout", evidence: "available", bytes: 640, included: true },
            { kind: "context", name: "orbyn_context", origin: "orbyn", evidence: "included_by_orbyn", bytes: 1200, included: true },
          ],
        },
      }],
    };
    const base = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url === "/api/crew/threads/thread-main/session") return new Response(JSON.stringify(richView), { status: 200 });
      return base(input, init);
    }));
    let handlers: sse.StreamHandlers | null = null;
    vi.spyOn(sse, "followThread").mockImplementation((_id, captured) => {
      handlers = captured;
      captured.onStatus("live");
      return () => undefined;
    });
    mockWorkerThread();
    render(<BotSessionPanel bot={bot} threadId="thread-main" projectId="proj-1" />);
    act(() => {
      handlers?.onEvents([wire(1, { type: "ACTIVITY_SNAPSHOT", messageId: "plan-1", activityType: "plan", content: { steps }, replace: null })]);
    });
    // The session-view worker plan wins over the transcript's ten-item plan activity.
    expect(await screen.findByRole("button", { name: /To-dos · 1 done · 1 pending/ })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /3 done · 1 active · 6 pending/ })).toBeNull();
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Details" }));
    await waitFor(() => expect(screen.getByText("Attempt")).toBeInTheDocument());
    expect(screen.getByText("Verified for e421c7a")).toBeInTheDocument();
    const readings = screen.getByLabelText("Builder session statistics");
    expect(readings).toHaveTextContent("Elapsed 12 min");
    expect(readings).toHaveTextContent("6 turns");
    expect(readings).toHaveTextContent("4 steps");
    expect(readings).toHaveTextContent("85.87% cache hit");
    expect(readings).toHaveTextContent("~65 tok/s");
    // The selected worker's session-view context record feeds the Explain Context tab (no raw event here).
    const explain = screen.getByRole("button", { name: /Explain execution/ });
    expect(explain).toHaveTextContent("Context · 2 sources");
    await user.click(explain);
    const contextPanel = screen.getByRole("tabpanel", { name: "Context" });
    expect(within(contextPanel).getByText("worker-notes.md")).toBeInTheDocument();
    expect(within(contextPanel).getByText(/640 bytes/)).toBeInTheDocument();
    expect(within(contextPanel).getByText(/Instruction discovery: complete/)).toBeInTheDocument();
    expect(within(contextPanel).getAllByText(/Recorded delivery does not prove the model used or followed it/).length).toBeGreaterThan(0);

    // Questions tab shows only this worker's recorded questions; the selected thread's own row is not attributed to it.
    const explainForQuestions = screen.getByRole("button", { name: /Explain execution/ });
    expect(explainForQuestions).toHaveTextContent("1 question");
    await userEvent.setup().click(screen.getByRole("tab", { name: "Questions" }));
    const questionsPanel = screen.getByRole("tabpanel", { name: "Questions" });
    expect(within(questionsPanel).getByText("Command approval")).toBeInTheDocument();
    expect(within(questionsPanel).getByText("Run the keyboard fixture?")).toBeInTheDocument();
    expect(within(questionsPanel).getByText("Pending")).toBeInTheDocument();
    expect(within(questionsPanel).getByText("Awaiting answer.")).toBeInTheDocument();
    expect(within(questionsPanel).queryByText("Include the migration note?")).toBeNull();
    expect(within(questionsPanel).getByText("Worker thread worker-t-1")).toBeInTheDocument();
    expect(within(questionsPanel).getByText("Task task-build-1")).toBeInTheDocument();
  });

  it.each(["bot", "thread", "attempt", "task", "duplicate"])("keeps a mismatched %s out of the selected plan, restore action and draft", async (conflict) => {
    const current = { ...sessionView.workers[0]!, attempt_id: "task-build-1", plan: [{ text: "Current", status: "pending" }] };
    const stale = {
      ...current,
      ...(conflict === "bot" ? { bot_id: "other" } : {}),
      ...(conflict === "thread" ? { worker_thread_id: "worker-old" } : {}),
      ...(conflict === "task" ? { task_id: "task-old" } : {}),
      ...(conflict === "attempt" ? { task_id: "task-old", attempt_id: "task-old" } : {}),
      plan: [{ text: "Unrelated plan", status: "completed" }],
      context_restore: { state: "requested", episode: "compaction:1", selection_id: "stale" },
    };
    const base = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) =>
      input === "/api/crew/threads/thread-main/session" ? Response.json({ ...sessionView, workers: [stale, current] }) : base(input, init)));
    vi.spyOn(sse, "followThread").mockReturnValue(() => undefined);
    const scope = { projectId: "proj-1", parentThreadId: "thread-main", recipient: "direct" as const, botId: "builder", workerThreadId: "worker-t-1" };
    setDirectDraft(directDraftKey({ ...scope, attemptId: "task-old" }), "Other attempt");
    setDirectDraft(directDraftKey({ ...scope, attemptId: "task-build-1" }), "Selected attempt");
    render(<BotSessionPanel bot={bot} threadId="thread-main" projectId="proj-1" />);
    await userEvent.setup().click(screen.getByRole("button", { name: "Details" }));
    expect(screen.queryByRole("button", { name: "Restore context…" })).toBeNull();
    expect(screen.getByRole("textbox", { name: /Message / })).toHaveValue("Selected attempt");
    if (conflict === "duplicate") {
      expect(screen.queryByRole("button", { name: /To-dos/ })).toBeNull();
    } else {
      expect(await screen.findByRole("button", { name: /To-dos · 1 pending/ })).toBeInTheDocument();
    }
  });

  it.each(["active", "settled"])("keeps the %s draft when shared tasks include another attempt on this thread", async (state) => {
    const base = globalThis.fetch;
    const view = {
      ...sessionView,
      shared_tasks: [{ attempts: [{ bot_id: "builder", worker_thread_id: "worker-t-1", task_id: "task-old", superseded: false }] }],
    };
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) =>
      input === "/api/crew/threads/thread-main/session" ? Response.json(view) : base(input, init)));
    vi.spyOn(sse, "followThread").mockReturnValue(() => undefined);
    const scope = { projectId: "proj-1", parentThreadId: "thread-main", recipient: "direct" as const, botId: "builder", workerThreadId: "worker-t-1" };
    setDirectDraft(directDraftKey({ ...scope, attemptId: "task-old" }), "Do not send");
    setDirectDraft(directDraftKey({ ...scope, attemptId: "task-build-1" }), "Selected draft");
    const selected = state === "active" ? bot : { ...bot, active_task_id: null, attempt_id: "task-build-1" };
    render(<BotSessionPanel bot={selected} threadId="thread-main" projectId="proj-1" />);
    await userEvent.setup().click(screen.getByRole("button", { name: "Details" }));
    await screen.findByText(/Cumulative 5,800,000 tokens/);
    expect(screen.getByRole("textbox", { name: /Message / })).toHaveValue("Selected draft");
  });

  it("ignores other recipients, threads and attempts when reading worker usage", async () => {
    const current = sessionView.workers[0]!;
    const stale = { ...current, context_percent: 99, cumulative_tokens: 999 };
    const view = {
      ...sessionView,
      stats: { turns: 42, steps_completed: 75 },
      workers: [
        { ...stale, bot_id: "other" },
        { ...stale, worker_thread_id: "old-worker" },
        { ...stale, task_id: "old-attempt", attempt_id: "old-attempt" },
        { ...current, stats: { turns: 0, steps_completed: 0, measured_zero: true, unknown: false } },
      ],
    };
    const base = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) =>
      input === "/api/crew/threads/thread-main/session" ? Response.json(view) : base(input, init)));
    vi.spyOn(sse, "followThread").mockReturnValue(() => undefined);
    render(<BotSessionPanel bot={bot} threadId="thread-main" projectId="proj-1" />);
    await userEvent.setup().click(screen.getByRole("button", { name: "Details" }));
    const readings = screen.getByLabelText("Builder session statistics");
    await waitFor(() => expect(readings).toHaveTextContent("Cumulative 5,800,000 tokens"));
    expect(readings).toHaveTextContent("0 turns");
    expect(readings).toHaveTextContent("0 steps");
    expect(readings).not.toHaveTextContent(/cache hit|tok\/s|42 turns|75 steps/);
    expect(screen.getByRole("progressbar", { name: "Context usage" })).toHaveAttribute("aria-valuenow", "51");
  });

  it("keeps one Stop for the active bot across to-dos, recipients and offline transitions", async () => {
    const view = { ...sessionView, workers: [{ ...sessionView.workers[0], plan: [{ text: "Check focus", status: "pending" }] }] };
    const base = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) =>
      input === "/api/crew/threads/thread-main/session" ? Response.json(view) : base(input, init)));
    vi.spyOn(sse, "followThread").mockReturnValue(() => undefined);
    const user = userEvent.setup();
    const onStop = vi.fn();
    const { rerender } = render(<BotSessionPanel bot={bot} threadId="thread-main" projectId="proj-1" onStop={onStop} />);
    const panel = screen.getByRole("region", { name: "Builder bot session" });
    const todoHead = await within(panel).findByRole("button", { name: /To-dos · 1 pending/ });
    const onlyStop = () => {
      expect(within(panel).getAllByRole("button", { name: /^Stop / })).toHaveLength(1);
      return within(panel).getByRole("button", { name: "Stop Builder" });
    };
    expect(onlyStop().closest(".crew-direct-box")).not.toBeNull();
    await user.click(todoHead);
    expect(onlyStop().closest(".crew-direct-box")).not.toBeNull();
    await user.click(within(panel).getByRole("button", { name: "Ask Chief instead" }));
    expect(onlyStop().closest(".crew-dhd")).not.toBeNull();
    await user.click(onlyStop());
    expect(onStop).toHaveBeenCalledExactlyOnceWith("builder");
    act(() => useConnection.setState({ offline: true }));
    expect(onlyStop()).toBeDisabled();
    await user.click(within(panel).getByRole("button", { name: "Message Builder" }));
    expect(onlyStop()).toBeDisabled();
    act(() => useConnection.setState({ offline: false }));
    expect(onlyStop()).toBeEnabled();
    rerender(<BotSessionPanel bot={{ ...bot, state: "paused" }} threadId="thread-main" projectId="proj-1" onStop={onStop} />);
    expect(within(panel).getByRole("region", { name: "Run status" })).toContainElement(onlyStop());
    act(() => useConnection.setState({ offline: true }));
    expect(onlyStop()).toBeDisabled();
    act(() => useConnection.setState({ offline: false }));
    rerender(<BotSessionPanel bot={{ ...bot, state: "retired" }} threadId="thread-main" projectId="proj-1" onStop={onStop} />);
    expect(within(panel).getByText("Check focus")).toBeVisible();
    expect(within(panel).queryByRole("button", { name: /^Stop / })).toBeNull();
  });

  it("moves Stop to the header for Chief without to-dos and hides it for a retired bot", async () => {
    const user = userEvent.setup();
    const onStop = vi.fn();
    vi.spyOn(sse, "followThread").mockReturnValue(() => undefined);
    const show = (state: typeof bot.state) => <BotSessionPanel bot={{ ...bot, state }} threadId="thread-main" projectId="proj-1" onStop={onStop} />;
    const { rerender } = render(show("acquiring"));
    expect(screen.getByRole("button", { name: "Stop Builder" })).toBeEnabled();
    await user.click(screen.getByRole("button", { name: "Ask Chief instead" }));
    rerender(show("compacting"));
    const stop = screen.getByRole("button", { name: "Stop Builder" });
    expect(stop.closest(".crew-dhd")).not.toBeNull();
    await user.click(stop);
    expect(onStop).toHaveBeenCalledExactlyOnceWith("builder");
    await user.click(screen.getByRole("button", { name: "Message Builder" }));
    rerender(show("retired"));
    expect(screen.getByText(/Retired · read-only/)).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Stop / })).toBeNull();
  });

  it("moves run status out of the pill and switches it expanded from the Bot pill", async () => {
    const continuousPolicy = {
      saved_policy: { mode: "continuous", version: 1 },
      effective_policy: { mode: "continuous", version: 1 },
      fallback: false,
      turn_budget: 20,
      chief_wake_ceiling: 20,
    };
    const pausedView = {
      ...sessionView,
      policy: continuousPolicy,
      workers: [{
        ...sessionView.workers[0],
        group: "waiting",
        status_label: "Stopped",
        stop_code: "stopped",
        turns_used: 20,
        policy: continuousPolicy,
        plan: [
          { text: "Read the dialog code and keyboard fixture", status: "completed" },
          { text: "Add the focus trap to the settings dialog", status: "in_progress" },
          { text: "Verify Escape returns focus to the trigger", status: "pending" },
        ],
      }],
    };
    const base = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url === "/api/crew/threads/thread-main/session") return new Response(JSON.stringify(pausedView), { status: 200 });
      return base(input, init);
    }));
    vi.spyOn(sse, "followThread").mockImplementation((_id, captured) => {
      captured.onStatus("live");
      return () => undefined;
    });
    mockWorkerThread();
    const onStop = vi.fn();
    const pausedBot = { ...bot, state: "paused" as const, status_label: "Paused" };
    const { rerender } = render(<BotSessionPanel bot={pausedBot} threadId="thread-main" projectId="proj-1" onStop={onStop} />);
    const panel = screen.getByRole("region", { name: "Builder bot session" });
    const pill = await within(panel).findByRole("button", { name: "To-dos · 1 done · 1 active · 1 pending" });
    const runStatus = within(panel).getByRole("region", { name: "Run status" });
    expect(pill.closest(".crew-todo-pill")).not.toContainElement(runStatus);
    expect(runStatus).toHaveClass("crew-run-status");
    expect(within(runStatus).getByText(/Policy:/)).toBeInTheDocument();
    const runBlock = runStatus.querySelector(".cng-todo-run") as HTMLElement;
    expect(runBlock).toHaveAttribute("data-todo-run", "collapsed");
    expect(within(runStatus).queryByRole("button", { name: "Continue Builder" })).toBeNull();
    expect(within(runStatus).queryByRole("button", { name: "Stop Builder" })).toBeNull();

    const user = userEvent.setup();
    await user.click(pill);
    expect(pill).toHaveAttribute("aria-expanded", "true");
    expect(runBlock).toHaveAttribute("data-todo-run", "expanded");
    expect(within(runStatus).getByRole("button", { name: "Continue Builder" })).toBeVisible();
    const stop = within(runStatus).getByRole("button", { name: "Stop Builder" });
    expect(stop).toBeVisible();
    await user.click(stop);
    expect(onStop).toHaveBeenCalledWith("builder");

    rerender(<BotSessionPanel bot={{ ...pausedBot, state: "retired" }} threadId="thread-main" projectId="proj-1" onStop={onStop} />);
    expect(within(panel).getByText("Add the focus trap to the settings dialog")).toBeVisible();
    expect(within(panel).queryByRole("button", { name: /^Continue / })).toBeNull();
    expect(within(panel).queryByRole("button", { name: /^Stop / })).toBeNull();
  });
});
