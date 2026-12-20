import { act, renderHook } from "@testing-library/react";
import { render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { CrewGoal } from "../../../../../generated/CrewGoal";
import type { CrewPolicyRead } from "../../../../../generated/CrewPolicyRead";
import type { SessionWorker } from "../../../../../generated/SessionWorker";
import type { CrewReturnBriefing } from "../../../../../generated/CrewReturnBriefing";
import { auditA11y } from "../../../../crew/shared/a11yAudit.test-support";
import { ActivityRunRows } from "../ActivityRunRows";
import { buildActivityRunRows, liveBotIdsFromItems, type ActivityRunInput } from "../activityRunRowsModel";
import { useActivityRunRows } from "../useActivityRunRows";
import { ReturnBriefingCard } from "../../../nextgen/ReturnBriefingCard";
import { clearLiveHumanStopsForTest, markLiveHumanStop } from "../../../shared/liveStop";
import { liveHumanStopOf } from "../../../../thread/crew/continuity/liveStop";

const mockRequest = vi.fn();
const mockBots = vi.fn();
vi.mock("../../../../../api/client", () => ({ request: (...args: unknown[]) => mockRequest(...args) }));
vi.mock("../../crewChannelApi", () => ({ getThreadBots: (...args: unknown[]) => mockBots(...args) }));
const emptyBots = { thread_id: "t-1", state: "idle", bots: [], goal: null, goal_status: null, policy: null };

const finite = (over: Partial<CrewPolicyRead> = {}): CrewPolicyRead => ({
  saved_policy: { mode: "finite", version: 1 }, effective_policy: { mode: "finite", version: 1 }, fallback: false, turn_budget: 20, chief_wake_ceiling: 4, ...over,
});
const fallback = (version = 2): CrewPolicyRead => finite({ saved_policy: { mode: "finite", version }, fallback: true });
const goal = (over: Partial<CrewGoal> = {}): CrewGoal => ({ state: "active", summary: null, ...over } as CrewGoal);
const worker = (over: Partial<SessionWorker> = {}): SessionWorker => ({ bot_id: "build", bot_name: "Builder", group: "running", status_label: "Working", queue_depth: 0, source: "channel", worker_thread_id: "w", turns_used: 24, ...over });
const input = (over: Partial<ActivityRunInput> = {}): ActivityRunInput => ({ threadId: "t-1", policy: finite(), goal: goal(), workers: [worker()], ...over });

describe("Order 5 S2 PR C run rows model", () => {
  it("maps a turn-budget pause with active-goal copy and no goal claim without an active goal", () => {
    const rows = buildActivityRunRows("p-app", [input({ workers: [worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20 })] })]);
    expect(rows[0]).toMatchObject({ kind: "turn-budget", title: "Builder paused at the turn limit", href: "#/threads/t-1" });
    expect(rows[0]!.meta).toBe("Paused · Stopped · turn budget · Finite · 20 turns · Goal stays Active · No automatic re-run");
    const noGoal = buildActivityRunRows("p-app", [input({ goal: null, workers: [worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20 })] })]);
    expect(noGoal[0]!.meta).not.toContain("Goal stays Active");
    const pausedFallback = buildActivityRunRows("p-app", [input({ policy: fallback(3), workers: [worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: fallback(3) })] })]);
    // A paused-at-budget fallback is not also "running as Finite fallback"; the paused row carries the fallback chip.
    expect(pausedFallback.map((row) => row.kind)).toEqual(["turn-budget"]);
    expect(pausedFallback[0]!.meta).toContain("Finite fallback · 20 turns");
    expect(pausedFallback[0]!.meta).not.toContain("running as Finite fallback");
    const runningFallback = buildActivityRunRows("p-app", [input({ policy: fallback(3), workers: [worker({ group: "running", status_label: "Working", policy: fallback(3) })] })]);
    expect(runningFallback.map((row) => row.kind)).toEqual(["fallback"]);
    expect(runningFallback[0]!.meta).toBe("Saved policy version 3 not supported · Saved policy kept");
  });

  it("maps stopped human, live and generic closures without inventing a cause", () => {
    const human = buildActivityRunRows("p-app", [input({ workers: [worker({ group: "waiting", status_label: "Stopped", stop_code: "stopped_by_you" })] })])[0]!;
    expect(human).toMatchObject({ kind: "stopped", title: "Builder stopped" });
    expect(human.meta).toBe("Stopped · Stopped by you · Stop ended the active run · recorded changes, checks and receipts kept");
    const live = buildActivityRunRows("p-app", [input({ workers: [worker({ group: "waiting", status_label: "Stopped", stop_code: "stopped" })], liveBotIds: ["build"] })])[0]!;
    expect(live.meta).toContain("Stopped · Stopped by you");
    const generic = buildActivityRunRows("p-app", [input({ workers: [worker({ group: "waiting", status_label: "Stopped", stop_code: "stopped" })] })])[0]!;
    expect(generic.meta).not.toContain("Stopped by you");
    expect(generic.meta).toContain("recorded changes, checks and receipts kept");
    const running = buildActivityRunRows("p-app", [input({ workers: [worker({ group: "running", status_label: "Working", stop_code: "turn_budget" })] })]);
    expect(running).toEqual([]);
  });

  it("renders Policy Unknown (never Finite) for an unreadable policy and keeps the paused row honest", () => {
    const rows = buildActivityRunRows("p-app", [input({ policy: null, goal: null, workers: [worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: null })] })]);
    expect(rows.map((row) => row.kind)).toEqual(["turn-budget"]);
    expect(rows[0]!.meta).toContain("Policy: Unknown");
    expect(rows[0]!.meta).not.toContain("Finite");
    expect(rows[0]!.meta).not.toContain("Unknown turns");
  });

  it("disambiguates rows from two threads with the task/thread title", () => {
    const rows = buildActivityRunRows("p-app", [
      input({ threadId: "t-1", threadTitle: "Tool calls, running", workers: [worker({ group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20 })] }),
      input({ threadId: "t-2", threadTitle: "Add approval timeout", workers: [worker({ bot_id: "build2", bot_name: "Builder", group: "waiting", status_label: "Stopped", stop_code: "stopped_by_you" })] }),
    ]);
    expect(rows[0]!.title).toBe("Builder paused at the turn limit");
    expect(rows[0]!.meta).toContain("Tool calls, running");
    expect(rows[1]!.meta).toContain("Add approval timeout");
    expect(rows[0]!.meta).not.toBe(rows[1]!.meta);
  });

  it("maps a live direct human stop (P0 stopped + liveBotIds) to the human row", () => {
    const live = buildActivityRunRows("p-app", [input({ workers: [worker({ group: "settled", status_label: "Stopped", stop_code: "stopped" })], liveBotIds: ["build"] })])[0]!;
    expect(live.meta).toContain("Stopped · Stopped by you · Stop ended the active run · recorded changes, checks and receipts kept");
    const stale = buildActivityRunRows("p-app", [input({ workers: [worker({ group: "settled", status_label: "Stopped", stop_code: "stopped" })], liveBotIds: [] })])[0]!;
    expect(stale.meta).not.toContain("Stopped by you");
  });

  it("keeps paused and stopped sibling workers visible on multi-worker threads", () => {
    const rows = buildActivityRunRows("p-app", [input({
      workers: [
        worker({ bot_id: "build", bot_name: "Builder", group: "running", status_label: "Working" }),
        worker({ bot_id: "qa", bot_name: "Tester", group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20 }),
        worker({ bot_id: "review", bot_name: "Reviewer", group: "settled", status_label: "Stopped", stop_code: "stopped" }),
        worker({ bot_id: "chief", bot_name: "Chief of Staff", group: "running", status_label: "Working" }),
      ],
    })]);
    expect(rows.map((row) => row.kind)).toEqual(["turn-budget", "stopped"]);
    expect(rows.find((row) => row.kind === "turn-budget")).toMatchObject({ title: "Tester paused at the turn limit", pill: "Paused" });
    expect(rows.find((row) => row.kind === "stopped")).toMatchObject({ title: "Reviewer stopped", pill: "Stopped" });
    expect(new Set(rows.map((row) => row.id)).size).toBe(rows.length);
    expect(rows.some((row) => row.title.includes("Chief"))).toBe(false);
  });

  it("emits one row per paused or stopped sibling and keeps fallback tied to a running worker", () => {
    const fallbackPolicy = fallback(3);
    const rows = buildActivityRunRows("p-app", [input({
      policy: fallbackPolicy,
      workers: [
        worker({ bot_id: "build", bot_name: "Builder", group: "running", status_label: "Working", policy: fallbackPolicy }),
        worker({ bot_id: "qa", bot_name: "Tester", group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: fallbackPolicy }),
        worker({ bot_id: "design", bot_name: "Designer", group: "settled", status_label: "Stopped", stop_code: "stopped" }),
      ],
      liveBotIds: ["design"],
    })]);
    expect(rows.map((row) => row.kind)).toEqual(["turn-budget", "fallback", "stopped"]);
    expect(rows[0]!.meta).toContain("Finite fallback · 20 turns");
    expect(rows[1]).toMatchObject({ title: "Builder running as Finite fallback" });
    expect(rows[2]!.meta).toContain("Stopped · Stopped by you");
    const pausedOnly = buildActivityRunRows("p-app", [input({
      policy: fallbackPolicy,
      workers: [worker({ bot_id: "qa", bot_name: "Tester", group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20, policy: fallbackPolicy })],
    })]);
    expect(pausedOnly.map((row) => row.kind)).toEqual(["turn-budget"]);
  });

  it("shares one live-stop store between PR A thread marks and Activity item mapping", () => {
    clearLiveHumanStopsForTest();
    markLiveHumanStop("t-1", "build");
    // The PR A thread module re-exports the shared store, so a ThreadView mark is visible here.
    expect(liveHumanStopOf("t-1", "build")).toBe(true);
    const items = [{ threadId: "t-1", title: "Tool calls, running", bots: [{ id: "build" }] }, { threadId: "t-2", title: "Other", bots: [{ id: "build" }] }];
    const liveIds = liveBotIdsFromItems(items, liveHumanStopOf);
    expect(liveIds).toEqual({ "t-1": ["build"] });
    const rows = buildActivityRunRows("p-app", [input({ threadTitle: "Tool calls, running", workers: [worker({ group: "settled", status_label: "Stopped", stop_code: "stopped" })], liveBotIds: liveIds["t-1"] })]);
    expect(rows[0]!.meta).toContain("Stopped · Stopped by you · Stop ended the active run");
    expect(rows[0]!.meta).toContain("Tool calls, running");
    // Clearing through the shared store is visible to the same readers (no second store).
    clearLiveHumanStopsForTest();
    expect(liveHumanStopOf("t-1", "build")).toBe(false);
    expect(liveBotIdsFromItems(items, liveHumanStopOf)).toEqual({});
  });


  it("uses the shared precise labels for closed worker stop codes and preserves worker bot roles", () => {
    for (const [code, label] of [
      ["repeated_failure", "Stopped · repeated failure"],
      ["unacknowledged_stall", "Stopped · unacknowledged stall"],
      ["write_outcome_unknown", "Stopped · write outcome unknown"],
      ["stalled", "Stopped · stalled"],
    ] as const) {
      const rows = buildActivityRunRows("p-app", [input({ workers: [worker({ role: "reviewer", group: "settled", status_label: "Stopped", stop_code: code })] })]);
      expect(rows).toHaveLength(1);
      expect(rows[0]!.kind).toBe("stopped");
      expect(rows[0]!.botRole).toBe("reviewer");
      expect(rows[0]!.pill).toBe(label);
      expect(rows[0]!.meta).toContain(label);
      expect(rows[0]!.meta).not.toContain("Stopped by you");
    }
  });

  it("maps goal pause/stop with free-text authoritative and closed code only when present", () => {
    const paused = buildActivityRunRows("p-app", [input({ workers: [], goal: goal({ state: "paused", summary: "A worker was stopped. Review its changes before resuming." }), goalStatus: { state: "paused", pause_code: "wake_ceiling_reached", stop_code: null } })])[0]!;
    expect(paused).toMatchObject({ kind: "goal-pause", title: "Goal paused", pill: "Paused" });
    expect(paused.meta).toBe("A worker was stopped. Review its changes before resuming. · Wake ceiling reached");
    expect(paused.href).toContain("#/crew/activity");
    const stopped = buildActivityRunRows("p-app", [input({ workers: [], goal: goal({ state: "stopped", summary: "Stopped by you." }), goalStatus: { state: "stopped", pause_code: null, stop_code: "stopped_by_you" } })])[0]!;
    expect(stopped).toMatchObject({ kind: "goal-stop", title: "Goal stopped" });
    const bare = buildActivityRunRows("p-app", [input({ workers: [], goal: goal({ state: "paused", summary: null }), goalStatus: { state: "paused", pause_code: null, stop_code: null } })]);
    expect(bare).toEqual([]);
  });

  it("dedupes threads and sorts turn-budget, fallback, stopped, goal", () => {
    const rows = buildActivityRunRows("p-app", [
      input({ threadId: "t-1", workers: [worker({ group: "waiting", status_label: "Stopped", stop_code: "stopped_by_you" })], goal: goal({ state: "paused", summary: "Review." }) }),
      input({ threadId: "t-1" }),
    ]);
    expect(rows.map((row) => row.kind)).toEqual(["stopped", "goal-pause"]);
    expect(new Set(rows.map((row) => row.id)).size).toBe(rows.length);
  });

  it("renders Activity run rows with actual worker BotFace roles, clean legend link and a11y", () => {
    const rows = buildActivityRunRows("p-app", [
      input({ threadId: "t-build", workers: [worker({ role: "builder", group: "waiting", status_label: "Paused", stop_code: "turn_budget", turns_used: 20 })] }),
      input({ threadId: "t-design", workers: [worker({ bot_id: "design", bot_name: "Designer", role: "designer", group: "settled", status_label: "Stopped", stop_code: "stopped" })] }),
      input({ threadId: "t-unknown", workers: [worker({ bot_id: "w-1", bot_name: "Helper", role: null, group: "settled", status_label: "Stopped", stop_code: "stopped" })] }),
      input({ threadId: "t-goal", workers: [], goal: goal({ state: "paused", summary: "Goal paused." }) }),
    ]);
    const { container } = render(<ActivityRunRows rows={rows} projectId="p-app" />);
    const list = screen.getByRole("list", { name: "Run state" });
    expect(within(list).getByText("Builder paused at the turn limit")).toBeVisible();
    expect(within(list).getAllByRole("link", { name: "Inspect" })[0]).toHaveAttribute("href", "#/threads/t-build");
    const faceRoles = Array.from(list.querySelectorAll(".bf-root")).map((el) => el.getAttribute("data-role"));
    expect(faceRoles).toEqual(["builder", "designer", "custom", "chief_of_staff"]);
    const legendLink = screen.getByRole("link", { name: "Stop label legend" });
    // Legend/link sit outside the role=list container (a11y tidy); rows stay listitems.
    expect(within(list).queryByRole("link", { name: "Stop label legend" })).toBeNull();
    expect(within(list).queryByText("Stop labels and goal pause reasons")).toBeNull();
    expect(legendLink).toHaveAttribute("href", expect.stringContaining("#/crew/activity"));
    const legend = document.getElementById("run-legend");
    expect(legend).not.toBeNull();
    expect(legend).not.toHaveAttribute("data-legend");
    expect(legend).toHaveTextContent("Stop labels and goal pause reasons");
    expect(legend).toHaveTextContent("Worker stop labels reflect the recorded cause when available.");
    expect(legend).toHaveTextContent("Goal pause reasons show the recorded pause summary when present. A recognized cause also shows its label (Wake ceiling reached, No progress after corrective turn, Invalid plan, Attempt budget exhausted, Stale wait, or Missing wake condition), and a stall pause shows its matching stop label.");
    expect(legend).toHaveTextContent("Worker paused at the turn limit; the goal stays Active unless paused or stopped separately; Continue resets the turn counter for an explicit new turn window; no silent re-run.");
    expect(legend).toHaveTextContent("Restart interrupted");
    expect(legend).toHaveTextContent("Worker was interrupted by an app restart and automatic resume is paused; a person must resume it.");
    expect(legend).toHaveTextContent("Failed");
    expect(legend).toHaveTextContent("Worker failed; recorded changes, checks and receipts are kept; no automatic retry or replacement.");
    expect(legend).not.toHaveTextContent(/Partial legend|E1|E2|design-ahead|SessionWorker|task_turns_used|turns_used \+ step_count|paused_for_owner|retry_exhausted/);
    legendLink.addEventListener("click", (event) => event.preventDefault());
    legendLink.click();
    expect(document.getElementById("run-legend")).toBe(legend);
    expect(auditA11y(container)).toEqual([]);
  });
});

