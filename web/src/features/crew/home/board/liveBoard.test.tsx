import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import type { ThreadChannelEvent } from "../../../../generated/ThreadChannelEvent";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import { goalRows } from "../goalRows";
import { LiveCrewBoard } from "./LiveCrewBoard";
import {
  applyLiveChannelEvent,
  applyLiveSessionSnapshot,
  projectGoalToBoardColumns,
  projectWorkerStrip,
} from "./liveBoardModel";

function makeGoal(overrides: Partial<CrewGoal> = {}): CrewGoal {
  return {
    id: "goal-4435",
    baseline_head: "a41c9e2f1234",
    baseline_branch: "main",
    checks: ["npm test"],
    origin: "https://github.com/orbyn/app",
    state: "active",
    created_at: "2026-12-21T03:00:00Z",
    updated_at: "2026-12-21T03:05:00Z",
    summary: null,
    plan: {
      objective: "Preserve explicit notification settings",
      acceptance: "Settings persist explicit false and tests pass",
      delivery: "pr",
      steps: [
        { id: "u1", title: "Audit reset path", kind: "check", depends_on: [] },
        { id: "u2", title: "Preserve explicit false", kind: "work", depends_on: [] },
        { id: "u3", title: "Verify settings form", kind: "work", depends_on: [] },
        { id: "u4", title: "Patch writer without check", kind: "work", depends_on: [] },
        { id: "u5", title: "Review settings diff", kind: "review", depends_on: ["u2"] },
        { id: "u6", title: "Update migration docs", kind: "work", depends_on: ["u5"] },
        { id: "u7", title: "Fixture schema check", kind: "check", depends_on: [] },
        { id: "u8", title: "Perf baseline check", kind: "check", depends_on: [] },
      ],
    },
    attempts: [
      {
        task_id: "t-u1",
        step_id: "u1",
        attempt_number: 1,
        bot_id: "bot-research",
        bot_name: "Researcher",
        reason: "Audited reset path for https://github.com/orbyn/app/issues/4435",
        state: "succeeded",
        queued_at: "2026-12-21T03:00:00Z",
        started_at: "2026-12-21T03:00:10Z",
        ended_at: "2026-12-21T03:01:15Z",
        evidence: "All 12 reset checks passed in https://github.com/orbyn/app/pull/4490",
        writer_head: "a41c9e2f1234",
      },
      {
        task_id: "t-u2",
        step_id: "u2",
        attempt_number: 1,
        bot_id: "bot-builder",
        bot_name: "Builder",
        reason: "Editing src/settings.ts",
        state: "running",
        queued_at: "2026-12-21T03:01:00Z",
        started_at: "2026-12-21T03:02:00Z",
        ended_at: null,
        evidence: null,
        writer_head: "b90d11a",
      },
      {
        task_id: "t-u3",
        step_id: "u3",
        attempt_number: 1,
        bot_id: "bot-tester",
        bot_name: "Tester",
        reason: "Running isolated browser check",
        state: "running",
        queued_at: "2026-12-21T03:01:30Z",
        started_at: "2026-12-21T03:03:00Z",
        ended_at: null,
        evidence: null,
      },
      {
        task_id: "t-u4",
        step_id: "u4",
        attempt_number: 1,
        bot_id: "bot-builder",
        bot_name: "Builder",
        reason: "Patched file; awaiting review",
        state: "succeeded",
        queued_at: "2026-12-21T03:00:30Z",
        started_at: "2026-12-21T03:00:40Z",
        ended_at: "2026-12-21T03:01:00Z",
        evidence: "Modified src/settings.ts",
      },
      {
        task_id: "t-u7",
        step_id: "u7",
        attempt_number: 1,
        bot_id: "bot-qa",
        bot_name: "QA",
        reason: "Schema fixture failed",
        state: "failed",
        queued_at: "2026-12-21T03:02:00Z",
        started_at: "2026-12-21T03:02:10Z",
        ended_at: "2026-12-21T03:02:42Z",
        evidence: "Failed check https://github.com/orbyn/app/actions/runs/998877",
      },
      {
        task_id: "t-u8",
        step_id: "u8",
        attempt_number: 1,
        bot_id: "bot-research",
        bot_name: "Researcher",
        reason: "Stream interrupted before receipt",
        state: "succeeded",
        queued_at: "2026-12-21T03:02:00Z",
        started_at: "2026-12-21T03:02:10Z",
        ended_at: "2026-12-21T03:02:30Z",
        evidence: "",
      },
    ],
    ...overrides,
  };
}

