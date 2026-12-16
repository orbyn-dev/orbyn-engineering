import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import * as botApi from "../bot-faces";
import type { Thread } from "../../../api/types";
import type { BotSessionState } from "../../../generated/BotSessionState";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { CrewGoal } from "../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import {
  actionLabelForRole,
  bestBotState,
  buildTeamPresence,
  mapWireBotRole,
  presenceTaskLine,
  readPresenceBots,
  recentTeamResults,
  teamReactions,
  useCrewTeamPresence,
  workingSessions,
} from "./useCrewTeamPresence";

function thread(id: string, title: string, updatedAt = "2026-12-11T00:00:00Z"): Thread {
  return {
    id,
    project_id: "p-app",
    title,
    engine: "claude",
    model: null,
    cwd: "/fixture/p-app",
    worktree: null,
    skill_profile: null,
    active_run: null,
    last_run_state: null,
    created_at: "2026-12-10T00:00:00Z",
    updated_at: updatedAt,
    lifecycle: {
      pinned_at: null,
      archived_at: null,
      settled_at: null,
      snoozed_until: null,
      unread: false,
      auto_settle: null,
      position: 0,
      parent_thread_id: null,
      relation: null,
      permission_mode: "supervised",
    },
    scratch: false,
  } as Thread;
}

function bot(
  threadId: string,
  botId: string,
  role: CrewBotRole,
  state: BotSessionState,
  overrides: Partial<DelegatedBotSummary> = {},
): DelegatedBotSummary {
  return {
    thread_id: threadId,
    bot_id: botId,
    bot_name: botId,
    role,
    face_shape: "hex",
    face_color: "blue",
    state,
    status_label: "",
    queue_depth: 0,
    ...overrides,
  };
}

describe("buildTeamPresence", () => {
  it("groups live threads by canonical role and keeps the most urgent state", () => {
    const first = thread("t-one", "Build OAuth callback");
    const second = thread("t-two", "Redirect allow-list");
    const presence = buildTeamPresence(
      [first, second],
      {
        "t-one": [
          bot("t-one", "build", "builder", "executing", { status_label: "Building app" }),
          bot("t-one", "review", "reviewer", "paused"),
        ],
        "t-two": [
          bot("t-two", "build", "builder", "acquiring"),
          bot("t-two", "build-old", "builder", "retired"),
        ],
      },
    );

    expect(presence.builder?.sessions.map((session) => session.threadId)).toEqual(["t-one", "t-two"]);
    expect(presence.builder?.state).toBe("working");
    expect(presence.builder?.label).toBe("Building app");
    expect(presence.reviewer?.state).toBe("waiting");
    expect(presence.reviewer?.sessions[0]?.label).toBe("Waiting on you");
    expect(presence.researcher).toBeUndefined();
  });

  it("maps the chief, QA tester, designer and failed labels into role cards", () => {
    const first = thread("t-one", "Awaiting approval");
    const second = thread("t-two", "Broken build");
    const presence = buildTeamPresence(
      [first, second],
      {
        "t-one": [bot("t-one", "chief", "architect", "paused")],
        "t-two": [
          bot("t-two", "qa", "tester", "dormant", { last_error: "tests failed" }),
          bot("t-two", "design", "designer", "compacting", { status_label: "Compacting context" }),
        ],
      },
    );

    expect(presence.chief_of_staff?.state).toBe("waiting");
    expect(presence.chief_of_staff?.label).toBe("Waiting on you");
    expect(presence.qa?.state).toBe("failed");
    expect(presence.qa?.sessions[0]?.label).toBe("Failed");
    expect(presence.designer?.state).toBe("compacting");
    expect(presence.designer?.label).toBe("Compacting");
  });

  it("keeps the queued pill word and drops dormant bots that did not fail", () => {
    const presence = buildTeamPresence(
      [thread("t-one", "Waiting thread"), thread("t-two", "Old thread")],
      {
        "t-one": [bot("t-one", "review", "reviewer", "queued", { status_label: "Queued" })],
        "t-two": [
          bot("t-two", "build", "builder", "dormant"),
          bot("t-two", "review-old", "reviewer", "dormant"),
          bot("t-two", "qa-old", "tester", "dormant", { last_error: "tests failed" }),
        ],
      },
    );

    expect(presence.reviewer?.state).toBe("idle");
    expect(presence.reviewer?.label).toBe("Queued");
    expect(presence.reviewer?.sessions).toHaveLength(1);
    expect(presence.builder).toBeUndefined();
    expect(presence.qa?.state).toBe("failed");
    expect(presence.qa?.sessions.map((session) => session.threadId)).toEqual(["t-two"]);
  });

  it("uses the thread title and a count suffix for the card's task line", () => {
    const sessions = [
      {
        threadId: "t-one",
        threadTitle: "Build OAuth callback",
        botId: "build",
        botName: "Builder",
        role: "builder" as const,
        state: "working" as const,
        label: "Building app",
        updatedAt: "2026-12-11T00:00:00Z",
      },
      {
        threadId: "t-two",
        threadTitle: "Redirect allow-list",
        botId: "build",
        botName: "Builder",
        role: "builder" as const,
        state: "thinking" as const,
        label: "Thinking",
        updatedAt: "2026-12-11T00:00:00Z",
      },
    ];
    expect(presenceTaskLine(sessions, "Build features")).toBe(
      "Building app · Build OAuth callback +1 more",
    );
    expect(presenceTaskLine([], "Build features")).toBe("Build features");
  });
});

