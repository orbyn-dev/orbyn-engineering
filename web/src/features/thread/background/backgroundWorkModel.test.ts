import { describe, expect, it } from "vitest";
import type { LocalServer, PullRequest } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { BackgroundTaskState, SubagentActivity } from "../../../product/timeline/types";
import { PRIMARY_REPO, repoKey, type PullRow } from "../../pulls";
import { buildBackgroundWorkSummary } from "./backgroundWorkModel";

function makeBot(overrides: Partial<DelegatedBotSummary> = {}): DelegatedBotSummary {
  return {
    thread_id: "t-1",
    bot_id: "builder-1",
    bot_name: "Builder",
    role: "builder",
    face_shape: "circle",
    face_color: "#3b82f6",
    state: "executing",
    status_label: "Building",
    queue_depth: 0,
    ...overrides,
  };
}

function makeSubagent(overrides: Partial<SubagentActivity> = {}): SubagentActivity {
  return {
    id: "sub-1",
    tool: "Task",
    status: "running",
    agentPath: "/agents/reviewer",
    model: "claude-sonnet",
    ...overrides,
  };
}

function makeTask(overrides: Partial<BackgroundTaskState> = {}): BackgroundTaskState {
  return {
    taskId: "bg-1",
    kind: "shell",
    command: "npm run dev",
    cwd: "web",
    startedAt: "2026-01-01T00:00:00Z",
    state: "running",
    stoppable: true,
    elapsedSecs: 45,
    ...overrides,
  };
}

function makePull(overrides: Partial<PullRequest> = {}): PullRequest {
  return {
    number: 42,
    title: "Add background work strip",
    url: "https://github.com/orbyn/app/pull/42",
    state: "open",
    draft: false,
    head: "feat/bg-strip",
    base: "main",
    author: null,
    updated_at: null,
    labels: [],
    review_state: null,
    checks_state: "pass",
    checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] },
    ...overrides,
  };
}

