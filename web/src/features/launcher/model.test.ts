// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { Approval, LimitsOverview, Project, RunState, Thread } from "../../api/types";
import {
  buildPopoverGroups,
  buildQuickLauncherModel,
  orderProjectsForLauncher,
  popoverAge,
  quickLauncherConflictText,
  quickLauncherShortcutText,
  DEFAULT_QUICK_LAUNCHER_SHORTCUT,
} from "./index";
import { extractPlanUsage, parsePlanUsageText } from "./model";

const NOW = new Date("2026-12-06T14:32:00Z").getTime();
const minutesAgo = (m: number) => new Date(NOW - m * 60_000).toISOString();
const daysAgo = (d: number) => new Date(NOW - d * 86_400_000).toISOString();

const project = (id: string, name: string): Project => ({
  id,
  name,
  path: `/repo/${name}`,
  trusted: true,
  is_git: true,
  created_at: "2026-11-01T00:00:00Z",
  managed: false,
  scratch: false,
});

const thread = (
  id: string,
  title: string,
  projectId: string,
  updatedAt: string,
  opts: {
    runState?: RunState;
    lastRunState?: RunState | null;
    archived?: boolean;
    relation?: string | null;
    limit?: boolean;
  } = {},
): Thread => ({
  id,
  project_id: projectId,
  title,
  engine: "codex",
  model: null,
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  active_run: opts.runState
    ? { id: `r-${id}`, thread_id: id, state: opts.runState, error: null, started_at: updatedAt, ended_at: null }
    : null,
  last_run_state: opts.lastRunState ?? null,
  created_at: updatedAt,
  updated_at: updatedAt,
  scratch: false,
  lifecycle: {
    pinned_at: null,
    archived_at: opts.archived ? updatedAt : null,
    settled_at: null,
    snoozed_until: null,
    unread: false,
    auto_settle: null,
    position: 0,
    parent_thread_id: null,
    relation: opts.relation ?? null,
    permission_mode: "supervised",
    ...(opts.limit ? { limit: { message: "Weekly cap", stopped_at: updatedAt, resets_at: null, resume_at: null } } : {}),
  },
});

const approval = (threadId: string): Approval => ({
  id: `app-${threadId}`,
  thread_id: threadId,
  run_id: `r-${threadId}`,
  kind: "command",
  summary: "Run test suite",
  detail: {},
  state: "pending",
  decided_by: null,
  decided_at: null,
  created_at: minutesAgo(2),
  via: null,
});

describe("Pass 514 shortcut formatting", () => {
  it("formats default shortcut as ⌘⇧K on macOS and Ctrl+Shift+K on Windows", () => {
    expect(quickLauncherShortcutText(DEFAULT_QUICK_LAUNCHER_SHORTCUT, "macos")).toBe("⌘⇧K");
    expect(quickLauncherShortcutText(DEFAULT_QUICK_LAUNCHER_SHORTCUT, "windows")).toBe("Ctrl+Shift+K");
    expect(quickLauncherConflictText(DEFAULT_QUICK_LAUNCHER_SHORTCUT, "macos")).toBe(
      "Global shortcut ⌘⇧K is held by another app — choose a new key in Settings.",
    );
    expect(quickLauncherConflictText(DEFAULT_QUICK_LAUNCHER_SHORTCUT, "windows")).toBe(
      "Global shortcut Ctrl+Shift+K is held by another app — choose a new key in Settings.",
    );
  });
});

