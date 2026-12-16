import type { StatusPillTone } from "../../../ui/native";
import type { BotRole, BotState } from "../bot-faces";
import { toCanonicalBotRole } from "../home/botRole";
import type { CrewRoleConfig } from "../home/crewProfileStore";
import {
  presenceTaskLine,
  type LiveTeamSession,
  type TeamPresenceByRole,
  type TeamSnapshot,
} from "../home/useCrewTeamPresence";

export interface ResolvedCrewRoleCard {
  role: CrewRoleConfig;
  canonical: BotRole;
  state: BotState;
  pillLabel: string;
  tone: StatusPillTone;
  taskLine: string;
  sessions: readonly LiveTeamSession[];
  unavailable: boolean;
}

export function botStatusTone(
  state: BotState,
  label: string,
  unavailable: boolean,
): StatusPillTone {
  const lower = label.toLowerCase();
  if (lower.includes("refresh")) return "working";
  // Pass 619: a lost connection is not a failed bot. Disconnected is failed; Offline and Status
  // unavailable are waiting (unknown but recoverable), and Refreshing is working.
  if (lower.includes("disconnect") || lower.includes("can’t reach") || lower.includes("can't reach")) return "failed";
  if (lower.includes("offline") || lower.includes("unavailable")) return "waiting";
  if (unavailable) return "waiting";
  if (state === "failed" || lower.includes("fail") || lower.includes("error")) return "failed";
  if (
    state === "waiting" ||
    lower.includes("wait") ||
    lower.includes("approval") ||
    lower.includes("paused")
  ) {
    return "waiting";
  }
  if (
    state === "working" ||
    state === "thinking" ||
    state === "compacting" ||
    lower.includes("running") ||
    lower.includes("building") ||
    lower.includes("planning") ||
    lower.includes("reviewing") ||
    lower.includes("reading")
  ) {
    return "working";
  }
  if (lower.includes("done") || lower.includes("completed")) {
    return "done";
  }
  return "idle";
}

export function resolveCrewRoleCard(
  role: CrewRoleConfig,
  team: TeamSnapshot,
  presence: TeamPresenceByRole = team.presence,
): ResolvedCrewRoleCard {
  const canonical = toCanonicalBotRole(role.role);
  const live = presence[canonical];
  const hasLive = Boolean(live && live.sessions.length > 0);
  const sessions = hasLive ? live!.sessions : [];
  const unavailable =
    sessions.length === 0 && Boolean(team.connection || team.unavailable || team.pending);
  const baseState: BotState = hasLive ? live!.state : "idle";
  const state: BotState = unavailable ? "idle" : baseState;
  const pillLabel =
    team.connection === "offline"
      ? "Offline"
      : team.connection === "service-down"
        ? "Disconnected"
        : team.connection === "refreshing" || team.pending
          ? "Refreshing…"
          : unavailable
            ? "Status unavailable"
            : hasLive
              ? live!.label
              : "Idle";
  const taskLine =
    team.connection || !hasLive
      ? role.responsibility
      : presenceTaskLine(sessions, role.responsibility);

  return {
    role,
    canonical,
    state,
    pillLabel,
    tone: botStatusTone(state, pillLabel, unavailable),
    taskLine,
    sessions,
    unavailable,
  };
}

export function isActiveBotState(state: BotState): boolean {
  return state === "working" || state === "thinking" || state === "compacting";
}

export function shortRoleOwnerLabel(canonical: BotRole, fallbackName: string): string {
  switch (canonical) {
    case "chief_of_staff":
      return "Chief";
    case "builder":
      return "Builder";
    case "reviewer":
      return "Reviewer";
    case "researcher":
      return "Researcher";
    case "designer":
      return "Designer";
    case "qa":
      return "QA";
    default:
      return fallbackName;
  }
}

export function standbyPlanStepLabel(canonical: BotRole, responsibility: string): string {
  switch (canonical) {
    case "chief_of_staff":
      return "Plan scope and delegate tasks";
    case "builder":
      return "Implement scoped changes in worktree";
    case "reviewer":
      return "Verify diff, checks, and regressions";
    case "researcher":
      return "Gather codebase context and references";
    default:
      return responsibility;
  }
}
