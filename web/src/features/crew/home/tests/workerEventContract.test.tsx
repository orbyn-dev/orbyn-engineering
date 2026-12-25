import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import type { SessionTask } from "../../../../generated/SessionTask";
import type { SessionWorker } from "../../../../generated/SessionWorker";
import type { SessionWorkspaceLease } from "../../../../generated/SessionWorkspaceLease";
import type { ThreadChannelEvent } from "../../../../generated/ThreadChannelEvent";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import {
  applyLiveChannelEvent,
  applyLiveSessionSnapshot,
  projectWorkerStrip,
} from "../board/liveBoardModel";
import { CrewGoalSummary } from "../CrewGoalSummary";
import {
  classifyParallelState,
  summarizeGoalParallelism,
  summarizeSessionParallelism,
} from "../goalOverlap";
import { goalRows } from "../goalRows";

const LEASE_A: SessionWorkspaceLease = {
  workspace_id: "ws:code:builder-a",
  mode: "code",
  generation: 1,
  checkout: "/tmp/wt/crew-builder-a",
};

const LEASE_B: SessionWorkspaceLease = {
  workspace_id: "ws:code:builder-b",
  mode: "code",
  generation: 1,
  checkout: "/tmp/wt/crew-builder-b",
};

function canonicalGoal(options?: { includeUnknownWorker?: boolean }): CrewGoal {
  const includeUnknown = options?.includeUnknownWorker ?? false;
  return {
    id: "goal-4434",
    baseline_head: "a41c9e2".padEnd(40, "0"),
    checks: ["vitest"],
    state: "active",
    created_at: "2026-12-21T10:00:00.000Z",
    updated_at: "2026-12-21T10:03:00.000Z",
    plan: {
      objective: "Ship parallel worker contracts cleanly",
      acceptance: "Overlapping workers, serialized conflict, and unknown timestamps stay honest",
      delivery: "pr",
      steps: [
        { id: "step-a", kind: "work", title: "Build contract types", depends_on: [] },
        { id: "step-b", kind: "work", title: "Build projection layer", depends_on: [] },
        { id: "step-c", kind: "work", title: "Run serialized conflict step", depends_on: ["step-a"] },
        ...(includeUnknown
          ? [{ id: "step-u", kind: "work", title: "Worker with missing timestamps", depends_on: [] }]
          : []),
      ],
    },
    attempts: [
      {
        task_id: "task-a-1",
        step_id: "step-a",
        attempt_number: 1,
        bot_id: "builder-a",
        bot_name: "Builder A",
        reason: "Implement contract types",
        state: "running",
        queued_at: "2026-12-21T10:00:00.000Z",
        started_at: "2026-12-21T10:00:10.000Z",
        ended_at: "2026-12-21T10:02:10.000Z",
      },
      {
        task_id: "task-b-1",
        step_id: "step-b",
        attempt_number: 1,
        bot_id: "builder-b",
        bot_name: "Builder B",
        reason: "Implement projection",
        state: "running",
        queued_at: "2026-12-21T10:00:30.000Z",
        started_at: "2026-12-21T10:01:00.000Z",
        ended_at: "2026-12-21T10:03:00.000Z",
      },
      ...(includeUnknown
        ? [
            {
              task_id: "task-u-1",
              step_id: "step-u",
              attempt_number: 1,
              bot_id: "builder-u",
              bot_name: "Builder U",
              reason: "Missing timestamps",
              state: "running",
              queued_at: "2026-12-21T10:00:45.000Z",
              started_at: null,
              ended_at: null,
            },
          ]
        : []),
    ],
  };
}