function makeBots(): DelegatedBotSummary[] {
  return [
    {
      thread_id: "t-1",
      bot_id: "bot-builder",
      bot_name: "Builder",
      role: "builder",
      face_shape: "circle",
      face_color: "#2563eb",
      state: "executing",
      status_label: "Editing",
      queue_depth: 0,
      owned_paths: ["src/settings.ts", "src/settings.test.ts"],
      last_summary: "Preserving explicit false",
      active_tool_calls: [{ id: "tc-1", kind: "run", label: "npm test", running: true }],
      started_at: "2026-12-21T03:02:00Z",
      workspace: {
        workspace_id: "ws-code-1",
        mode: "code",
        generation: 1,
        checkout: "wt/builder-1",
      },
    },
    {
      thread_id: "t-1",
      bot_id: "bot-tester",
      bot_name: "Tester",
      role: "tester",
      face_shape: "squircle",
      face_color: "#059669",
      state: "executing",
      status_label: "Testing browser",
      queue_depth: 0,
      owned_paths: ["tests/e2e/settings.spec.ts"],
      started_at: "2026-12-21T03:03:00Z",
      workspace: {
        workspace_id: "ws-browser-2",
        mode: "browser",
        generation: 2,
        preview_tab_id: "tab-4173",
      },
    },
  ];
}

