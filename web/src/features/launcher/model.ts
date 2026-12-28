/**
 * Pure presentation models for the menu-bar popover and quick launcher (Pass 514).
 */
import type { Approval, LimitsOverview, Project, Thread } from "../../api/types";
import { runStateLabels } from "../../product/runs/stateLabels";

export type ThreadPopoverKind = "needs" | "running" | "finished";

export interface PopoverThreadItem {
  thread: Thread;
  kind: ThreadPopoverKind;
  projectName: string;
  stateSummary: string;
  age: string;
}

export interface PopoverGroups {
  needsYou: PopoverThreadItem[];
  running: PopoverThreadItem[];
  finished: PopoverThreadItem[];
  subtitle: string;
}

export type QuickLauncherRow =
  | {
      kind: "new";
      key: string;
      label: string;
      projectId: string | null;
      draft: string | null;
    }
  | {
      kind: "thread";
      key: string;
      thread: Thread;
      statusKind: ThreadPopoverKind | "idle";
      projectName: string;
      stateSummary: string;
      age: string;
    };

export interface QuickLauncherModel {
  groups: {
    id: "threads" | "new" | "running" | "needs";
    label: "Chats" | "New" | "Running" | "Needs you";
    rows: QuickLauncherRow[];
  }[];
  flatRows: QuickLauncherRow[];
  noActiveThreads: boolean;
}

/** Relative time matching Pass 514 (`2 min`, `14 min`, `1 h`, `2 d`). */
export function popoverAge(iso: string, now = Date.now()): string {
  const seconds = Math.max(0, (now - new Date(iso).getTime()) / 1000);
  if (Number.isNaN(seconds)) return "";
  if (seconds < 60) return "now";
  if (seconds < 3_600) return `${Math.floor(seconds / 60)} min`;
  if (seconds < 86_400) return `${Math.floor(seconds / 3_600)} h`;
  return `${Math.floor(seconds / 86_400)} d`;
}

export function isSameLocalDay(iso: string, now = Date.now()): boolean {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return false;
  const today = new Date(now);
  return (
    date.getFullYear() === today.getFullYear()
    && date.getMonth() === today.getMonth()
    && date.getDate() === today.getDate()
  );
}

export interface PlanUsageView {
  text: string;
  plan: string | null;
  usedPercent: number | null;
  resetsLabel: string | null;
  unavailable?: boolean;
}

const WEEKDAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"] as const;
const LOCAL_ENGINES_USAGE: PlanUsageView = {
  text: "Free / local engines",
  plan: null,
  usedPercent: null,
  resetsLabel: null,
};
export const PLAN_USAGE_UNAVAILABLE: PlanUsageView = {
  text: "Plan usage unavailable",
  plan: null,
  usedPercent: null,
  resetsLabel: null,
  unavailable: true,
};

function formatWindowLimitLabel(
  win: LimitsOverview["engines"][number]["windows"][number],
): string {
  const minutes = win.window_minutes === null || win.window_minutes === undefined ? null : Number(win.window_minutes);
  if (minutes !== null && Number.isFinite(minutes) && minutes > 0) {
    if (minutes === 10080) return "weekly limit";
    if (minutes === 43200 || minutes === 44640) return "monthly limit";
    if (minutes === 1440) return "daily limit";
    if (minutes >= 1440 && minutes % 1440 === 0) return `${minutes / 1440}-day limit`;
    if (minutes >= 60 && minutes % 60 === 0) return `${minutes / 60}-hour limit`;
    if (minutes < 60) return `${minutes}-minute limit`;
    return `${Math.floor(minutes / 60)}h ${minutes % 60}m limit`;
  }
  if (win.kind === "weekly") return "weekly limit";
  if (win.kind === "monthly") return "monthly limit";
  if (win.kind === "session") return "session limit";
  const trimmed = win.label.trim();
  if (!trimmed) return "plan limit";
  const hours = /^(\d+)\s+hours?$/i.exec(trimmed);
  if (hours) return `${hours[1]}-hour limit`;
  const days = /^(\d+)\s+days?$/i.exec(trimmed);
  if (days) return days[1] === "7" ? "weekly limit" : `${days[1]}-day limit`;
  if (/\bweek(?:ly)?\b/i.test(trimmed)) return "weekly limit";
  if (/\b(?:limit|window|quota|allowance|credits?)\s*$/i.test(trimmed)) return trimmed.toLowerCase();
  if (/\bmonth(?:ly)?\b/i.test(trimmed)) return "monthly limit";
  return `${trimmed.toLowerCase()} limit`;
}

