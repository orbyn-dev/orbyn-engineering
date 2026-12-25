import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import type { FlowMap } from "../../../generated/FlowMap";
import type { FlowRunPage } from "../../../generated/FlowRunPage";
import type { FlowStage } from "../../../generated/FlowStage";
import type { FlowTaskDetail } from "../../../generated/FlowTaskDetail";
import type { FlowTaskList } from "../../../generated/FlowTaskList";
import type { FlowTaskRow } from "../../../generated/FlowTaskRow";
import { useConnection } from "../../../product/state/connection";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import { installMockFetch } from "../../../test-support";
import { ThreadView } from "../../thread/ThreadView";
import { CrewSummaryCard } from "./CrewSummaryCard";
import { buildCrewSummaryModel, formatElapsed, hasCrewToolCall, isCrewToolName } from "./crewSummary";

const STAGES: FlowStage[] = ["brief", "route", "build", "checks", "code", "security", "finding", "merge", "main", "you"];

function makeTask(patch: Partial<FlowTaskRow> = {}): FlowTaskRow {
  return {
    id: "task-1",
    name: "Fix login redirect",
    kind: "implement",
    engine: "claude",
    owner: "Lead",
    state: "passed",
    could_not_start: false,
    round: 1,
    resumed: false,
    created_at: "2026-12-06T10:00:00Z",
    updated_at: "2026-12-06T10:04:12Z",
    cells: STAGES.map((stage) => ({
      stage,
      state: "done",
      ...(stage === "checks" ? { passed: 2, of: 2 } : {}),
    })),
    ...patch,
  };
}

function makeThread(id = "lead-thread-1"): Thread {
  return {
    id,
    project_id: "p-app",
    title: "Fix login redirect",
    engine: "claude",
    model: null,
    cwd: "/repo/app",
    worktree: null,
    skill_profile: null,
    active_run: null,
    last_run_state: "completed",
    scratch: false,
    created_at: "2026-12-06T10:00:00Z",
    updated_at: "2026-12-06T10:04:12Z",
  };
}

function stubCrewRoutes({
  tasks = [],
  map = null,
  detail = null,
  run = null,
}: {
  tasks?: FlowTaskRow[];
  map?: FlowMap | null;
  detail?: FlowTaskDetail | null;
  run?: FlowRunPage | null;
}) {
  const base = fetch;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.startsWith("/api/crew/flow/tasks?")) {
        const body: FlowTaskList = {
          crew: "lead-thread-1",
          counts: { all: tasks.length, needs_you: 0, reviewing: 0, failed: 0, passed: 0 },
          tasks,
          total: tasks.length,
          next_offset: null,
          truncated: false,
        };
        return new Response(JSON.stringify(body), { status: 200 });
      }
      if (url.startsWith("/api/crew/flow/map?")) {
        return map
          ? new Response(JSON.stringify(map), { status: 200 })
          : new Response(JSON.stringify({ error: { code: "not_found", message: "none" } }), { status: 404 });
      }
      if (/^\/api\/crew\/flow\/tasks\/[^/]+$/.test(url)) {
        return detail
          ? new Response(JSON.stringify(detail), { status: 200 })
          : new Response(JSON.stringify({ error: { code: "not_found", message: "none" } }), { status: 404 });
      }
      if (/^\/api\/crew\/flow\/tasks\/[^/]+\/run$/.test(url)) {
        return run
          ? new Response(JSON.stringify(run), { status: 200 })
          : new Response(JSON.stringify({ error: { code: "not_found", message: "none" } }), { status: 404 });
      }
      return base(input, init);
    }),
  );
}