function canonicalSessionView(options?: {
  includeUnknownWorker?: boolean;
  revision?: number;
}): ThreadSessionView {
  const includeUnknown = options?.includeUnknownWorker ?? false;
  const workers: SessionWorker[] = [
    {
      worker_thread_id: "thr-worker-a",
      task_id: "task-a-1",
      bot_id: "builder-a",
      bot_name: "Builder A",
      role: "builder",
      group: "running",
      status_label: "Working",
      queue_depth: 0,
      source: "goal",
      attempt_id: "task-a-1",
      attempt_number: 1,
      started_at: "2026-12-21T10:00:10.000Z",
      ended_at: "2026-12-21T10:02:10.000Z",
      workspace: LEASE_A,
    },
    {
      worker_thread_id: "thr-worker-b",
      task_id: "task-b-1",
      bot_id: "builder-b",
      bot_name: "Builder B",
      role: "builder",
      group: "running",
      status_label: "Working",
      queue_depth: 0,
      source: "goal",
      attempt_id: "task-b-1",
      attempt_number: 1,
      started_at: "2026-12-21T10:01:00.000Z",
      ended_at: "2026-12-21T10:03:00.000Z",
      workspace: LEASE_B,
    },
    ...(includeUnknown
      ? [
          {
            worker_thread_id: "thr-worker-u",
            task_id: "task-u-1",
            bot_id: "builder-u",
            bot_name: "Builder U",
            role: "builder" as const,
            group: "running",
            status_label: "Working",
            queue_depth: 0,
            source: "goal",
            attempt_id: "task-u-1",
            attempt_number: 1,
          },
        ]
      : []),
  ];

  const sharedTasks: SessionTask[] = [
    {
      id: "step-a",
      title: "Build contract types",
      kind: "work",
      state: "in_progress",
      depends_on: [],
      blocked_by: [],
      owner_bot_id: "builder-a",
      owner_bot_name: "Builder A",
      verification: "not_required",
      attempts: [
        {
          task_id: "task-a-1",
          bot_id: "builder-a",
          bot_name: "Builder A",
          state: "running",
          attempt_number: 1,
          queued_at: "2026-12-21T10:00:00.000Z",
          worker_thread_id: "thr-worker-a",
          started_at: "2026-12-21T10:00:10.000Z",
          ended_at: "2026-12-21T10:02:10.000Z",
          superseded: false,
        },
      ],
    },
    {
      id: "step-b",
      title: "Build projection layer",
      kind: "work",
      state: "in_progress",
      depends_on: [],
      blocked_by: [],
      owner_bot_id: "builder-b",
      owner_bot_name: "Builder B",
      verification: "not_required",
      attempts: [
        {
          task_id: "task-b-1",
          bot_id: "builder-b",
          bot_name: "Builder B",
          state: "running",
          attempt_number: 1,
          queued_at: "2026-12-21T10:00:30.000Z",
          worker_thread_id: "thr-worker-b",
          started_at: "2026-12-21T10:01:00.000Z",
          ended_at: "2026-12-21T10:03:00.000Z",
          superseded: false,
        },
      ],
    },
    {
      id: "step-c",
      title: "Run serialized conflict step",
      kind: "work",
      state: "blocked",
      depends_on: ["step-a"],
      blocked_by: ["step-a"],
      verification: "not_required",
      attempts: [],
    },
    ...(includeUnknown
      ? [
          {
            id: "step-u",
            title: "Worker with missing timestamps",
            kind: "work",
            state: "in_progress",
            depends_on: [],
            blocked_by: [],
            owner_bot_id: "builder-u",
            owner_bot_name: "Builder U",
            verification: "not_required",
            attempts: [
              {
                task_id: "task-u-1",
                bot_id: "builder-u",
                bot_name: "Builder U",
                state: "running",
                attempt_number: 1,
                queued_at: "2026-12-21T10:00:45.000Z",
                worker_thread_id: "thr-worker-u",
                started_at: null,
                ended_at: null,
                superseded: false,
              },
            ],
          },
        ]
      : []),
  ];

  return {
    thread_id: "thr-parent-4434",
    project_id: "proj-4434",
    generated_at: "2026-12-21T10:03:00.000Z",
    revision: options?.revision ?? 4,
    environment: {
      project_name: "orbyn-engineering",
      trusted: true,
    },
    workers,
    shared_tasks: sharedTasks,
    background_jobs: [],
    notices: [],
  };
}