describe("liveBoardModel", () => {
  it("projects 5 columns with strict 6-state evidence pills and never marks unverified work Verified", () => {
    const goal = makeGoal();
    const rows = goalRows(goal, false);
    const cols = projectGoalToBoardColumns(goal, rows, makeBots(), {
      nowMs: Date.parse("2026-12-21T03:04:14Z"),
    });

    expect(cols.map((c) => c.stage)).toEqual(["ready", "working", "checking", "needs_you", "done"]);
    expect(cols.map((c) => c.label)).toEqual(["Ready", "Working", "Checking", "Needs you", "Done"]);

    const byId = new Map(cols.flatMap((c) => c.cards).map((card) => [card.stepId, card]));
    // Check with recorded evidence -> Verified in Done
    expect(byId.get("u1")).toMatchObject({ stage: "done", evidenceState: "verified", evidenceLabel: "Verified" });
    // Active work steps -> Executing in Working
    expect(byId.get("u2")).toMatchObject({ stage: "working", evidenceState: "executing", elapsedLabel: "2m 14s" });
    expect(byId.get("u3")).toMatchObject({ stage: "working", evidenceState: "executing", workspaceLabel: "browser · gen 2" });
    // Unverified writer step ("complete") -> NEVER Verified; stays Waiting in Checking
    expect(byId.get("u4")).toMatchObject({ stage: "checking", evidenceState: "waiting", evidenceLabel: "Waiting" });
    // Review blocked on u2 -> Waiting in Checking with Blocked by chip
    expect(byId.get("u5")).toMatchObject({
      stage: "checking",
      evidenceState: "waiting",
      dependencyChip: "Blocked by Preserve explicit false",
    });
    // Missing evidence on succeeded check -> Unknown evidence (never Verified)
    expect(byId.get("u8")).toMatchObject({
      stage: "checking",
      evidenceState: "unknown",
      evidenceLabel: "Unknown evidence",
    });
    // Failed check -> Needs you
    expect(byId.get("u7")).toMatchObject({ stage: "needs_you", evidenceState: "failed", evidenceLabel: "Failed" });
    // Blocked work step -> Ready
    expect(byId.get("u6")).toMatchObject({
      stage: "ready",
      evidenceState: "waiting",
      dependencyChip: "Blocked by Review settings diff",
    });

    // Deep links extracted from real URLs (and goal.summary never leaks onto unrelated cards)
    expect(byId.get("u1")?.deepLinks).toEqual([
      { kind: "pr", label: "PR #4490", href: "https://github.com/orbyn/app/pull/4490" },
      { kind: "issue", label: "Issue #4435", href: "https://github.com/orbyn/app/issues/4435" },
    ]);
    expect(byId.get("u7")?.deepLinks).toEqual([
      { kind: "check", label: "Failed check", href: "https://github.com/orbyn/app/actions/runs/998877" },
    ]);
    const goalWithSummaryLink = makeGoal({ summary: "See https://github.com/orbyn/app/issues/9999" });
    const colsWithSummary = projectGoalToBoardColumns(goalWithSummaryLink, goalRows(goalWithSummaryLink, false), makeBots());
    const u2Card = colsWithSummary.flatMap((c) => c.cards).find((c) => c.stepId === "u2");
    expect(u2Card?.deepLinks).toEqual([]);
  });

  it("matches multi-step workers to their active task and never produces an inverted overlapWindow", () => {
    const goal = makeGoal();
    const bots = makeBots();
    // Builder owns both u2 (running, started 03:02:00) and u4 (succeeded, ended 03:01:00).
    // Even without active_task_id, matching must pick running u2 and never mix u2 start with u4 end.
    const workers = projectWorkerStrip(goal, goalRows(goal, false), bots);
    const builder = workers.find((w) => w.botId === "bot-builder");
    expect(builder?.stepId).toBe("u2");
    expect(builder?.overlapWindow).toMatch(/^Since /);

    // Inverted bot timestamps must return null instead of an inverted range
    const invertedBots: DelegatedBotSummary[] = [
      { ...bots[0]!, started_at: "2026-12-21T03:05:00Z", ended_at: "2026-12-21T03:01:00Z" },
    ];
    const invertedWorkers = projectWorkerStrip(goal, goalRows(goal, false), invertedBots);
    expect(invertedWorkers[0]?.overlapWindow).toBeNull();
  });

  it("derives worker strip strictly from real bot/lease/attempt fields without fabricating cursors or previews", () => {
    const goal = makeGoal();
    const workers = projectWorkerStrip(goal, goalRows(goal, false), makeBots());
    const builder = workers.find((w) => w.botId === "bot-builder");
    const tester = workers.find((w) => w.botId === "bot-tester");

    expect(builder).toMatchObject({
      mode: "code",
      workspaceId: "ws-code-1",
      generation: 1,
      checkout: "wt/builder-1",
      state: "executing",
      previewTabId: null,
    });
    expect(builder?.diffSummary).toContain("src/settings.ts");
    expect(builder?.terminalSnippet).toBe("run: npm test");

    expect(tester).toMatchObject({
      mode: "browser",
      workspaceId: "ws-browser-2",
      generation: 2,
      previewTabId: "tab-4173",
      diffSummary: null,
      terminalSnippet: null,
    });
  });

  it("rejects stale or out-of-order channel seq and session revision on reconnect", () => {
    const baseEvent: ThreadChannelEvent = {
      thread_id: "t-1",
      state: "dispatched",
      bots: [],
      timestamp: "2026-12-21T03:05:00Z",
      seq: 10,
    };
    const first = applyLiveChannelEvent(null, baseEvent);
    expect(first).toEqual({ accepted: true, nextSeq: 10, event: baseEvent });

    const staleDup = applyLiveChannelEvent(first.nextSeq, { ...baseEvent, seq: 10 });
    expect(staleDup).toEqual({ accepted: false, nextSeq: 10, event: null });

    const outOfOrder = applyLiveChannelEvent(first.nextSeq, { ...baseEvent, seq: 8 });
    expect(outOfOrder).toEqual({ accepted: false, nextSeq: 10, event: null });

    const newer = applyLiveChannelEvent(first.nextSeq, { ...baseEvent, seq: 11 });
    expect(newer.accepted).toBe(true);
    expect(newer.nextSeq).toBe(11);

    const snap5 = { revision: 5 } as ThreadSessionView;
    const s1 = applyLiveSessionSnapshot(null, snap5);
    expect(s1.accepted).toBe(true);
    expect(applyLiveSessionSnapshot(s1.nextRev, { revision: 4 } as ThreadSessionView)).toEqual({
      accepted: false,
      nextRev: 5,
      snapshot: null,
    });
    expect(applyLiveSessionSnapshot(s1.nextRev, { revision: 6 } as ThreadSessionView).nextRev).toBe(6);
  });
});