describe("presence helpers", () => {
  it("ranks waiting and failed above active work, and falls back to idle", () => {
    expect(bestBotState([])).toBe("idle");
    expect(bestBotState(["idle", "thinking", "working"])).toBe("working");
    expect(bestBotState(["working", "failed"])).toBe("failed");
    expect(bestBotState(["failed", "waiting"])).toBe("waiting");
  });

  it("maps wire roles and action labels", () => {
    expect(mapWireBotRole("architect")).toBe("chief_of_staff");
    expect(mapWireBotRole("tester")).toBe("qa");
    expect(mapWireBotRole("reviewer")).toBe("reviewer");
    expect(mapWireBotRole("builder")).toBe("builder");
    expect(mapWireBotRole("custom")).toBe("custom");
    expect(actionLabelForRole("builder", "working")).toBe("Building app");
    expect(actionLabelForRole("qa", "working")).toBe("Testing flow");
    expect(actionLabelForRole("researcher", "working")).toBe("Reading code");
    expect(actionLabelForRole("designer", "thinking")).toBe("Designing UI");
    expect(actionLabelForRole("reviewer", "idle")).toBe("Idle");
    expect(actionLabelForRole("chief_of_staff", "waiting")).toBe("Waiting on you");
  });
});

describe("Team overview evidence", () => {
  const running = bot("one", "build", "builder", "executing", { active_task_id: "task-1" });
  const waiting = { ...running, state: "paused" as const };
  const done = bot("one", "build", "builder", "dormant", { status_label: "Done" });

  it("compares connected samples of the same worker without replaying settled history", () => {
    expect(teamReactions({}, { one: [done] })).toEqual({});
    expect(teamReactions({}, { one: [running] })).toEqual({});
    expect(teamReactions({ one: [done] }, { one: [done] })).toEqual({});
    expect(teamReactions({ one: [running] }, { one: [waiting] }).builder).toMatchObject({ kind: "waiting", phase: "approval" });
    expect(teamReactions({ one: [waiting] }, { one: [running] })).toEqual({});
    // A Done label is a checklist word, not verification: never celebrate it alone.
    expect(teamReactions({ one: [running] }, { one: [done] })).toEqual({});
    for (const other of [{ status_label: "Stopped" }, { status_label: "" }, { last_error: "Failed" }, { worker_thread_id: "another" }]) {
      expect(teamReactions({ one: [running] }, { one: [{ ...done, ...other }] })).toEqual({});
    }
  });

  it("announces a new assignment once per new task and stays quiet without one", () => {
    const queued = bot("one", "build", "builder", "queued");
    expect(teamReactions({ one: [queued] }, { one: [running] }).builder)
      .toMatchObject({ kind: "assigned", attempt: "task-1", phase: "assigned" });
    expect(teamReactions({ one: [running] }, { one: [{ ...running, active_task_id: "task-2" }] }).builder)
      .toMatchObject({ kind: "assigned", attempt: "task-2" });
    expect(teamReactions({ one: [running] }, { one: [running] })).toEqual({});
    const noTask = bot("one", "build", "builder", "executing");
    expect(teamReactions({ one: [queued] }, { one: [noTask] })).toEqual({});
  });

  it("reacts to a meaningful read or build phase, not to every tool call", () => {
    const tool = (id: string, kind: "read" | "edit" | "run") => ({ id, kind, label: id, running: true });
    const read = { ...running, active_tool_calls: [tool("call-1", "read")] };
    const readAgain = { ...running, active_tool_calls: [tool("call-2", "read")] };
    const edit = { ...running, active_tool_calls: [tool("call-3", "edit")] };
    const run = { ...running, active_tool_calls: [tool("call-4", "run")] };
    expect(teamReactions({ one: [running] }, { one: [read] }).builder)
      .toMatchObject({ kind: "reading", phase: "read", attempt: "task-1" });
    expect(teamReactions({ one: [read] }, { one: [readAgain] })).toEqual({});
    expect(teamReactions({ one: [read] }, { one: [edit] }).builder).toMatchObject({ kind: "building", phase: "edit" });
    expect(teamReactions({ one: [edit] }, { one: [run] }).builder).toMatchObject({ kind: "building", phase: "run" });
    expect(teamReactions({ one: [read] }, { one: [running] })).toEqual({});
  });

  it("settles failures and quota once per attempt and reason", () => {
    const failed = bot("one", "build", "builder", "dormant", {
      status_label: "Failed", last_error: "tests failed", active_task_id: "task-1",
    });
    expect(teamReactions({ one: [running] }, { one: [failed] }).builder)
      .toMatchObject({ kind: "failure", phase: "failure", attempt: "task-1" });
    expect(teamReactions({ one: [failed] }, { one: [failed] })).toEqual({});
    const quota = { ...failed, last_error: "Usage limit reached" };
    expect(teamReactions({ one: [running] }, { one: [quota] }).builder)
      .toMatchObject({ kind: "failure", phase: "quota" });
  });

  const goalAttempt = (
    overrides: Partial<CrewGoal["attempts"][number]> & Pick<CrewGoal["attempts"][number], "task_id" | "step_id">,
  ): CrewGoal["attempts"][number] => ({
    bot_id: "builder", bot_name: "Builder", reason: "", state: "succeeded",
    queued_at: "2026-12-13T09:40:00.000Z", started_at: "2026-12-13T09:40:01.000Z", ended_at: "2026-12-13T09:40:30.000Z",
    ...overrides,
  });
  const goalWith = (attempts: CrewGoal["attempts"], id = "goal-1"): CrewGoal => ({
    id, baseline_head: "a".repeat(40), checks: ["npm test"], state: "completed",
    created_at: "2026-12-13T09:40:00.000Z", updated_at: "2026-12-13T09:43:00.000Z",
    plan: {
      objective: "Check the export", acceptance: "Checks pass", delivery: "patch",
      steps: [
        { id: "work", kind: "work", title: "Work", depends_on: [] },
        { id: "check", kind: "check", title: "Check", depends_on: ["work"] },
        { id: "review", kind: "review", title: "Review", depends_on: ["work"] },
      ],
    },
    attempts,
  });
  const writerOk = goalAttempt({ task_id: "work-1", step_id: "work", writer_head: "be63ec" });
  const checkOk = goalAttempt({
    task_id: "check-1", step_id: "check", bot_id: "tester", bot_name: "QA",
    queued_at: "2026-12-13T09:41:00.000Z", started_at: "2026-12-13T09:41:01.000Z", ended_at: "2026-12-13T09:42:00.000Z",
  });
  const reviewOk = goalAttempt({
    task_id: "review-1", step_id: "review", bot_id: "reviewer", bot_name: "Reviewer",
    queued_at: "2026-12-13T09:41:00.000Z", started_at: "2026-12-13T09:41:01.000Z", ended_at: "2026-12-13T09:42:00.000Z",
  });

  it("celebrates only a passing check for the current candidate, never history or stale work", () => {
    const before = goalWith([writerOk]);
    const checked = goalWith([writerOk, checkOk]);
    // Initial paint and reconnect (no previous goal) never replay history.
    expect(teamReactions({}, {}, {}, { one: checked })).toEqual({});
    expect(teamReactions({}, {}, { one: before }, { one: checked }).qa)
      .toMatchObject({ kind: "verified", attempt: "check-1", phase: "check", revision: "be63ec" });
    expect(teamReactions({}, {}, { one: checked }, { one: checked })).toEqual({});
    // A failed, superseded, stale or still-being-written candidate never celebrates.
    const failedCheck = goalWith([writerOk, { ...checkOk, state: "failed" }]);
    expect(teamReactions({}, {}, { one: before }, { one: failedCheck })).toEqual({});
    const superseded = goalWith([writerOk, { ...checkOk, superseded_at: "2026-12-13T09:43:00.000Z" }]);
    expect(teamReactions({}, {}, { one: before }, { one: superseded })).toEqual({});
    const newerWriter = goalAttempt({ task_id: "work-2", step_id: "work", writer_head: "c0ffee", queued_at: "2026-12-13T09:42:30.000Z", started_at: "2026-12-13T09:42:31.000Z", ended_at: "2026-12-13T09:43:00.000Z" });
    expect(teamReactions({}, {}, { one: before }, { one: goalWith([writerOk, newerWriter, checkOk]) })).toEqual({});
    const busyWriter = goalAttempt({ task_id: "work-3", step_id: "work", state: "running", queued_at: "2026-12-13T09:42:30.000Z", started_at: "2026-12-13T09:42:31.000Z", ended_at: null });
    expect(teamReactions({}, {}, { one: before }, { one: goalWith([writerOk, busyWriter, checkOk]) })).toEqual({});
    // A replaced goal or a repeated result does not replay.
    expect(teamReactions({}, {}, { one: before }, { one: { ...checked, id: "goal-2" } })).toEqual({});
    // A new attempt is a new verified result; a passing review uses the Reviewer face.
    const secondCheck = goalAttempt({
      task_id: "check-2", step_id: "check", bot_id: "tester", bot_name: "QA",
      queued_at: "2026-12-13T09:42:10.000Z", started_at: "2026-12-13T09:42:11.000Z", ended_at: "2026-12-13T09:42:20.000Z",
    });
    expect(teamReactions({}, {}, { one: checked }, { one: goalWith([writerOk, checkOk, secondCheck]) }).qa)
      .toMatchObject({ kind: "verified", attempt: "check-2" });
    expect(teamReactions({}, {}, { one: before }, { one: goalWith([writerOk, reviewOk]) }).reviewer)
      .toMatchObject({ kind: "verified", attempt: "review-1", phase: "review" });
  });

  it("requires a terminal label and separates completion, failure and stopping from verification", () => {
    const results = recentTeamResults([thread("one", "Restore project preferences")], { one: [
      done,
      bot("one", "review", "reviewer", "dormant", { status_label: "Failed", last_error: "A check failed." }),
      bot("one", "qa", "tester", "retired", { status_label: "Stopped" }),
      bot("one", "quiet", "tester", "dormant"),
      bot("one", "other", "tester", "executing", { status_label: "Done" }),
    ] });
    expect(results.map((result) => result.label)).toEqual(["Done", "Failed", "Stopped"]);
    expect(results[1]?.reason).toBe("A check failed.");
  });
});