describe("#4434 shared worker event contract agreement", () => {
  it("board selectors and #4412 inspector agree on overlapping workers and serialized conflict", () => {
    const goal = canonicalGoal();
    const view = canonicalSessionView();
    const nowMs = Date.parse("2026-12-21T10:03:00.000Z");

    const goalSummary = summarizeGoalParallelism(goal, nowMs);
    const sessionSummary = summarizeSessionParallelism({
      workers: view.workers,
      tasks: view.shared_tasks,
      goal,
      nowMs,
    });

    // Both selectors agree on 70s real overlap (10:01:00Z..10:02:10Z = 70s).
    expect(goalSummary.mode).toBe("parallel");
    expect(sessionSummary.mode).toBe("parallel");
    expect(goalSummary.overlapMs).toBe(70_000);
    expect(sessionSummary.overlapMs).toBe(70_000);
    expect(goalSummary.incompleteTiming).toBe(false);
    expect(sessionSummary.incompleteTiming).toBe(false);

    // Live board worker projection preserves distinct workspace leases and step bindings for overlapping workers.
    const channelBots: DelegatedBotSummary[] = view.workers.map((worker) => ({
      thread_id: view.thread_id,
      bot_id: worker.bot_id,
      bot_name: worker.bot_name,
      role: worker.role ?? "builder",
      face_shape: "hex",
      face_color: "#3b82f6",
      state: "executing",
      status_label: worker.status_label,
      queue_depth: worker.queue_depth,
      attempt_id: worker.attempt_id ?? undefined,
      attempt_number: worker.attempt_number ?? undefined,
      started_at: worker.started_at ?? undefined,
      ended_at: worker.ended_at ?? undefined,
      workspace: worker.workspace ?? undefined,
    }));
    const stripCards = projectWorkerStrip(goal, goalRows(goal), channelBots);
    expect(stripCards.map((card) => ({
      botId: card.botId,
      mode: card.mode,
      workspaceId: card.workspaceId,
      stepId: card.stepId,
    }))).toEqual([
      { botId: "builder-a", mode: "code", workspaceId: "ws:code:builder-a", stepId: "step-a" },
      { botId: "builder-b", mode: "code", workspaceId: "ws:code:builder-b", stepId: "step-b" },
    ]);

    // Serialized conflict step-c is classified as waiting on step-a.
    expect(
      classifyParallelState({
        state: "blocked",
        waitingOnCount: 1,
      }),
    ).toBe("waiting");
    expect(goalSummary.waitingCount).toBe(1);
    expect(sessionSummary.waitingCount).toBe(1);
    expect(
      sessionSummary.dependencyChains.some(
        (chain) => chain.map((n) => n.id).join("->") === "step-a->step-c",
      ),
    ).toBe(true);

    // #4412 inspector renders the exact same overlap summary.
    render(<CrewGoalSummary goal={goal} />);
    expect(screen.getByText(/Up to 2 writers at once/i)).toBeInTheDocument();
  });

  it("unknown/missing timestamps force timing_omitted without fabricating overlap", () => {
    const goal = canonicalGoal({ includeUnknownWorker: true });
    const view = canonicalSessionView({ includeUnknownWorker: true });
    const nowMs = Date.parse("2026-12-21T10:03:00.000Z");

    const goalSummary = summarizeGoalParallelism(goal, nowMs);
    const sessionSummary = summarizeSessionParallelism({
      workers: view.workers,
      tasks: view.shared_tasks,
      goal,
      nowMs,
    });

    expect(goalSummary.mode).toBe("timing_omitted");
    expect(sessionSummary.mode).toBe("timing_omitted");
    expect(goalSummary.overlapMs).toBeNull();
    expect(sessionSummary.overlapMs).toBeNull();
    expect(goalSummary.incompleteTiming).toBe(true);
    expect(sessionSummary.incompleteTiming).toBe(true);

    render(<CrewGoalSummary goal={goal} />);
    expect(screen.getByText(/Timing omitted/i)).toBeInTheDocument();
  });

  it("reconnect snapshot recovery rejects stale seq/revision and preserves exact derived state", () => {
    const beforeDrop = canonicalSessionView({ revision: 7 });
    const staleSnapshot = canonicalSessionView({ revision: 6, includeUnknownWorker: true });
    const duplicateSnapshot = canonicalSessionView({ revision: 7, includeUnknownWorker: true });
    const nextSnapshot = canonicalSessionView({ revision: 8 });
    const goal = canonicalGoal();
    const nowMs = Date.parse("2026-12-21T10:03:00.000Z");

    const ev12: ThreadChannelEvent = {
      thread_id: beforeDrop.thread_id,
      state: "dispatched",
      bots: [
        {
          thread_id: beforeDrop.thread_id,
          bot_id: "builder-a",
          bot_name: "Builder A",
          role: "builder",
          face_shape: "hex",
          face_color: "#3b82f6",
          state: "executing",
          status_label: "Working",
          queue_depth: 0,
          attempt_id: "task-a-1",
          attempt_number: 1,
          started_at: "2026-12-21T10:00:10.000Z",
          workspace: LEASE_A,
        },
      ],
      timestamp: "2026-12-21T10:01:00.000Z",
      seq: 12,
    };
    const ev11Stale: ThreadChannelEvent = {
      ...ev12,
      state: "idle",
      bots: [],
      timestamp: "2026-12-21T10:00:50.000Z",
      seq: 11,
    };
    const ev13: ThreadChannelEvent = {
      ...ev12,
      timestamp: "2026-12-21T10:02:00.000Z",
      seq: 13,
    };

    const firstEvent = applyLiveChannelEvent(null, ev12);
    expect(firstEvent).toEqual({ accepted: true, nextSeq: 12, event: ev12 });

    // Stale lower seq and duplicate seq are rejected by the real monotonic guard.
    const rejectedLower = applyLiveChannelEvent(firstEvent.nextSeq, ev11Stale);
    expect(rejectedLower).toEqual({ accepted: false, nextSeq: 12, event: null });
    const rejectedDup = applyLiveChannelEvent(firstEvent.nextSeq, ev12);
    expect(rejectedDup).toEqual({ accepted: false, nextSeq: 12, event: null });

    const nextEvent = applyLiveChannelEvent(rejectedLower.nextSeq, ev13);
    expect(nextEvent).toEqual({ accepted: true, nextSeq: 13, event: ev13 });

    const initialSnap = applyLiveSessionSnapshot(null, beforeDrop);
    expect(initialSnap).toEqual({ accepted: true, nextRev: 7, snapshot: beforeDrop });
    let activeView = initialSnap.snapshot!;
    let highWaterRev = initialSnap.nextRev;

    const summaryBefore = summarizeSessionParallelism({
      workers: activeView.workers,
      tasks: activeView.shared_tasks,
      goal,
      nowMs,
    });

    // Out-of-order lower revision and duplicate revision are rejected so stale timing_omitted state cannot regress the UI.
    for (const candidate of [staleSnapshot, duplicateSnapshot]) {
      const guarded = applyLiveSessionSnapshot(highWaterRev, candidate);
      expect(guarded).toEqual({ accepted: false, nextRev: 7, snapshot: null });
      if (guarded.accepted && guarded.snapshot) activeView = guarded.snapshot;
      highWaterRev = guarded.nextRev;
    }

    const summaryAfterRejected = summarizeSessionParallelism({
      workers: activeView.workers,
      tasks: activeView.shared_tasks,
      goal,
      nowMs,
    });
    expect(summaryAfterRejected).toEqual(summaryBefore);

    // Newer revision advances the high-water mark cleanly.
    const advanced = applyLiveSessionSnapshot(highWaterRev, nextSnapshot);
    expect(advanced).toEqual({ accepted: true, nextRev: 8, snapshot: nextSnapshot });
  });
});
