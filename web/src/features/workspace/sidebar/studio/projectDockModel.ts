import type { Project, Thread } from "../../../../api/types";
import {
  deriveProjectIdentity,
  type ProjectIconColor,
} from "../../../../product/projects/projectIdentity";
import {
  resolveConfiguredFaceStyle,
  resolveEffectiveRoles,
  type BotFaceStyle,
  type BotRole,
  type BotState,
  type CrewGlobalDefaults,
  type ProjectCrewProfile,
} from "../../../crew";
import {
  deriveChiefState,
  isCrewSubagentThread,
  isNestedSubagentThread,
  type DelegatedBotSummary,
} from "../threadBots";

export interface ProjectDockBadge {
  readonly kind: "warn" | "bad";
  readonly text: string;
}

export interface ProjectDockSummary {
  readonly project: Project;
  readonly monogram: string;
  readonly color: ProjectIconColor;
  readonly runningCount: number;
  readonly approvalCount: number;
  readonly failedCount: number;
  readonly activeCount: number;
  readonly isLive: boolean;
  readonly badge: ProjectDockBadge | null;
  readonly statusLabel: string;
}

export interface CrossProjectAttention {
  readonly approvals: number;
  readonly failed: number;
  readonly targetProjectId: string | null;
  readonly targetProjectName: string | null;
  readonly targetThreadId: string | null;
  readonly copy: string;
  readonly jumpLabel: string;
  readonly ariaLabel: string;
}

export interface ProjectCrewMember {
  readonly id: string;
  readonly role: BotRole;
  readonly label: string;
  readonly state: BotState;
  readonly faceStyle: BotFaceStyle;
  readonly isChief: boolean;
}

export interface ProjectCrewStripModel {
  readonly members: readonly ProjectCrewMember[];
  readonly activeCount: number;
}

export interface ThreadCrewClusterModel {
  readonly avatars: readonly DelegatedBotSummary[];
  readonly statusText: string;
  readonly tone: "live" | "warn" | "bad" | "muted";
  readonly groupLabel: string;
}

const STATE_PRIORITY: readonly BotState[] = [
  "waiting",
  "failed",
  "working",
  "compacting",
  "thinking",
  "idle",
];

const SHORT_ROLE_LABELS: Record<BotRole, string> = {
  chief_of_staff: "Chief",
  builder: "Builder",
  reviewer: "Reviewer",
  qa: "QA",
  researcher: "Research",
  designer: "Designer",
  custom: "Agent",
};

function toCanonicalRole(raw: string): BotRole {
  const key = raw.trim().toLowerCase();
  if (key === "chief" || key === "chief_of_staff") return "chief_of_staff";
  if (key === "build" || key === "builder") return "builder";
  if (key === "review" || key === "reviewer") return "reviewer";
  if (key === "qa" || key === "tester") return "qa";
  if (key === "research" || key === "researcher") return "researcher";
  if (key === "design" || key === "designer") return "designer";
  return "custom";
}

function higherPriorityState(current: BotState, incoming: BotState): BotState {
  const curIdx = STATE_PRIORITY.indexOf(current);
  const nextIdx = STATE_PRIORITY.indexOf(incoming);
  if (nextIdx < 0) return current;
  if (curIdx < 0 || nextIdx < curIdx) return incoming;
  return current;
}

function dockMonogram(name: string): string {
  const words = name
    .normalize("NFKC")
    .trim()
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);
  if (words.length === 0) return "PR";
  if (words.length === 1) return [...words[0]!].slice(0, 2).join("").toUpperCase();
  const first = [...words[0]!][0] ?? "";
  const second = [...words[1]!][0] ?? "";
  return (first + second).toUpperCase();
}