describe("LiveCrewBoard & WorkerStrip UI", () => {
  it("supports keyboard navigation across columns and cards, Enter to inspect, and Escape focus return", async () => {
    const user = userEvent.setup();
    const onSelectStep = vi.fn();
    render(
      <LiveCrewBoard
        goal={makeGoal()}
        threadId="t-1"
        bots={makeBots()}
        onSelectStep={onSelectStep}
        inspectorContent={<p>Inspector evidence details</p>}
      />,
    );

    const readyCard = document.querySelector<HTMLElement>('[data-task-id="u6"]')!;
    readyCard.focus();
    expect(readyCard).toHaveFocus();

    // ArrowRight moves to Working column first card (u2)
    await user.keyboard("{ArrowRight}");
    const workingCard1 = document.querySelector<HTMLElement>('[data-task-id="u2"]')!;
    expect(workingCard1).toHaveFocus();
    expect(onSelectStep).toHaveBeenCalledWith("u2");

    // ArrowDown moves to second card in Working column (u3)
    await user.keyboard("{ArrowDown}");
    const workingCard2 = document.querySelector<HTMLElement>('[data-task-id="u3"]')!;
    expect(workingCard2).toHaveFocus();

    // End jumps to last card (u1 in Done), Home jumps to first card (u6 in Ready)
    await user.keyboard("{End}");
    expect(document.querySelector<HTMLElement>('[data-task-id="u1"]')).toHaveFocus();
    await user.keyboard("{Home}");
    expect(readyCard).toHaveFocus();

    // Enter focuses #4412 inspector region; Escape returns focus to originating card
    await user.keyboard("{Enter}");
    const inspector = screen.getByRole("region", { name: "Task evidence" });
    expect(inspector).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(readyCard).toHaveFocus();
  });

  it("toggles Lead discussion with aria-expanded and sets aria-controls only when mounted", async () => {
    const user = userEvent.setup();
    render(
      <LiveCrewBoard
        goal={makeGoal()}
        threadId="t-1"
        bots={makeBots()}
        defaultLeadOpen={false}
      />,
    );

    const toggle = screen.getByRole("button", { name: /Show lead chat/i });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(toggle).not.toHaveAttribute("aria-controls");
    expect(screen.queryByRole("complementary", { name: "Lead discussion" })).toBeNull();

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const controlsId = toggle.getAttribute("aria-controls");
    expect(controlsId).toBeTruthy();
    const drawer = screen.getByRole("complementary", { name: "Lead discussion" });
    expect(drawer).toHaveAttribute("id", controlsId);

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(toggle).not.toHaveAttribute("aria-controls");
  });

  it("exposes a single Pause menu distinguishing Stop new work, Pause worker input, and Cancel run", async () => {
    const user = userEvent.setup();
    const onStopNewWork = vi.fn();
    const onPauseWorkerInput = vi.fn();
    const onCancelRun = vi.fn();

    render(
      <LiveCrewBoard
        goal={makeGoal()}
        threadId="t-1"
        bots={makeBots()}
        onStopNewWork={onStopNewWork}
        onPauseWorkerInput={onPauseWorkerInput}
        onCancelRun={onCancelRun}
      />,
    );

    const pauseBtn = screen.getByRole("button", { name: "Pause" });
    await user.click(pauseBtn);
    const menu = screen.getByRole("menu", { name: "Pause crew run" });
    const items = within(menu).getAllByRole("menuitem");
    expect(items).toHaveLength(3);
    // Opening focuses first enabled item; ArrowDown/ArrowUp/Home/End rove; Escape returns focus to trigger
    expect(items[0]).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(items[1]).toHaveFocus();
    await user.keyboard("{End}");
    expect(items[2]).toHaveFocus();
    await user.keyboard("{Home}");
    expect(items[0]).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Pause crew run" })).toBeNull();
    expect(pauseBtn).toHaveFocus();

    await user.click(pauseBtn);
    await user.click(screen.getByRole("menuitem", { name: /Stop new work/i }));
    expect(onStopNewWork).toHaveBeenCalledOnce();
    expect(pauseBtn).toHaveFocus();

    await user.click(pauseBtn);
    await user.click(screen.getByRole("menuitem", { name: /Stop worker \(pauses goal\)/i }));
    expect(onPauseWorkerInput).toHaveBeenCalledOnce();
    expect(pauseBtn).toHaveFocus();

    await user.click(pauseBtn);
    await user.click(screen.getByRole("menuitem", { name: /Cancel run/i }));
    expect(onCancelRun).toHaveBeenCalledOnce();
    expect(pauseBtn).toHaveFocus();
  });

  it("restricts keyboard navigation to visible columns when narrow stage filter is active", async () => {
    const user = userEvent.setup();
    render(<LiveCrewBoard goal={makeGoal()} threadId="t-1" bots={makeBots()} />);

    const workingFilter = screen.getByRole("button", { name: /^Working 2$/ });
    await user.click(workingFilter);

    const u2 = document.querySelector<HTMLElement>('[data-task-id="u2"]')!;
    const u3 = document.querySelector<HTMLElement>('[data-task-id="u3"]')!;
    expect(document.querySelector('[data-task-id="u6"]')).toBeNull();

    u2.focus();
    await user.keyboard("{End}");
    expect(u3).toHaveFocus();
    await user.keyboard("{Home}");
    expect(u2).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(u2).toHaveFocus();
  });

  it("renders WorkerStrip with Code vs Browser modes, zero cursor on Code worker, and 2-worker comparison with individual pause", async () => {
    const user = userEvent.setup();
    const onPauseWorkerInput = vi.fn();
    const onSelectWorker = vi.fn();

    render(
      <LiveCrewBoard
        goal={makeGoal()}
        threadId="t-1"
        bots={makeBots()}
        onPauseWorkerInput={onPauseWorkerInput}
        onSelectWorker={onSelectWorker}
      />,
    );

    const codeCard = document.querySelector<HTMLElement>('[data-worker-card="bot-builder"]')!;
    expect(codeCard).toHaveAttribute("data-worker-mode", "code");
    expect(within(codeCard).getByText("Code")).toBeInTheDocument();
    expect(within(codeCard).getByText("code · gen 1")).toBeInTheDocument();
    // Strict invariant: zero cursor element on Code workers
    expect(codeCard.querySelector("[data-action-marker]")).toBeNull();
    expect(codeCard.querySelector('[class*="cursor"]')).toBeNull();

    const browserCard = document.querySelector<HTMLElement>('[data-worker-card="bot-tester"]')!;
    expect(browserCard).toHaveAttribute("data-worker-mode", "browser");
    expect(within(browserCard).getByText("Browser")).toBeInTheDocument();
    expect(within(browserCard).getByText("browser · gen 2")).toBeInTheDocument();
    expect(browserCard.querySelector('[data-preview-tab-id="tab-4173"]')).not.toBeNull();

    // Clicking a worker selects it for the inspector
    await user.click(within(browserCard).getByRole("button", { name: /Tester/i }));
    expect(onSelectWorker).toHaveBeenCalledWith(expect.objectContaining({ botId: "bot-tester" }));

    // Pin 2 for comparison shows side-by-side comparison and allows pausing one worker only
    const compareBtn = screen.getByRole("button", { name: "Pin 2 for comparison" });
    await user.click(compareBtn);
    expect(compareBtn).toHaveAttribute("aria-pressed", "true");

    const comparison = screen.getByRole("region", { name: "Worker comparison" });
    expect(within(comparison).getByRole("button", { name: "src/settings.ts" })).toBeInTheDocument();
    expect(within(comparison).getByRole("button", { name: "src/settings.test.ts" })).toBeInTheDocument();
    expect(within(comparison).getByRole("button", { name: "tests/e2e/settings.spec.ts" })).toBeInTheDocument();

    await user.click(within(comparison).getByRole("button", { name: "Stop Builder" }));
    expect(onPauseWorkerInput).toHaveBeenCalledExactlyOnceWith("bot-builder");

    // Unpinning one of the two default workers removes it cleanly without re-pinning
    const unpinBuilder = within(codeCard).getByRole("button", { name: "Pinned for comparison" });
    await user.click(unpinBuilder);
    expect(within(codeCard).getByRole("button", { name: "Pin to compare" })).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByText(/1\/2 pinned/)).toBeInTheDocument();

    // Closing comparison returns focus to Pin 2 for comparison
    await user.click(screen.getByRole("button", { name: "Close comparison" }));
    expect(screen.getByRole("button", { name: "Pin 2 for comparison" })).toHaveFocus();
  });

  it("renders stale/disconnected, paused, empty states and freezes faces when stale", () => {
    const { rerender } = render(
      <LiveCrewBoard
        goal={makeGoal({ state: "paused" })}
        threadId="t-1"
        bots={makeBots()}
        stale
        lastUpdatedAt="2026-12-21T03:05:00Z"
      />,
    );

    expect(document.querySelector('[data-stale-indicator="static"]')).not.toBeNull();
    expect(document.querySelector('[data-stale-banner="true"]')).not.toBeNull();
    expect(document.querySelector('[data-paused-banner="true"]')).not.toBeNull();
    expect(screen.getByText("Preview paused while disconnected.")).toBeInTheDocument();
    // Every BotFace must be frozen (animated=false) when disconnected/stale
    const faces = Array.from(document.querySelectorAll(".bf-root"));
    expect(faces.length).toBeGreaterThan(0);
    for (const face of faces) {
      expect(face).toHaveAttribute("data-animated", "false");
    }

    // Empty state when no steps are planned
    rerender(
      <LiveCrewBoard
        goal={makeGoal({ plan: { objective: "Empty goal", acceptance: "None", delivery: "patch", steps: [] }, attempts: [] })}
        threadId="t-1"
        bots={[]}
      />,
    );
    expect(document.querySelector('[data-board-empty="true"]')).not.toBeNull();
  });

  it("renders deep links to Issues, PRs, and failed checks", () => {
    render(<LiveCrewBoard goal={makeGoal()} threadId="t-1" bots={makeBots()} />);
    expect(screen.getByRole("link", { name: "Issue #4435" })).toHaveAttribute(
      "href",
      "https://github.com/orbyn/app/issues/4435",
    );
    expect(screen.getByRole("link", { name: "PR #4490" })).toHaveAttribute(
      "href",
      "https://github.com/orbyn/app/pull/4490",
    );
    expect(screen.getByRole("link", { name: "Failed check" })).toHaveAttribute(
      "href",
      "https://github.com/orbyn/app/actions/runs/998877",
    );
  });

  it("freezes BotFace animations in LiveCrewBoard and WorkerStrip when document.hidden becomes true", () => {
    const origHidden = Object.getOwnPropertyDescriptor(document, "hidden");
    let hidden = false;
    Object.defineProperty(document, "hidden", {
      configurable: true,
      get: () => hidden,
    });
    try {
      render(<LiveCrewBoard goal={makeGoal()} threadId="t-1" bots={makeBots()} />);

      const boardAnimatedBefore = Array.from(document.querySelectorAll('.lcb-task .lcb-worker-id[data-face-animated="true"]'));
      const stripAnimatedBefore = Array.from(document.querySelectorAll('.lcb-worker-select[data-face-animated="true"]'));
      expect(boardAnimatedBefore.length).toBeGreaterThan(0);
      expect(stripAnimatedBefore.length).toBeGreaterThan(0);

      act(() => {
        hidden = true;
        document.dispatchEvent(new Event("visibilitychange"));
      });

      expect(document.querySelectorAll('[data-face-animated="true"]')).toHaveLength(0);
      const facesWhileHidden = Array.from(document.querySelectorAll(".bf-root"));
      expect(facesWhileHidden.length).toBeGreaterThan(0);
      for (const face of facesWhileHidden) {
        expect(face).toHaveAttribute("data-animated", "false");
      }

      act(() => {
        hidden = false;
        document.dispatchEvent(new Event("visibilitychange"));
      });

      expect(document.querySelectorAll('.lcb-task .lcb-worker-id[data-face-animated="true"]').length).toBe(
        boardAnimatedBefore.length,
      );
      expect(document.querySelectorAll('.lcb-worker-select[data-face-animated="true"]').length).toBe(
        stripAnimatedBefore.length,
      );
    } finally {
      if (origHidden) Object.defineProperty(document, "hidden", origHidden);
      else delete (document as { hidden?: boolean }).hidden;
    }
  });
});