function formatResetsLabel(
  resetsAt: string | null | undefined,
  windowMinutes?: number | bigint | null,
  now?: number,
): string | null {
  if (!resetsAt || !resetsAt.trim()) return null;
  const date = new Date(resetsAt);
  if (Number.isNaN(date.getTime())) return null;
  const hours = String(date.getHours()).padStart(2, "0");
  const minutes = String(date.getMinutes()).padStart(2, "0");
  const mins = windowMinutes === null || windowMinutes === undefined ? null : Number(windowMinutes);
  if (mins !== null && mins > 0 && mins < 1440 && now !== undefined && isSameLocalDay(resetsAt, now)) {
    return `Resets ${hours}:${minutes}`;
  }
  const weekday = WEEKDAYS[date.getDay()];
  return `Resets ${weekday} ${hours}:${minutes}`;
}

/** Extracts structured plan usage for the popover usage card and progress bar. */
export function extractPlanUsage(overview: LimitsOverview | null | undefined, now?: number): PlanUsageView {
  if (!overview) return PLAN_USAGE_UNAVAILABLE;
  for (const engine of overview.engines) {
    if (engine.windows.length === 0) continue;
    const selected =
      engine.windows.find((w) => w.window_minutes !== null && Number(w.window_minutes) === 10080)
      ?? engine.windows.find((w) => w.kind === "weekly" || w.label.toLowerCase().includes("week"))
      ?? engine.windows.find((w) => w.id === "secondary")
      ?? engine.windows[0];
    if (!selected) continue;
    const usedPercent = Math.min(100, Math.max(0, Math.round(selected.used_percent)));
    const plan = engine.plan ? engine.plan : null;
    const limitLabel = formatWindowLimitLabel(selected);
    return {
      text: plan ? `${plan} · ${usedPercent}% of ${limitLabel}` : `${usedPercent}% of ${limitLabel}`,
      plan,
      usedPercent,
      resetsLabel: formatResetsLabel(selected.resets_at, selected.window_minutes, now),
    };
  }
  return overview.unavailable.length > 0 ? PLAN_USAGE_UNAVAILABLE : LOCAL_ENGINES_USAGE;
}

/** Parses override usage strings (`"<plan> · <pct>% of <window>"` or `"<pct>% of <window>"`) into a PlanUsageView. */
export function parsePlanUsageText(text: string): PlanUsageView {
  const match = /^(?:(.+?)\s+·\s+)?(\d+)%\s+of\s+.+$/.exec(text.trim());
  if (!match) {
    return {
      text,
      plan: null,
      usedPercent: null,
      resetsLabel: null,
    };
  }
  const usedPercent = Math.min(100, Math.max(0, Number(match[2])));
  const plan = match[1]?.trim() || null;
  return {
    text,
    plan,
    usedPercent,
    resetsLabel: null,
  };
}

function resolveProjectName(thread: Thread, projectsById: ReadonlyMap<string, Project>): string {
  if (thread.scratch) return "No project";
  return projectsById.get(thread.project_id)?.name ?? "Unknown project";
}