export function projectTileIdentity(project: Project): {
  monogram: string;
  color: ProjectIconColor;
} {
  const derived = deriveProjectIdentity(project.name);
  const defaultMonogram = dockMonogram(project.name);
  const icon = project.project_icon;
  if (!icon || icon.kind === "emoji") {
    return { monogram: defaultMonogram, color: derived.color };
  }
  const monogram =
    icon.kind === "monogram" && icon.text.trim()
      ? [...icon.text.trim().toUpperCase()].slice(0, 2).join("")
      : defaultMonogram;
  return {
    monogram,
    color: icon.color ?? derived.color,
  };
}

function plural(count: number, singular: string, pluralWord = `${singular}s`): string {
  return `${count} ${count === 1 ? singular : pluralWord}`;
}

export function summarizeProjectsForDock(
  projects: readonly Project[],
  threads: readonly Thread[],
  waitingTerminals: ReadonlySet<string>,
  botsByThread: ReadonlyMap<string, readonly DelegatedBotSummary[]>,
): readonly ProjectDockSummary[] {
  const knownIds = new Set(threads.map((thread) => thread.id));
  const counts = new Map<
    string,
    { running: number; approvals: number; failed: number; active: number }
  >();
  for (const project of projects) {
    counts.set(project.id, { running: 0, approvals: 0, failed: 0, active: 0 });
  }

  for (const thread of threads) {
    const bucket = counts.get(thread.project_id);
    if (!bucket) continue;
    const life = thread.lifecycle;
    if (
      life?.archived_at ||
      life?.settled_at ||
      life?.relation === "side" ||
      isNestedSubagentThread(thread, knownIds) ||
      isCrewSubagentThread(thread)
    ) {
      continue;
    }
    if (!life?.snoozed_until) bucket.active += 1;

    const bots = botsByThread.get(thread.id) ?? [];
    const activeState = thread.active_run?.state ?? null;
    const botWaiting = bots.some((bot) => bot.state === "waiting");
    const botFailed = bots.some((bot) => bot.state === "failed");
    const botRunning = bots.some(
      (bot) =>
        bot.state === "working" ||
        bot.state === "thinking" ||
        bot.state === "compacting",
    );

    const needsApproval =
      activeState === "awaiting_approval" ||
      waitingTerminals.has(thread.id) ||
      botWaiting;
    const isRunning =
      (activeState !== null && activeState !== "awaiting_approval") ||
      botRunning;
    const isFailed =
      !isRunning && (thread.last_run_state === "failed" || botFailed);

    if (needsApproval) bucket.approvals += 1;
    if (isRunning) bucket.running += 1;
    if (isFailed) bucket.failed += 1;
  }

  return projects.map((project) => {
    const identity = projectTileIdentity(project);
    const entry = counts.get(project.id) ?? {
      running: 0,
      approvals: 0,
      failed: 0,
      active: 0,
    };
    const isLive = entry.running > 0;
    const badge: ProjectDockBadge | null =
      entry.approvals > 0
        ? {
            kind: "warn",
            text: entry.approvals > 9 ? "9+" : String(entry.approvals),
          }
        : entry.failed > 0
          ? { kind: "bad", text: "!" }
          : null;

    const parts: string[] = [];
    if (entry.approvals > 0) parts.push(`${plural(entry.approvals, "approval")} waiting`);
    if (entry.failed > 0) parts.push(`${plural(entry.failed, "failed check")}`);
    if (isLive) parts.push("active run");

    return {
      project,
      monogram: identity.monogram,
      color: identity.color,
      runningCount: entry.running,
      approvalCount: entry.approvals,
      failedCount: entry.failed,
      activeCount: entry.active,
      isLive,
      badge,
      statusLabel: parts.join(", "),
    };
  });
}