const sampleBriefing: CrewReturnBriefing = {
  projectId: "p-app",
  verifiedOutcomes: [{ id: "l1", source: "ledger", title: "invoice-export unit suite", summary: "48/48 passing", severity: "info", updatedAt: "2026-12-14T06:00:00Z" }],
  unresolvedBlockers: [], decisionsNeedingAttention: [], pausedCheckpoints: [], discoveredRegressions: [], recommendedNextActions: [], routines: [], generatedAt: "2026-12-14T06:20:00Z",
} as CrewReturnBriefing;

describe("Order 5 S2 PR C Return Briefing run rows", () => {
  it("renders Run state separately from ledger and proof rows", () => {
    const rows = buildActivityRunRows("p-app", [input({ policy: fallback(2) })]);
    const { container } = render(<ReturnBriefingCard briefing={sampleBriefing} runRows={rows} />);
    const runState = screen.getByRole("group", { name: "Run state" });
    expect(within(runState).getByText("Builder running as Finite fallback")).toBeVisible();
    expect(within(runState).getByRole("link", { name: "Inspect" })).toHaveAttribute("href", "#/threads/t-1");
    expect(screen.getByRole("heading", { name: "Return Briefing" })).toBeVisible();
    expect(screen.getByText("Ledger outcomes")).toBeVisible();
    expect(within(screen.getByRole("group", { name: "Run state" })).queryByText("invoice-export unit suite")).toBeNull();
    expect(auditA11y(container)).toEqual([]);
  });
});