function classifyOne(
  thread: Thread,
  projectsById: ReadonlyMap<string, Project>,
  approvalThreadIds: ReadonlySet<string>,
  terminalWaitingIds: ReadonlySet<string>,
  now: number,
): { kind: ThreadPopoverKind | "idle"; projectName: string; stateSummary: string; age: string } {
  const projectName = resolveProjectName(thread, projectsById);
  const age = popoverAge(thread.updated_at, now);
  const active = thread.active_run;

  if (terminalWaitingIds.has(thread.id) && active?.state !== "awaiting_approval") {
    return { kind: "needs", projectName, stateSummary: "Waiting in terminal", age };
  }
  if (active?.state === "awaiting_approval") {
    const stateSummary = approvalThreadIds.has(thread.id) ? "Waiting for approval" : "Waiting for answer";
    return { kind: "needs", projectName, stateSummary, age };
  }
  if (thread.lifecycle?.limit) {
    return { kind: "needs", projectName, stateSummary: "Limit reached", age };
  }
  if (active) {
    const stateSummary = active.state === "admitted" ? "Queued" : active.state === "starting" ? "Starting" : "Running";
    return { kind: "running", projectName, stateSummary, age };
  }
  if (thread.last_run_state) {
    return {
      kind: isSameLocalDay(thread.updated_at, now) ? "finished" : "idle",
      projectName,
      stateSummary: runStateLabels[thread.last_run_state],
      age,
    };
  }
  return { kind: "idle", projectName, stateSummary: "Idle", age };
}

/** Groups visible threads into Needs you, Running, and today's Finished (capped at 3). */
export function buildPopoverGroups(input: {
  threads: readonly Thread[];
  projects: readonly Project[];
  approvals?: readonly Approval[] | null;
  terminalWaitingIds?: ReadonlySet<string>;
  now?: number;
}): PopoverGroups {
  const now = input.now ?? Date.now();
  const projectsById = new Map(input.projects.map((project) => [project.id, project]));
  const approvalThreadIds = new Set((input.approvals ?? []).map((approval) => approval.thread_id));
  const terminalWaitingIds = input.terminalWaitingIds ?? new Set<string>();

  const needsYou: PopoverThreadItem[] = [];
  const running: PopoverThreadItem[] = [];
  const finishedAll: PopoverThreadItem[] = [];

  const sorted = [...input.threads]
    .filter((thread) => !thread.lifecycle?.archived_at && thread.lifecycle?.relation !== "side" && thread.lifecycle?.relation !== "side_chat")
    .sort((a, b) => b.updated_at.localeCompare(a.updated_at));

  for (const thread of sorted) {
    const info = classifyOne(thread, projectsById, approvalThreadIds, terminalWaitingIds, now);
    if (info.kind === "needs") {
      needsYou.push({ thread, kind: "needs", projectName: info.projectName, stateSummary: info.stateSummary, age: info.age });
    } else if (info.kind === "running") {
      running.push({ thread, kind: "running", projectName: info.projectName, stateSummary: info.stateSummary, age: info.age });
    } else if (info.kind === "finished") {
      finishedAll.push({ thread, kind: "finished", projectName: info.projectName, stateSummary: info.stateSummary, age: info.age });
    }
  }

  const finished = finishedAll.slice(0, 3);
  const parts: string[] = [];
  if (running.length > 0) parts.push(`${running.length} running`);
  if (needsYou.length > 0) parts.push(`${needsYou.length} ${needsYou.length === 1 ? "needs" : "need"} you`);
  const subtitle = parts.length > 0 ? parts.join(" · ") : "Nothing is running";

  return { needsYou, running, finished, subtitle };
}

/** Orders projects with the last used project first (`draftProject` then most recently active thread). */
export function orderProjectsForLauncher(
  projects: readonly Project[],
  threads: readonly Thread[],
  draftProject: string | null,
): Project[] {
  const latestByProject = new Map<string, string>();
  for (const thread of threads) {
    if (thread.lifecycle?.archived_at) continue;
    const prev = latestByProject.get(thread.project_id);
    if (!prev || thread.updated_at > prev) {
      latestByProject.set(thread.project_id, thread.updated_at);
    }
  }
  return [...projects].sort((a, b) => {
    if (a.id === draftProject && b.id !== draftProject) return -1;
    if (b.id === draftProject && a.id !== draftProject) return 1;
    const aAt = latestByProject.get(a.id) ?? "";
    const bAt = latestByProject.get(b.id) ?? "";
    if (aAt !== bAt) return bAt.localeCompare(aAt);
    return 0;
  });
}