export function summarizeCrossProjectAttention(
  focusedProjectId: string | null,
  summaries: readonly ProjectDockSummary[],
  threads: readonly Thread[] = [],
  waitingTerminals: ReadonlySet<string> = new Set(),
  botsByThread: ReadonlyMap<string, readonly DelegatedBotSummary[]> = new Map(),
): CrossProjectAttention | null {
  if (!focusedProjectId) return null;
  const others = summaries.filter(
    (entry) =>
      entry.project.id !== focusedProjectId &&
      (entry.approvalCount > 0 || entry.failedCount > 0),
  );
  if (others.length === 0) return null;

  const approvals = others.reduce((sum, entry) => sum + entry.approvalCount, 0);
  const failed = others.reduce((sum, entry) => sum + entry.failedCount, 0);
  const parts: string[] = [];
  if (approvals > 0) parts.push(plural(approvals, "approval"));
  if (failed > 0) parts.push(`${failed} failed`);
  const summaryText = parts.join(" · ");

  const firstAttentionThread = (projectId: string | null): string | null => {
    const knownIds = new Set(threads.map((t) => t.id));
    let failedCandidate: string | null = null;
    for (const thread of threads) {
      if (projectId ? thread.project_id !== projectId : thread.project_id === focusedProjectId) continue;
      const life = thread.lifecycle;
      if (
        life?.archived_at ||
        life?.settled_at ||
        life?.relation === "side" ||
        isNestedSubagentThread(thread, knownIds) ||
        isCrewSubagentThread(thread)
      ) {
        continue;
      }
      const bots = botsByThread.get(thread.id) ?? [];
      const waiting =
        thread.active_run?.state === "awaiting_approval" ||
        waitingTerminals.has(thread.id) ||
        bots.some((bot) => bot.state === "waiting");
      if (waiting) return thread.id;
      const running =
        (thread.active_run !== null && thread.active_run.state !== "awaiting_approval") ||
        bots.some((bot) => bot.state === "working" || bot.state === "thinking" || bot.state === "compacting");
      if (!running && !failedCandidate && (thread.last_run_state === "failed" || bots.some((bot) => bot.state === "failed"))) {
        failedCandidate = thread.id;
      }
    }
    return failedCandidate;
  };

  if (others.length === 1) {
    const only = others[0]!;
    return {
      approvals,
      failed,
      targetProjectId: only.project.id,
      targetProjectName: only.project.name,
      targetThreadId: firstAttentionThread(only.project.id),
      copy: `${only.project.name} · ${summaryText}`,
      jumpLabel: "Open →",
      ariaLabel: `${only.project.name}: ${summaryText}. Switch to ${only.project.name}`,
    };
  }

  return {
    approvals,
    failed,
    targetProjectId: null,
    targetProjectName: null,
    targetThreadId: firstAttentionThread(null),
    copy: summaryText,
    jumpLabel: "Inbox →",
    ariaLabel: `${summaryText} in other projects. Open all projects`,
  };
}

