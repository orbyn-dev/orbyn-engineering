import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { sessionReactionsOf, useSessionReactions } from "../sessionMotion";

const worker = (over: Partial<SessionWorker> = {}): SessionWorker => ({
  bot_id: "build", bot_name: "U2", group: "running", status_label: "Working", queue_depth: 0, source: "channel",
  worker_thread_id: "w-build", task_id: "task-1", attempt_id: "task-1",
  ...over,
});

const view = (workers: SessionWorker[], threadId = "lead"): ThreadSessionView => ({
  thread_id: threadId, project_id: "p1", generated_at: "2026-12-16T10:41:00Z",
  environment: { project_name: "Atlas", trusted: true },
  workers, shared_tasks: [], background_jobs: [], notices: [],
});

describe("session motion reactions", () => {
  it("never fires on an initial read, an empty previous read or a new worker session", () => {
    expect(sessionReactionsOf(null, [worker()], "lead")).toEqual({});
    expect(sessionReactionsOf([], [worker()], "lead")).toEqual({});
    expect(sessionReactionsOf([worker({ worker_thread_id: "old" })], [worker({ worker_thread_id: "new", failure_event_id: "w:1" })], "lead")).toEqual({});
    expect(sessionReactionsOf([worker()], [worker({ bot_id: "other" })], "lead")).toEqual({});
  });

  it("fires failure, waiting, assigned and verified with the session view's stable ids", () => {
    const failure = sessionReactionsOf([worker()], [worker({ failure_event_id: "w-build:9" })], "lead");
    expect(failure.build).toMatchObject({ kind: "failure", attempt: "task-1", phase: "failure" });
    expect(failure.build?.id).toContain("w-build:9");
    // The same failure event does not replay on the next read.
    expect(sessionReactionsOf([worker({ failure_event_id: "w-build:9" })], [worker({ failure_event_id: "w-build:9" })], "lead")).toEqual({});

    const approval = sessionReactionsOf([worker()], [worker({ approval_id: "approval-7" })], "lead");
    expect(approval.build).toMatchObject({ kind: "waiting", phase: "approval", attempt: "task-1" });
    expect(approval.build?.id).toContain("approval-7");
    const question = sessionReactionsOf([worker()], [worker({ question_id: "question-2" })], "lead");
    expect(question.build).toMatchObject({ kind: "waiting", phase: "question" });
    expect(question.build?.id).toContain("question-2");

    const assigned = sessionReactionsOf([worker({ attempt_id: null })], [worker({ attempt_id: "attempt-8" })], "lead");
    expect(assigned.build).toMatchObject({ kind: "assigned", attempt: "attempt-8", phase: "assigned" });
    expect(assigned.build?.id).toContain("attempt-8");
    const replaced = sessionReactionsOf([worker({ attempt_id: "attempt-7" })], [worker({ attempt_id: "attempt-8" })], "lead");
    expect(replaced.build).toMatchObject({ kind: "assigned", attempt: "attempt-8" });

    const verified = sessionReactionsOf(
      [worker({ verified_result: false })],
      [worker({ verified_result: true, candidate_revision: "e421c7abcdef" })],
      "lead",
    );
    expect(verified.build).toMatchObject({ kind: "verified", revision: "e421c7abcdef", attempt: "task-1" });
    expect(verified.build?.id).toContain("e421c7abcdef");
    expect(sessionReactionsOf(
      [worker({ verified_result: true, candidate_revision: "e421c7abcdef" })],
      [worker({ verified_result: true, candidate_revision: "e421c7abcdef" })],
      "lead",
    )).toEqual({});
    // A newer candidate is a new verified event.
    expect(sessionReactionsOf(
      [worker({ verified_result: true, candidate_revision: "e421c7abcdef" })],
      [worker({ verified_result: true, candidate_revision: "bbbbbbbbbbbb" })],
      "lead",
    ).build).toMatchObject({ kind: "verified", revision: "bbbbbbbbbbbb" });
  });

  it("returns fresh reactions between connected reads and resets on a thread change or a dropped view", () => {
    const { result, rerender } = renderHook(({ threadId, next }) => useSessionReactions(threadId, next), {
      initialProps: { threadId: "lead", next: view([worker()]) as ThreadSessionView | null },
    });
    expect(result.current).toEqual({});
    rerender({ threadId: "lead", next: view([worker({ approval_id: "approval-7" })]) });
    expect(result.current.build).toMatchObject({ kind: "waiting", phase: "approval" });
    // Pressing the same read again does not replay.
    rerender({ threadId: "lead", next: view([worker({ approval_id: "approval-7" })]) });
    expect(result.current).toEqual({});
    // A dropped view followed by a read is treated as a fresh connection, not a transition.
    rerender({ threadId: "lead", next: null });
    expect(result.current).toEqual({});
    rerender({ threadId: "lead", next: view([worker({ failure_event_id: "w-build:9" })]) });
    expect(result.current).toEqual({});
    // Another thread's view is ignored.
    rerender({ threadId: "other", next: view([worker({ failure_event_id: "w-build:10" })], "lead") });
    expect(result.current).toEqual({});
    act(() => undefined);
  });
});