beforeEach(() => {
  installMockFetch();
  useConnection.setState({ remote: false, crewPreview: true });
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  window.location.hash = "";
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("crewSummary pure model", () => {
  it("recognizes crew tool calls and formats elapsed durations", () => {
    expect(isCrewToolName("crew_start")).toBe(true);
    expect(isCrewToolName("mcp__orbyn_engineering__crew_route")).toBe(true);
    expect(isCrewToolName("bash")).toBe(false);
    expect(hasCrewToolCall(undefined)).toBe(false);
    expect(
      hasCrewToolCall([
        {
          kind: "tool",
          key: "t1",
          seq: 1,
          ts: "2026-12-06T10:00:00Z",
          runId: "r1",
          callId: "call-1",
          name: "mcp__orbyn_engineering__crew_route",
          args: "{}",
          output: "",
          result: null,
          exitCode: null,
          done: true,
        },
      ]),
    ).toBe(true);
    expect(formatElapsed("2026-12-06T10:00:00Z", Date.parse("2026-12-06T10:04:12Z"))).toBe("4m 12s");
    expect(formatElapsed("2026-12-06T10:00:00Z", Date.parse("2026-12-06T10:15:00Z"))).toBe("15m");
    expect(formatElapsed("invalid", 1000)).toBeNull();
  });

  it("treats budget stops as Stopped rather than Failed", () => {
    const model = buildCrewSummaryModel({
      tasks: [makeTask({ id: "t-stop", state: "stopped", name: "docs" })],
    });
    expect(model.status.label).toBe("Stopped");
    expect(model.failedSentenceCount).toBe(0);
    expect(model.workers[0]).toMatchObject({ kind: "stopped", stateText: "Stopped" });
  });
});

describe("CrewSummaryCard", () => {
  it("renders nothing and makes zero requests when Crew Preview is off", async () => {
    useConnection.setState({ crewPreview: false });
    const { container } = render(<CrewSummaryCard thread={makeThread()} />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(container).toBeEmptyDOMElement();
    expect(vi.mocked(fetch)).not.toHaveBeenCalled();
  });

  it("renders nothing on a non-crew thread with zero tasks and no crew tool calls", async () => {
    stubCrewRoutes({ tasks: [] });
    const { container } = render(<CrewSummaryCard thread={makeThread()} />);
    await waitFor(() => expect(vi.mocked(fetch)).toHaveBeenCalled());
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(container).toBeEmptyDOMElement();
  });

  it("summary-crew-collapsed & summary-crew-expanded: starts collapsed and expands to show stage progress, active reviewer lanes, and Open in Crew", async () => {
    const user = userEvent.setup();
    const task = makeTask();
    const detail: FlowTaskDetail = {
      crew: "lead-thread-1",
      row: task,
      brief: { purpose: "Fix redirect", files: ["auth/redirect.ts"], budget_turns: 10, budget_minutes: 30 },
      lanes: [
        { lane: "correctness", group: "code", task: "lane-1", round: 1, state: "running", engine: "opencode", findings: 0, confirmed: 0, unconfirmed: 0 },
        { lane: "security", group: "security", task: "lane-2", round: 1, state: "passed", engine: "codex", findings: 0, confirmed: 0, unconfirmed: 0 },
      ],
      review_consents: [],
      same_engine_security_high: false,
      findings: [],
      gates: [],
      rounds: [{ n: 1, task: "task-1", state: "passed" }],
      truncated: false,
    };
    const run: FlowRunPage = {
      crew: "lead-thread-1",
      task: "task-1",
      state: "passed",
      finished: true,
      checks: [],
      not_verified: ["“Login still works in the browser” has no check behind it"],
      added_checks: [],
      truncated: false,
    };
    stubCrewRoutes({ tasks: [task], detail, run });

    render(<CrewSummaryCard thread={makeThread()} />);

    const card = await screen.findByRole("region", { name: "Crew summary" });
    expect(card).toHaveAttribute("data-expanded", "false");
    expect(within(card).getByText("Fix login redirect")).toBeVisible();
    expect(within(card).getByText("Passed")).toBeVisible();
    expect(within(card).getByText("4m 12s")).toBeVisible();
    expect(within(card).getByText(/1 of 1 task passed/)).toBeVisible();

    const expandBtn = within(card).getByRole("button", { name: "Expand" });
    expect(expandBtn).toHaveAttribute("aria-expanded", "false");
    expect(within(card).queryByRole("list", { name: "Stage progress" })).toBeNull();
    expect(within(card).queryByRole("list", { name: "Reviewer lanes" })).toBeNull();

    await user.click(expandBtn);

    expect(card).toHaveAttribute("data-expanded", "true");
    expect(within(card).getByRole("button", { name: "Collapse" })).toHaveAttribute("aria-expanded", "true");
    expect(within(card).getByText("Workers run as you, with your machine’s permissions.")).toBeVisible();
    const stages = within(card).getByRole("list", { name: "Stage progress" });
    expect(stages).toHaveTextContent("Checks: 2 of 2");
    const lanes = await within(card).findByRole("list", { name: "Reviewer lanes" });
    expect(lanes).toHaveTextContent("correctness");
    expect(lanes).toHaveTextContent("Reviewing");
    expect(lanes).toHaveTextContent("security");
    expect(lanes).toHaveTextContent("No findings");
    expect(within(card).getByText("“Login still works in the browser” has no check behind it")).toBeVisible();

    const openLink = within(card).getByRole("link", { name: "Open in Crew" });
    expect(openLink).toHaveAttribute("href", "#/crew/activity?task=task-1");
    await user.click(openLink);
    expect(window.location.hash).toBe("#/crew/activity?task=task-1");
  });

  it("summary-crew-running: shows in-progress counts and ACP next-turn delivery", async () => {
    const runningTask = makeTask({
      id: "t-run",
      name: "review",
      engine: "opencode",
      state: "running",
      cells: STAGES.map((stage) => ({
        stage,
        state: stage === "checks" ? "running" : "pending",
        ...(stage === "checks" ? { passed: 0, of: 3 } : {}),
      })),
    });
    const map: FlowMap = {
      crew: "lead-thread-1",
      idle: false,
      truncated: false,
      engines: [],
      nodes: [
        {
          member: "worker-1",
          role: "worker",
          task: "t-run",
          engine: "opencode",
          state: "running",
          quiet: "active",
          engine_status: "ready",
          subagents: "not_reported",
          outcome: "review",
          lease: [],
          read_only: true,
          unread: 0,
        },
      ],
      edges: [
        {
          from: "lead-01",
          to: "worker-1",
          kind: "message",
          label: "a message",
          count: 1,
          delivery: "next_turn",
        },
      ],
    };
    stubCrewRoutes({ tasks: [runningTask], map });

    render(<CrewSummaryCard thread={makeThread()} initialExpanded />);

    const card = await screen.findByRole("region", { name: "Crew summary" });
    expect(within(card).getByText("Running", { selector: ".crew-sum-pill" })).toBeVisible();
    expect(within(card).getByText("0 of 1 task passed so far · 0 of 3 checks run")).toBeVisible();
    await waitFor(() => expect(card).toHaveTextContent("Running · next turn"));
  });

  it("summary-crew-failed: highlights failed task count and shows What failed", async () => {
    const passed = makeTask({ id: "t-ok", name: "redirect.ts", state: "passed" });
    const failed = makeTask({
      id: "t-fail",
      name: "tests",
      engine: "codex",
      state: "failed",
      cells: STAGES.map((stage) => ({
        stage,
        state: stage === "checks" ? "failed" : "done",
        ...(stage === "checks" ? { passed: 2, of: 3 } : {}),
      })),
    });
    const detail: FlowTaskDetail = {
      crew: "lead-thread-1",
      row: failed,
      brief: { purpose: "Run tests", files: [], budget_turns: 10, budget_minutes: 30 },
      lanes: [],
      review_consents: [],
      same_engine_security_high: false,
      findings: [
        {
          id: "f1",
          lane: "correctness",
          round: 1,
          severity: "high",
          path: "auth/redirect.test.ts",
          line: 12,
          claim: "The redirect test fails for “next=//evil.com”",
          evidence: "",
          check: "confirmed",
          status: "open",
          blocks: true,
        },
      ],
      gates: [],
      rounds: [{ n: 1, task: "t-fail", state: "failed" }],
      truncated: false,
    };
    stubCrewRoutes({ tasks: [passed, failed], detail });

    render(<CrewSummaryCard thread={makeThread()} initialExpanded />);

    const card = await screen.findByRole("region", { name: "Crew summary" });
    expect(within(card).getByText("Failed", { selector: ".crew-sum-pill" })).toBeVisible();
    expect(card).toHaveTextContent("1 of 2 tasks passed · 1 failed · 4 of 5 checks passed");
    expect(await within(card).findByText("What failed")).toBeVisible();
    expect(within(card).getByText("The redirect test fails for “next=//evil.com”")).toBeVisible();
  });

  it("summary-crew-stale: distinguishes neutral Quiet for 5 min from amber May be stuck · 15 min", async () => {
    const quietTask = makeTask({ id: "t-q", name: "redirect.ts", engine: "claude", state: "running" });
    const stuckTask = makeTask({ id: "t-s", name: "review", engine: "opencode", state: "needs_person" });
    const map: FlowMap = {
      crew: "lead-thread-1",
      idle: false,
      truncated: false,
      engines: [],
      nodes: [
        {
          member: "w1",
          role: "worker",
          task: "t-q",
          engine: "claude",
          state: "running",
          quiet: "quiet",
          engine_status: "ready",
          subagents: "not_reported",
          outcome: "redirect.ts",
          lease: [],
          read_only: true,
          unread: 0,
        },
        {
          member: "w2",
          role: "worker",
          task: "t-s",
          engine: "opencode",
          state: "needs_person",
          quiet: "may_be_stuck",
          engine_status: "ready",
          subagents: "not_reported",
          outcome: "review",
          lease: [],
          read_only: true,
          unread: 0,
        },
      ],
      edges: [],
    };
    stubCrewRoutes({ tasks: [quietTask, stuckTask], map });

    render(<CrewSummaryCard thread={makeThread()} initialExpanded />);

    const card = await screen.findByRole("region", { name: "Crew summary" });
    expect(within(card).getByText("Needs you", { selector: ".crew-sum-pill" })).toBeVisible();
    await waitFor(() => {
      expect(within(card).getByText("Quiet for 5 min")).toBeVisible();
      expect(within(card).getByText("May be stuck · 15 min")).toBeVisible();
    });
    expect(card.querySelectorAll(".crew-sum-dot-amber")).toHaveLength(1);
  });

  it("summary-crew-empty: renders empty state when a crew thread has crew tool calls and no tasks yet", async () => {
    useThreadLogs.setState({
      logs: {
        "lead-thread-1": {
          ...emptyLog,
          items: [
            {
              kind: "tool",
              key: "tool-1",
              seq: 1,
              ts: "2026-12-06T10:00:00Z",
              runId: "r1",
              callId: "call-1",
              name: "crew_route",
              args: "{}",
              output: "",
              result: null,
              exitCode: null,
              done: true,
            },
          ],
        },
      },
    });
    stubCrewRoutes({ tasks: [] });

    render(<CrewSummaryCard thread={makeThread()} />);

    const card = await screen.findByRole("region", { name: "Crew summary" });
    expect(card).toHaveAttribute("data-state", "empty");
    expect(within(card).getByText("The crew has not started a task yet.")).toBeVisible();
    const openLink = within(card).getByRole("link", { name: "Open in Crew" });
    expect(openLink).toHaveAttribute("href", "#/crew/activity");
  });

  it("resets expanded state when switching to a different thread id", async () => {
    const user = userEvent.setup();
    stubCrewRoutes({ tasks: [makeTask()] });

    const { rerender } = render(<CrewSummaryCard thread={makeThread("lead-thread-1")} />);
    const card = await screen.findByRole("region", { name: "Crew summary" });
    await user.click(within(card).getByRole("button", { name: "Expand" }));
    expect(card).toHaveAttribute("data-expanded", "true");

    rerender(<CrewSummaryCard thread={makeThread("lead-thread-2")} />);
    const nextCard = await screen.findByRole("region", { name: "Crew summary" });
    expect(nextCard).toHaveAttribute("data-expanded", "false");
  });

  it("summary-crew-narrow: defines container query at 640px stacking worker state below the name", () => {
    const css = readFileSync(join(process.cwd(), "src/features/crew/thread/crewSummary.css"), "utf8");
    expect(css).toMatch(/@container\s*\(max-width:\s*640px\)/);
    expect(css).toMatch(/\.crew-sum-w\s*\{\s*grid-template-columns:\s*18px minmax\(0, 1fr\);/);
    expect(css).toMatch(/\.crew-sum-w-state\s*\{\s*grid-column:\s*2;/);
  });

  it("mounts at the top of a crew-run thread in ThreadView", async () => {
    const thread = makeThread("lead-thread-1");
    useWorkspace.setState({
      threads: { [thread.id]: thread },
      projects: {
        data: [{ id: "p-app", name: "app", path: "/repo/app", trusted: true, is_git: true, created_at: "2026-12-06T10:00:00Z", managed: false, scratch: false }],
        error: null,
        loading: false,
      },
    });
    useThreadLogs.setState({
      logs: {
        [thread.id]: {
          ...emptyLog,
          items: [
            {
              kind: "message",
              key: "m1",
              seq: 1,
              ts: "2026-12-06T10:00:00Z",
              runId: "r1",
              role: "user",
              text: "Fix the login redirect with a crew and prove it.",
              done: true,
            },
          ],
        },
      },
      streams: { [thread.id]: { status: "live", failure: null } },
    });
    stubCrewRoutes({ tasks: [makeTask()] });

    render(<ThreadView id={thread.id} />);

    expect(await screen.findByRole("region", { name: "Crew summary" })).toBeVisible();
  });
});