export function deriveProjectCrewStrip(params: {
  focusedProjectId: string | null;
  crewPreview: boolean;
  threads: readonly Thread[];
  botsByThread: ReadonlyMap<string, readonly DelegatedBotSummary[]>;
  unconfiguredProjects: ReadonlySet<string>;
  globalProfile: CrewGlobalDefaults;
  projectProfile: ProjectCrewProfile | undefined;
}): ProjectCrewStripModel | null {
  const {
    focusedProjectId,
    crewPreview,
    threads,
    botsByThread,
    unconfiguredProjects,
    globalProfile,
    projectProfile,
  } = params;
  if (!focusedProjectId) return null;

  const effectiveMode =
    projectProfile?.defaultThreadMode ?? globalProfile.defaultThreadMode;
  if (effectiveMode === "solo") return null;

  const projectThreads = threads.filter(
    (thread) =>
      thread.project_id === focusedProjectId &&
      !thread.lifecycle?.archived_at &&
      !thread.lifecycle?.settled_at &&
      thread.lifecycle?.relation !== "side" &&
      thread.lifecycle?.relation !== "subagent",
  );

  const projectBots: DelegatedBotSummary[] = [];
  for (const thread of projectThreads) {
    const list = botsByThread.get(thread.id);
    if (list?.length) projectBots.push(...list);
  }

  if (!crewPreview && projectBots.length === 0) return null;
  if (unconfiguredProjects.has(focusedProjectId) && projectBots.length === 0) {
    return null;
  }

  const effectiveRoles = resolveEffectiveRoles(globalProfile, projectProfile);
  const enabledRoles = effectiveRoles.filter((role) => role.enabled);
  const nonChiefCount = enabledRoles.filter(
    (role) => toCanonicalRole(role.role) !== "chief_of_staff",
  ).length;
  if (nonChiefCount === 0 && projectBots.length === 0) return null;

  const stateByRole = new Map<BotRole, BotState>();
  let chiefState: BotState = "idle";
  for (const thread of projectThreads) {
    const bots = botsByThread.get(thread.id) ?? [];
    chiefState = higherPriorityState(chiefState, deriveChiefState(thread, bots));
    for (const bot of bots) {
      const prev = stateByRole.get(bot.role) ?? "idle";
      stateByRole.set(bot.role, higherPriorityState(prev, bot.state));
    }
  }
  stateByRole.set("chief_of_staff", chiefState);

  const picked: ProjectCrewMember[] = [];
  const seenRoles = new Set<BotRole>();
  const orderedRoles = [...enabledRoles].sort((a, b) => {
    const aChief = toCanonicalRole(a.role) === "chief_of_staff" ? 0 : 1;
    const bChief = toCanonicalRole(b.role) === "chief_of_staff" ? 0 : 1;
    return aChief - bChief;
  });

  for (const entry of orderedRoles) {
    if (picked.length >= 4) break;
    const canonical = toCanonicalRole(entry.role);
    if (seenRoles.has(canonical)) continue;
    seenRoles.add(canonical);
    const label =
      canonical === "chief_of_staff"
        ? "Chief"
        : SHORT_ROLE_LABELS[canonical] ?? entry.name;
    picked.push({
      id: entry.id,
      role: canonical,
      label,
      state: stateByRole.get(canonical) ?? "idle",
      faceStyle: resolveConfiguredFaceStyle(
        globalProfile,
        projectProfile,
        canonical,
        entry.id,
      ),
      isChief: canonical === "chief_of_staff",
    });
  }

  if (picked.length < 2) return null;

  const activeCount = picked.filter(
    (member) => member.state !== "idle",
  ).length;
  return { members: picked, activeCount };
}

export function summarizeThreadCrewCluster(
  bots: readonly DelegatedBotSummary[],
): ThreadCrewClusterModel | null {
  if (bots.length === 0) return null;
  const live = [...bots]
    .filter((bot) => bot.state !== "idle")
    .sort((a, b) => {
      const ai = STATE_PRIORITY.indexOf(a.state);
      const bi = STATE_PRIORITY.indexOf(b.state);
      return (ai < 0 ? 99 : ai) - (bi < 0 ? 99 : bi);
    });
  if (live.length === 0) return null;

  const lead = live[0]!;
  const avatars = live.slice(0, 3);
  const shortName = SHORT_ROLE_LABELS[lead.role] ?? lead.name;
  let statusText: string;
  let tone: "live" | "warn" | "bad" | "muted";
  if (lead.state === "waiting") {
    statusText = `${shortName} waiting`;
    tone = "warn";
  } else if (lead.state === "failed") {
    statusText = `${shortName} failed`;
    tone = "bad";
  } else if (lead.state === "thinking") {
    statusText = `${shortName} ${lead.statusLabel.toLowerCase() === "queued" ? "queued" : "thinking"}`;
    tone = "live";
  } else {
    statusText = `${shortName} ${lead.statusLabel.toLowerCase() || "working"}`;
    tone = "live";
  }

  const names = avatars.map((bot) => SHORT_ROLE_LABELS[bot.role] ?? bot.name).join(", ");
  return {
    avatars,
    statusText,
    tone,
    groupLabel: `Active crew: ${names}`,
  };
}