describe("popoverAge & extractPlanUsage", () => {
  it("formats relative ages in minutes, hours, days, and now", () => {
    expect(popoverAge(new Date(NOW - 10_000).toISOString(), NOW)).toBe("now");
    expect(popoverAge(minutesAgo(2), NOW)).toBe("2 min");
    expect(popoverAge(minutesAgo(14), NOW)).toBe("14 min");
    expect(popoverAge(minutesAgo(65), NOW)).toBe("1 h");
    expect(popoverAge(daysAgo(2), NOW)).toBe("2 d");
  });

  it("formats weekly plan usage or Free / local engines fallback", () => {
    const withPlan: LimitsOverview = {
      pooled: [],
      unavailable: [],
      engines: [
        {
          engine: "codex",
          checked_at: minutesAgo(1),
          limits: {},
          plan: "Pro",
          windows: [
            { id: "primary", label: "5-hour window", used_percent: 12, window_minutes: 300, resets_at: null },
            { id: "secondary", label: "Weekly limit", used_percent: 38.4, window_minutes: 10080, resets_at: null },
          ],
        },
      ],
    };
    const unavailable = { text: "Plan usage unavailable", plan: null, usedPercent: null, resetsLabel: null, unavailable: true };
    expect(extractPlanUsage(withPlan).text).toBe("Pro · 38% of weekly limit");
    expect(extractPlanUsage({ pooled: [], engines: [], unavailable: [] }).text).toBe("Free / local engines");
    expect(extractPlanUsage({ pooled: [], engines: [], unavailable: [{ engine: "codex", reason: "offline" }] })).toEqual(unavailable);
    expect(extractPlanUsage(null)).toEqual(unavailable);
  });

  it("matches displayed duration and reset labels to the selected window (UX-492)", () => {
    const oneWindow = (win: LimitsOverview["engines"][number]["windows"][number], plan: string | null): LimitsOverview => ({
      pooled: [], unavailable: [],
      engines: [{ engine: "codex", checked_at: minutesAgo(1), limits: {}, plan, windows: [win] }],
    });
    const sameDayReset = new Date(NOW + 2 * 3_600_000).toISOString();
    const expectedTime = `${String(new Date(sameDayReset).getHours()).padStart(2, "0")}:${String(new Date(sameDayReset).getMinutes()).padStart(2, "0")}`;
    expect(extractPlanUsage(oneWindow({ id: "primary", label: "5 hours", used_percent: 42, window_minutes: 300, resets_at: sameDayReset }, "Pro"), NOW)).toEqual({
      text: "Pro · 42% of 5-hour limit", plan: "Pro", usedPercent: 42, resetsLabel: `Resets ${expectedTime}`,
    });
    expect(extractPlanUsage(oneWindow({ id: "custom", label: "Monthly credit", used_percent: 61, window_minutes: null, resets_at: null }, "Max"), NOW)).toEqual({
      text: "Max · 61% of monthly credit", plan: "Max", usedPercent: 61, resetsLabel: null,
    });
    expect(extractPlanUsage(oneWindow({ id: "session", label: "", used_percent: 25, window_minutes: null, kind: "session", resets_at: null }, null), NOW)).toEqual({
      text: "25% of session limit", plan: null, usedPercent: 25, resetsLabel: null,
    });
  });

  it("extracts structured plan usage, clamping, and reset labels", () => {
    const resetsAt = new Date(2026, 11, 10, 9, 5, 0).toISOString(); // Thu Dec 10 2026 09:05 local
    const overview = (usedPercent: number, plan: string | null = "Pro", reset: string | null = resetsAt): LimitsOverview => ({
      pooled: [],
      unavailable: [],
      engines: [
        {
          engine: "codex",
          checked_at: minutesAgo(1),
          limits: {},
          plan,
          windows: [
            { id: "primary", label: "5-hour window", used_percent: 12, window_minutes: 300, resets_at: null },
            { id: "secondary", label: "Weekly limit", used_percent: usedPercent, window_minutes: 10080, resets_at: reset },
          ],
        },
      ],
    });

    expect(extractPlanUsage(overview(38.4))).toEqual({
      text: "Pro · 38% of weekly limit",
      plan: "Pro",
      usedPercent: 38,
      resetsLabel: "Resets Thu 09:05",
    });
    expect(extractPlanUsage(overview(95, "Max", "not-a-date"))).toEqual({
      text: "Max · 95% of weekly limit",
      plan: "Max",
      usedPercent: 95,
      resetsLabel: null,
    });
    expect(extractPlanUsage(overview(112, null, null))).toEqual({
      text: "100% of weekly limit",
      plan: null,
      usedPercent: 100,
      resetsLabel: null,
    });
    expect(extractPlanUsage(null)).toEqual({
      text: "Plan usage unavailable",
      plan: null,
      usedPercent: null,
      resetsLabel: null,
      unavailable: true,
    });
  });

  it("parses plan usage override strings into structured PlanUsageView", () => {
    expect(parsePlanUsageText("Pro · 38% of weekly limit")).toEqual({
      text: "Pro · 38% of weekly limit",
      plan: "Pro",
      usedPercent: 38,
      resetsLabel: null,
    });
    expect(parsePlanUsageText("Pro · 42% of 5-hour limit")).toEqual({
      text: "Pro · 42% of 5-hour limit",
      plan: "Pro",
      usedPercent: 42,
      resetsLabel: null,
    });
    expect(parsePlanUsageText("95% of weekly limit")).toEqual({
      text: "95% of weekly limit",
      plan: null,
      usedPercent: 95,
      resetsLabel: null,
    });
    expect(parsePlanUsageText("Max · 120% of weekly limit")).toEqual({
      text: "Max · 120% of weekly limit",
      plan: "Max",
      usedPercent: 100,
      resetsLabel: null,
    });
    expect(parsePlanUsageText("Free / local engines")).toEqual({
      text: "Free / local engines",
      plan: null,
      usedPercent: null,
      resetsLabel: null,
    });
  });
});