/** Builds the single-column Quick Launcher rows for empty query or typed filtering (Pass 514). */
export function buildQuickLauncherModel(input: {
  query: string;
  projects: readonly Project[];
  threads: readonly Thread[];
  approvals?: readonly Approval[] | null;
  terminalWaitingIds?: ReadonlySet<string>;
  draftProject?: string | null;
  now?: number;
}): QuickLauncherModel {
  const now = input.now ?? Date.now();
  const orderedProjects = orderProjectsForLauncher(input.projects, input.threads, input.draftProject ?? null);
  const projectsById = new Map(input.projects.map((project) => [project.id, project]));
  const approvalThreadIds = new Set((input.approvals ?? []).map((approval) => approval.thread_id));
  const terminalWaitingIds = input.terminalWaitingIds ?? new Set<string>();
  const trimmed = input.query.trim();

  if (!trimmed) {
    const newRows: QuickLauncherRow[] = orderedProjects.length > 0
      ? orderedProjects.map((project) => ({
          kind: "new",
          key: `new:${project.id}`,
          label: `New chat in ${project.name}`,
          projectId: project.id,
          draft: null,
        }))
      : [{ kind: "new", key: "new:none", label: "New chat", projectId: null, draft: null }];

    const popover = buildPopoverGroups({
      threads: input.threads,
      projects: input.projects,
      approvals: input.approvals,
      terminalWaitingIds,
      now,
    });

    const runningRows: QuickLauncherRow[] = popover.running.map((item) => ({
      kind: "thread",
      key: `thread:${item.thread.id}`,
      thread: item.thread,
      statusKind: "running",
      projectName: item.projectName,
      stateSummary: item.stateSummary,
      age: item.age,
    }));

    const needsRows: QuickLauncherRow[] = popover.needsYou.map((item) => ({
      kind: "thread",
      key: `thread:${item.thread.id}`,
      thread: item.thread,
      statusKind: "needs",
      projectName: item.projectName,
      stateSummary: item.stateSummary,
      age: item.age,
    }));

    const groups: QuickLauncherModel["groups"] = [{ id: "new", label: "New", rows: newRows }];
    if (runningRows.length > 0) groups.push({ id: "running", label: "Running", rows: runningRows });
    if (needsRows.length > 0) groups.push({ id: "needs", label: "Needs you", rows: needsRows });

    return {
      groups,
      flatRows: groups.flatMap((group) => group.rows),
      noActiveThreads: runningRows.length === 0 && needsRows.length === 0,
    };
  }

  const words = trimmed.toLowerCase().split(/\s+/).filter(Boolean);
  const matching = [...input.threads]
    .filter((thread) => !thread.lifecycle?.archived_at && thread.lifecycle?.relation !== "side" && thread.lifecycle?.relation !== "side_chat")
    .map((thread) => {
      const info = classifyOne(thread, projectsById, approvalThreadIds, terminalWaitingIds, now);
      return { thread, info };
    })
    .filter(({ thread, info }) => {
      const haystack = `${thread.title} ${info.projectName}`.toLowerCase();
      return words.every((word) => haystack.includes(word));
    })
    .sort((a, b) => {
      const rank = (kind: string) => (kind === "needs" ? 0 : kind === "running" ? 1 : 2);
      return rank(a.info.kind) - rank(b.info.kind) || b.thread.updated_at.localeCompare(a.thread.updated_at);
    })
    .slice(0, 20);

  const threadRows: QuickLauncherRow[] = matching.map(({ thread, info }) => ({
    kind: "thread",
    key: `thread:${thread.id}`,
    thread,
    statusKind: info.kind,
    projectName: info.projectName,
    stateSummary: info.stateSummary,
    age: info.age,
  }));

  const primaryProject = orderedProjects[0] ?? null;
  const newRow: QuickLauncherRow = {
    kind: "new",
    key: `new:query:${primaryProject?.id ?? "none"}`,
    label: primaryProject ? `New chat · “${trimmed}” in ${primaryProject.name}` : `New chat · “${trimmed}”`,
    projectId: primaryProject?.id ?? null,
    draft: trimmed,
  };

  const groups: QuickLauncherModel["groups"] = [];
  if (threadRows.length > 0) groups.push({ id: "threads", label: "Chats", rows: threadRows });
  groups.push({ id: "new", label: "New", rows: [newRow] });

  return {
    groups,
    flatRows: groups.flatMap((group) => group.rows),
    noActiveThreads: false,
  };
}