describe("Team session availability", () => {
  const first = thread("first", "No channel", "2026-12-12T02:00:00Z");
  const second = thread("second", "Live assignment");
  const active = bot("second", "builder-one", "builder", "executing", { active_task_id: "live" });
  const read: botApi.ThreadBotsReadResult = {
    status: "ok", data: { thread_id: "second", state: "dispatched", bots: [active] },
  };

  afterEach(() => {
    vi.restoreAllMocks();
    useConnection.setState({ crewPreview: false, serviceDown: false, offline: false });
    useWorkspace.setState({ threads: {} });
  });

  it("withholds mismatched channels and individual reports while retaining verified peers", async () => {
    vi.spyOn(botApi, "readCrewThreadBotsSafe").mockResolvedValue({
      status: "ok", data: { thread_id: "second", state: "dispatched",
        bots: [active, { ...active, thread_id: "first", bot_id: "foreign" }] },
    });
    const sample = await readPresenceBots([first, second], new AbortController().signal);
    expect([...sample.unavailable].sort()).toEqual(["first", "second"]);
    expect(sample.bots).toEqual({ second: [active] });
  });

  it("lists working bot IDs even when a waiting bot has the same role and parent", () => {
    const bots = { second: [active, bot("second", "builder-two", "builder", "paused")] };
    expect(buildTeamPresence([second], bots).builder?.state).toBe("waiting");
    expect(workingSessions([second], bots).map((session) => session.botId)).toEqual(["builder-one"]);
  });

  it("continues after a missing first channel and withholds stale work until a successful reconnect", async () => {
    useConnection.setState({ crewPreview: true, serviceDown: false, offline: false });
    useWorkspace.setState({ threads: { first, second } });
    const reader = vi.spyOn(botApi, "readCrewThreadBotsSafe").mockImplementation(async (id) =>
      id === "first" ? { status: "not_found" } : read);
    const { result } = renderHook(() => useCrewTeamPresence("p-app"));
    await waitFor(() => expect(result.current.sessions[0]?.botId).toBe("builder-one"));
    act(() => useConnection.setState({ offline: true }));
    expect(result.current.sessions).toHaveLength(0);
    expect(result.current.lastActivity[0]?.botId).toBe("builder-one");

    let resolve!: (read: botApi.ThreadBotsReadResult) => void;
    const deferred = new Promise<botApi.ThreadBotsReadResult>((done) => { resolve = done; });
    reader.mockImplementation(async (id) => id === "first" ? { status: "not_found" } : deferred);
    act(() => useConnection.setState({ offline: false }));
    expect(result.current.connection).toBe("refreshing");
    expect(result.current.sessions).toHaveLength(0);
    expect(result.current.lastActivity[0]?.updatedAt).toBe(second.updated_at);
    resolve({ status: "unavailable" });
    await waitFor(() => expect(result.current.unavailable).toBe(true));
    expect(result.current.sessions).toHaveLength(0);
    expect(result.current.presence.builder).toBeUndefined();
    expect(result.current.lastActivity[0]?.botId).toBe("builder-one");

    reader.mockImplementation(async (id) => id === "first" ? { status: "not_found" } : read);
    act(() => result.current.retry());
    await waitFor(() => expect(result.current.sessions[0]?.botId).toBe("builder-one"));
    expect(result.current.lastActivity).toHaveLength(0);
    expect(result.current.reactions).toEqual({});
  });

  it("uses session-view attempt, approval, question, failure and candidate ids when present", () => {
    const running = bot("one", "build", "builder", "executing", { active_task_id: "task-1" });
    const runningWithWorker = { ...running, worker_thread_id: "w" };
    const waiting = { ...runningWithWorker, state: "paused" as const };
    const baseWorker = {
      bot_id: "build", bot_name: "build", group: "running", status_label: "Working", queue_depth: 0,
      source: "channel", worker_thread_id: "w", task_id: "task-1", attempt_id: "attempt-7",
      approval_id: null, question_id: null, failure_event_id: null, verified_result: null, candidate_revision: null,
    };
    const approval = teamReactions({ one: [runningWithWorker] }, { one: [waiting] }, {}, {}, { one: [{ ...baseWorker, approval_id: "approval-3" } as never] }).builder;
    expect(approval).toMatchObject({ kind: "waiting", phase: "approval", attempt: "attempt-7" });
    expect(approval?.id).toContain("approval-3");
    const question = teamReactions({ one: [runningWithWorker] }, { one: [waiting] }, {}, {}, { one: [{ ...baseWorker, question_id: "question-4" } as never] }).builder;
    expect(question).toMatchObject({ kind: "waiting", phase: "question", attempt: "attempt-7" });
    expect(question?.id).toContain("question-4");

    const failed = { ...runningWithWorker, state: "dormant" as const, status_label: "Failed", last_error: "quota exceeded" };
    const failure = teamReactions({ one: [runningWithWorker] }, { one: [failed] }, {}, {}, { one: [{ ...baseWorker, failure_event_id: "w:9" } as never] }).builder;
    expect(failure).toMatchObject({ kind: "failure", attempt: "attempt-7", phase: "failure" });
    expect(failure?.id).toContain("w:9");

    const reassigned = teamReactions(
      { one: [runningWithWorker] },
      { one: [{ ...runningWithWorker, active_task_id: "task-2" }] },
      {},
      {},
      { one: [{ ...baseWorker, attempt_id: "attempt-8", task_id: "task-2" } as never] },
    ).builder;
    expect(reassigned).toMatchObject({ kind: "assigned", attempt: "attempt-8", phase: "assigned" });
    expect(reassigned?.id).toContain("attempt-8");

    const writer = {
      task_id: "t-w", step_id: "work", bot_id: "build", bot_name: "Builder", reason: "",
      state: "succeeded", queued_at: "2026-12-16T10:00:00Z", started_at: "2026-12-16T10:00:00Z", ended_at: "2026-12-16T10:02:00Z",
      writer_head: "cand-1",
    };
    const check = {
      task_id: "t-c", step_id: "check", bot_id: "review", bot_name: "Reviewer", reason: "",
      state: "succeeded", queued_at: "2026-12-16T10:03:00Z", started_at: "2026-12-16T10:03:00Z", ended_at: "2026-12-16T10:04:00Z",
    };
    const plan = {
      objective: "Ship the fix", acceptance: "Checks pass", delivery: "patch",
      steps: [
        { id: "work", title: "Work", kind: "work", depends_on: [] },
        { id: "check", title: "Check", kind: "check", depends_on: ["work"] },
      ],
    };
    const makeGoal = (attempts: unknown[]) => ({
      id: "goal-1", plan, baseline_head: "base-0", state: "active", checks: [], attempts,
      created_at: "2026-12-16T10:00:00Z", updated_at: "2026-12-16T10:05:00Z",
    }) as never;
    const verifiedSessions = {
      one: [{ ...baseWorker, bot_id: "review", worker_thread_id: "w-review", attempt_id: "t-c", task_id: "t-c", verified_result: true, candidate_revision: "cand-1" } as never],
    };
    const verified = teamReactions({}, {}, { one: makeGoal([writer]) }, { one: makeGoal([writer, check]) }, verifiedSessions).qa;
    expect(verified).toMatchObject({ kind: "verified", revision: "cand-1", attempt: "t-c", phase: "check" });
    expect(verified?.id).toContain("t-c");
    expect(verified?.id).toContain("cand-1");
    // Without session rows the goal's own writer head and task id remain the fallback.
    const fallback = teamReactions({}, {}, { one: makeGoal([writer]) }, { one: makeGoal([writer, check]) }).qa;
    expect(fallback).toMatchObject({ kind: "verified", revision: "cand-1", attempt: "t-c" });
  });
});