describe("buildPopoverGroups", () => {
  it("orders Needs you, Running, and today's Finished capped at 3", () => {
    const projects = [project("p1", "orbyn-engineering"), project("p2", "orbyn-planner")];
    const threads = [
      thread("t-needs", "Project icon picker", "p1", minutesAgo(2), { runState: "awaiting_approval" }),
      thread("t-run-1", "Fix login redirect", "p1", minutesAgo(14), { runState: "running" }),
      thread("t-run-2", "Crew: usage report", "p2", minutesAgo(3), { runState: "running" }),
      thread("t-done-1", "Usage cost filters", "p1", minutesAgo(60), { lastRunState: "completed" }),
      thread("t-done-2", "Fix sidebar scroll", "p1", minutesAgo(70), { lastRunState: "completed" }),
      thread("t-done-3", "Add shortcut hint", "p2", minutesAgo(80), { lastRunState: "completed" }),
      thread("t-done-4", "Older today thread", "p2", minutesAgo(90), { lastRunState: "completed" }),
      thread("t-yesterday", "Yesterday work", "p1", daysAgo(1), { lastRunState: "completed" }),
      thread("t-archived", "Archived thread", "p1", minutesAgo(1), { runState: "running", archived: true }),
    ];

    const groups = buildPopoverGroups({
      threads,
      projects,
      approvals: [approval("t-needs")],
      now: NOW,
    });

    expect(groups.subtitle).toBe("2 running · 1 needs you");
    expect(groups.needsYou.map((item) => item.thread.id)).toEqual(["t-needs"]);
    expect(groups.needsYou[0]?.stateSummary).toBe("Waiting for approval");
    expect(groups.running.map((item) => item.thread.id)).toEqual(["t-run-2", "t-run-1"]);
    expect(groups.finished.map((item) => item.thread.id)).toEqual(["t-done-1", "t-done-2", "t-done-3"]);
  });

  it("pluralizes need you when multiple threads wait for the user", () => {
    const projects = [project("p1", "orbyn-engineering")];
    const threads = [
      thread("t-needs-1", "Approve tool", "p1", minutesAgo(2), { runState: "awaiting_approval" }),
      thread("t-needs-2", "Answer question", "p1", minutesAgo(4), { runState: "awaiting_approval" }),
      thread("t-run-1", "Fix login redirect", "p1", minutesAgo(6), { runState: "running" }),
    ];

    const groups = buildPopoverGroups({
      threads,
      projects,
      approvals: [approval("t-needs-1")],
      now: NOW,
    });

    expect(groups.subtitle).toBe("1 running · 2 need you");
    expect(groups.needsYou.map((item) => item.thread.id)).toEqual(["t-needs-1", "t-needs-2"]);
  });

  it("reports Nothing is running when no thread is active or waiting", () => {
    const groups = buildPopoverGroups({ threads: [], projects: [], now: NOW });
    expect(groups.subtitle).toBe("Nothing is running");
    expect(groups.needsYou).toEqual([]);
    expect(groups.running).toEqual([]);
    expect(groups.finished).toEqual([]);
  });
});

describe("buildQuickLauncherModel", () => {
  const projects = [project("p1", "orbyn-engineering"), project("p2", "orbyn-planner")];

  it("orders last used project first and filters threads by title and project name", () => {
    const threads = [
      thread("t1", "Fix login redirect", "p1", minutesAgo(14), { runState: "running" }),
      thread("t2", "Crew: usage report", "p2", minutesAgo(3), { runState: "running" }),
      thread("t3", "Project icon picker", "p1", minutesAgo(2), { runState: "awaiting_approval" }),
    ];

    expect(orderProjectsForLauncher(projects, threads, "p2").map((p) => p.id)).toEqual(["p2", "p1"]);

    const emptyQuery = buildQuickLauncherModel({
      query: "",
      projects,
      threads,
      approvals: [approval("t3")],
      draftProject: "p1",
      now: NOW,
    });
    expect(emptyQuery.groups.map((g) => g.label)).toEqual(["New", "Running", "Needs you"]);
    expect(emptyQuery.flatRows[0]).toMatchObject({ kind: "new", label: "New chat in orbyn-engineering" });

    const typed = buildQuickLauncherModel({
      query: "login",
      projects,
      threads,
      approvals: [approval("t3")],
      draftProject: "p1",
      now: NOW,
    });
    expect(typed.groups.map((g) => g.label)).toEqual(["Chats", "New"]);
    expect(typed.flatRows[0]).toMatchObject({ kind: "thread", thread: { id: "t1" } });
    expect(typed.flatRows[1]).toMatchObject({
      kind: "new",
      label: "New chat · “login” in orbyn-engineering",
      draft: "login",
      projectId: "p1",
    });

    const byProject = buildQuickLauncherModel({
      query: "planner",
      projects,
      threads,
      draftProject: "p1",
      now: NOW,
    });
    expect(byProject.groups[0]?.rows.map((row) => (row.kind === "thread" ? row.thread.id : ""))).toEqual(["t2"]);
  });
});