describe("buildBackgroundWorkSummary", () => {
  it("returns null for quiet threads with no active background work", () => {
    expect(buildBackgroundWorkSummary({})).toBeNull();
    expect(
      buildBackgroundWorkSummary({
        bots: [
          makeBot({ bot_id: "chief", state: "executing" }),
          makeBot({ bot_id: "b-idle", state: "dormant" }),
          makeBot({ bot_id: "b-retired", state: "retired" }),
        ],
        subagents: [
          makeSubagent({ id: "s-done", status: "completed" }),
          makeSubagent({ id: "s-fail", status: "failed" }),
        ],
        backgroundTasks: {
          "bg-done": makeTask({ taskId: "bg-done", state: "finished" }),
          "bg-stop": makeTask({ taskId: "bg-stop", state: "stopped" }),
        },
        servers: [],
        pullRows: [
          { pull: makePull({ number: 10, state: "merged" }), repo: PRIMARY_REPO },
          { pull: makePull({ number: 11, state: "closed" }), repo: PRIMARY_REPO },
        ],
        watchedByRepo: {},
      }),
    ).toBeNull();
  });

  it("aggregates active subagents, background commands, and open/watched PRs into 3 groups", () => {
    const server: LocalServer = { port: 5173, pid: 9001, process: "vite", in_checkout: true };
    const rows: PullRow[] = [
      {
        pull: makePull({
          number: 99,
          title: "Fix lint",
          checks_state: "pending",
          checks: { total: 3, passing: 1, failing: 0, running: 2, failing_names: [] },
        }),
        repo: PRIMARY_REPO,
      },
    ];

    const summary = buildBackgroundWorkSummary({
      bots: [makeBot({ bot_id: "b1", bot_name: "Builder", role: "builder", state: "executing" })],
      subagents: [makeSubagent({ id: "s1", agentPath: "agents/Scout", status: "working", model: "opus" })],
      backgroundTasks: {
        "bg-shell": makeTask({ taskId: "bg-shell", kind: "shell", command: "pnpm test:watch", elapsedSecs: 120 }),
      },
      servers: [server],
      pullRows: rows,
      watchedByRepo: { [repoKey(PRIMARY_REPO)]: [99] },
    });

    expect(summary).not.toBeNull();
    expect(summary?.totalCount).toBe(5);
    expect(summary?.summaryText).toBe("2 subagents · 2 commands · 1 PR");
    expect(summary?.groups.map((g) => g.kind)).toEqual(["subagents", "commands", "pulls"]);

    const [subagents, commands, pulls] = summary!.groups;
    expect(subagents!.items.map((i) => i.title)).toEqual(["Builder", "Scout"]);
    expect(subagents!.items[0]!.target).toEqual({ kind: "bot", botId: "b1" });
    expect(subagents!.items[1]!.subtitle).toBe("opus");

    expect(commands!.items.map((i) => i.title)).toEqual(["pnpm test:watch", "localhost:5173"]);
    expect(commands!.items[0]!.statusLabel).toBe("Running · 2 min");
    expect(commands!.items[1]!.target).toEqual({
      kind: "server",
      port: 5173,
      url: "http://localhost:5173",
    });

    expect(pulls!.items[0]).toMatchObject({
      title: "#99 Fix lint",
      statusLabel: "1 of 3 checks done",
      tone: "running",
      target: { kind: "pull", number: 99 },
    });
    expect(pulls!.items[0]!.subtitle).toContain("Watching");
  });

  it("uses singular/plural labels accurately and prioritizes watched PRs including secondary repos", () => {
    const secondaryRepo = { id: "repo-2", name: "docs", primary: false };
    const rows: PullRow[] = [
      { pull: makePull({ number: 5, title: "Open PR" }), repo: PRIMARY_REPO },
      {
        pull: makePull({
          number: 12,
          title: "Watched docs PR",
          state: "open",
          checks_state: "fail",
          checks: { total: 2, passing: 1, failing: 1, running: 0, failing_names: ["ci"] },
        }),
        repo: secondaryRepo,
      },
    ];

    const summary = buildBackgroundWorkSummary({
      bots: [makeBot({ bot_id: "b-paused", bot_name: "Reviewer", role: "reviewer", state: "paused", status_label: "" })],
      backgroundTasks: {
        "bg-1": makeTask({ taskId: "bg-1", kind: "workflow", command: "ci-watch", elapsedSecs: undefined }),
      },
      pullRows: rows,
      watchedByRepo: { [repoKey(secondaryRepo)]: [12] },
    });

    expect(summary?.summaryText).toBe("1 subagent · 1 command · 2 PRs");
    expect(summary?.groups[0]?.items[0]?.tone).toBe("warn");
    expect(summary?.groups[0]?.items[0]?.statusLabel).toBe("Waiting on you");

    const pullItems = summary?.groups[2]?.items ?? [];
    expect(pullItems[0]).toMatchObject({
      title: "docs #12 Watched docs PR",
      statusLabel: "1 of 2 checks failed",
      tone: "fail",
      target: { kind: "pull", number: 12, repoId: "repo-2" },
    });
    expect(pullItems[1]).toMatchObject({
      title: "#5 Open PR",
      tone: "pass",
      target: { kind: "pull", number: 5 },
    });
  });

  it("routes running agent background tasks into the subagents group", () => {
    const summary = buildBackgroundWorkSummary({
      backgroundTasks: {
        "agent-1": makeTask({ taskId: "agent-1", kind: "agent", command: null, tool: "Verifier", elapsedSecs: 15 }),
      },
    });

    expect(summary?.summaryText).toBe("1 subagent");
    expect(summary?.groups).toHaveLength(1);
    expect(summary?.groups[0]?.kind).toBe("subagents");
    expect(summary?.groups[0]?.items[0]).toMatchObject({
      title: "Verifier",
      subtitle: "Agent",
      statusLabel: "Running · 15s",
    });
  });

  it("ignores unsettled log.subagents when hasActiveRun is false", () => {
    const unsettled = [makeSubagent({ id: "sub-phantom", status: "running", agentPath: "agents/Ghost" })];

    expect(
      buildBackgroundWorkSummary({
        subagents: unsettled,
        hasActiveRun: false,
      }),
    ).toBeNull();

    const active = buildBackgroundWorkSummary({
      subagents: unsettled,
      hasActiveRun: true,
    });
    expect(active?.summaryText).toBe("1 subagent");
    expect(active?.groups[0]?.items[0]?.title).toBe("Ghost");
  });

  it("deduplicates subagents against matching agent background tasks and merges elapsedSecs", () => {
    const summary = buildBackgroundWorkSummary({
      hasActiveRun: true,
      subagents: [
        makeSubagent({
          id: "sub-1",
          parentToolCallId: "tc-agent-1",
          agentPath: "agents/Reviewer",
          status: "working",
          model: "opus",
        }),
      ],
      backgroundTasks: {
        "bg-agent-1": makeTask({
          taskId: "bg-agent-1",
          toolCallId: "tc-agent-1",
          kind: "agent",
          command: null,
          tool: "Reviewer",
          elapsedSecs: 95,
        }),
        "bg-agent-other": makeTask({
          taskId: "bg-agent-other",
          toolCallId: "tc-agent-2",
          kind: "agent",
          command: null,
          tool: "Scout",
          elapsedSecs: 12,
        }),
      },
    });

    expect(summary?.summaryText).toBe("2 subagents");
    const items = summary?.groups[0]?.items ?? [];
    expect(items).toHaveLength(2);
    expect(items[0]).toMatchObject({
      id: "subagent:sub-1",
      title: "Reviewer",
      statusLabel: "Working · 1 min",
    });
    expect(items[1]).toMatchObject({
      id: "task:bg-agent-other",
      title: "Scout",
      statusLabel: "Running · 12s",
    });
  });
});