describe("Order 5 S2 PR C bounded run-row reads", () => {
  beforeEach(() => { mockRequest.mockReset(); mockBots.mockReset(); mockBots.mockResolvedValue(emptyBots); });
  it("reads at most four unique threads and skips failed reads", async () => {
    mockRequest.mockImplementation(async (_method: string, url: string) => {
      if (url.includes("t-2")) throw new Error("unavailable");
      return { thread_id: url.split("/")[5], policy: finite(), workers: [] };
    });
    const { result } = renderHook(() => useActivityRunRows("p-app", ["t-1", "t-2", "t-3", "t-4", "t-5", "t-1"], {}, {}, {}, true));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    expect(mockRequest).toHaveBeenCalledTimes(4);
    expect(mockBots).toHaveBeenCalledTimes(4);
    expect(mockBots.mock.calls.map((call) => String(call[0]))).toEqual(["t-1", "t-2", "t-3", "t-4"]);
    const urls = mockRequest.mock.calls.map((call) => String(call[1]));
    expect(urls.some((url) => url.includes("t-5"))).toBe(false);
    expect(result.current).toEqual([]);
  });
  it("passes titles and live bot ids into the row model", async () => {
    mockRequest.mockImplementation(async () => ({ thread_id: "t-1", policy: finite(), workers: [worker({ group: "settled", status_label: "Stopped", stop_code: "stopped" })] }));
    const { result } = renderHook(() => useActivityRunRows("p-app", ["t-1"], { "t-1": "Login flow" }, { "t-1": ["build"] }, {}, true));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    expect(result.current).toHaveLength(1);
    expect(result.current[0]!.meta).toContain("Stopped · Stopped by you");
    expect(result.current[0]!.meta).toContain("Login flow");
  });

  it("maps paused goal closed codes from the bounded bots read (goal_status) + free-text", async () => {
    mockRequest.mockResolvedValue({ thread_id: "t-1", policy: finite(), workers: [] });
    const codes = [
      ["wake_ceiling_reached", "Wake ceiling reached"],
      ["no_progress_after_corrective_turn", "No progress after corrective turn"],
      ["invalid_plan", "Invalid plan"],
      ["attempt_budget_exhausted", "Attempt budget exhausted"],
      ["stale_wait", "Stale wait"],
      ["missing_wake_condition", "Missing wake condition"],
    ] as const;
    for (const [pauseCode, label] of codes) {
      mockBots.mockResolvedValue({ ...emptyBots, goal: goal({ state: "paused", summary: "Goal paused summary." }), goal_status: { state: "paused", pause_code: pauseCode, stop_code: null } });
      const { result, unmount } = renderHook(() => useActivityRunRows("p-app", ["t-1"], { "t-1": "Login flow" }, {}, {}, true));
      await act(async () => { await Promise.resolve(); await Promise.resolve(); });
      const row = result.current.find((one) => one.kind === "goal-pause");
      expect(row, pauseCode).toBeDefined();
      expect(row!.meta).toContain(label);
      expect(row!.meta).toContain("Goal paused summary.");
      expect(row!.meta).toContain("Login flow");
      unmount();
    }
  });

  it("maps a goal stopped_by_you closed code to human copy and a bare stopped code to generic copy", async () => {
    mockRequest.mockResolvedValue({ thread_id: "t-1", policy: finite(), workers: [] });
    mockBots.mockResolvedValue({ ...emptyBots, goal: goal({ state: "stopped", summary: null }), goal_status: { state: "stopped", pause_code: null, stop_code: "stopped_by_you" } });
    const human = renderHook(() => useActivityRunRows("p-app", ["t-1"], {}, {}, {}, true));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    const humanRow = human.result.current.find((one) => one.kind === "goal-stop");
    expect(humanRow).toBeDefined();
    expect(humanRow!.meta).toContain("Stopped · Stopped by you");
    expect(humanRow!.tone).toBe("warn");
    human.unmount();
    mockBots.mockResolvedValue({ ...emptyBots, goal: goal({ state: "stopped", summary: null }), goal_status: { state: "stopped", pause_code: null, stop_code: "stopped" } });
    const generic = renderHook(() => useActivityRunRows("p-app", ["t-1"], {}, {}, {}, true));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    const genericRow = generic.result.current.find((one) => one.kind === "goal-stop");
    expect(genericRow).toBeDefined();
    expect(genericRow!.meta).not.toContain("Stopped by you");
    expect(genericRow!.tone).toBe("muted");
  });

  it("falls back to session-only when the bots read fails (no invented goal rows or crash)", async () => {
    mockRequest.mockResolvedValue({ thread_id: "t-1", policy: finite(), workers: [] });
    mockBots.mockRejectedValue(new Error("bots unavailable"));
    const { result } = renderHook(() => useActivityRunRows("p-app", ["t-1"], {}, { "t-1": ["build"] }, { "t-1": goal({ state: "paused", summary: null }) }, true));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    // goal: paused with no summary and no goal_status -> no invented row; read still resolves.
    expect(result.current).toEqual([]);
  });

  it("uses the bots policy fallback when the session policy is absent, and keeps no-goal_status behavior", async () => {
    mockRequest.mockResolvedValue({ thread_id: "t-1", policy: null, workers: [worker({ group: "running", status_label: "Working", policy: fallback(3) })] });
    mockBots.mockResolvedValue({ ...emptyBots, policy: fallback(3) });
    const withBots = renderHook(() => useActivityRunRows("p-app", ["t-1"], {}, {}, {}, true));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    expect(withBots.result.current.map((row) => row.kind)).toEqual(["fallback"]);
    withBots.unmount();
    // No goal_status and a free-text-only paused goal: prior behavior (no invented closed label / no row without summary).
    mockRequest.mockResolvedValue({ thread_id: "t-1", policy: finite(), workers: [] });
    mockBots.mockResolvedValue({ ...emptyBots, goal: goal({ state: "paused", summary: null }) });
    const noStatus = renderHook(() => useActivityRunRows("p-app", ["t-1"], {}, {}, {}, true));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); });
    expect(noStatus.result.current).toEqual([]);
  });

  it("reads nothing when disabled or there are no thread ids", async () => {
    renderHook(() => useActivityRunRows("p-app", ["t-1"], {}, {}, {}, false));
    renderHook(() => useActivityRunRows("p-app", [], {}, {}, {}, true));
    await act(async () => { await Promise.resolve(); });
    expect(mockRequest).not.toHaveBeenCalled();
  });
});
