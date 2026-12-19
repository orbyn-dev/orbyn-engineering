import { getBotSelection, getCrewSettings, getProjectCrewProfile } from "../../home/crewChannelApi";
import type { CrewThreadMode, ProjectSetupStatus } from "../../home/crewProfileTypes";

export const chiefUnavailable = "Chief of Staff is unavailable. Check your project’s Crew settings.";

export type DraftChief = {
  mode: CrewThreadMode;
  engine: string;
  model: string | null;
  effort: string | null;
  options: Record<string, string>;
};

export type DraftCrewState = {
  status: ProjectSetupStatus;
  chief: DraftChief | null;
};

const VALID_PROFILE_STATES: ReadonlySet<ProjectSetupStatus> = new Set([
  "unconfigured",
  "probing",
  "proposed",
  "ready",
  "stale",
]);

type RosterEntry = {
  id: string;
  enabled: boolean;
  provider: string;
  model: string;
  effort: string;
};

/** A malformed ready roster is an invalid profile, never a missing-Chief Solo roster. */
function parseRosterEntry(value: unknown): RosterEntry | null {
  if (typeof value !== "object" || value === null) return null;
  const entry = value as Record<string, unknown>;
  if (typeof entry.id !== "string" || !entry.id.trim()) return null;
  if (typeof entry.enabled !== "boolean") return null;
  if (typeof entry.provider !== "string") return null;
  if (typeof entry.model !== "string") return null;
  if (typeof entry.effort !== "string") return null;
  if (entry.enabled && !entry.provider.trim()) return null;
  return {
    id: entry.id,
    enabled: entry.enabled,
    provider: entry.provider,
    model: entry.model,
    effort: entry.effort,
  };
}

/** Resolve draft Crew status and Chief defaults, allowing non-ready and specialist-only states for Solo mode. */
export async function readDraftCrewState(projectId: string, signal?: AbortSignal): Promise<DraftCrewState> {
  const profile = await getProjectCrewProfile(projectId, signal);
  if (
    !profile
    || typeof profile !== "object"
    || profile.project_id !== projectId
    || !VALID_PROFILE_STATES.has(profile.state)
  ) {
    throw new Error(chiefUnavailable);
  }
  if (profile.state !== "ready") return { status: profile.state, chief: null };
  if (!Array.isArray(profile.roster)) throw new Error(chiefUnavailable);
  const roster: RosterEntry[] = [];
  for (const raw of profile.roster) {
    const entry = parseRosterEntry(raw);
    if (!entry) throw new Error(chiefUnavailable);
    roster.push(entry);
  }
  const bot = roster.find((entry) => entry.id.toLowerCase() === "chief");
  if (!bot) {
    if (!roster.some((entry) => entry.enabled)) throw new Error(chiefUnavailable);
    return { status: "ready", chief: null };
  }
  if (!bot.enabled || !bot.provider.trim()) throw new Error(chiefUnavailable);
  const [mode, selectionView] = await Promise.all([
    profile.default_thread_mode
      ? Promise.resolve(profile.default_thread_mode)
      : getCrewSettings(signal).then((settings) => settings.default_thread_mode),
    getBotSelection(projectId, bot.id, signal).catch(() => null),
  ]);
  const resolved = selectionView?.resolved;
  if (resolved?.provider?.trim()) {
    return {
      status: "ready",
      chief: {
        mode,
        engine: resolved.provider.trim(),
        model: resolved.model?.trim() ? resolved.model.trim() : null,
        effort: !resolved.ambiguous && resolved.effort?.trim() ? resolved.effort.trim() : null,
        options: { ...(resolved.options ?? {}) },
      },
    };
  }
  return {
    status: "ready",
    chief: {
      mode,
      engine: bot.provider.trim(),
      model: /^(default|antigravity-default)?$/i.test(bot.model.trim()) ? null : bot.model.trim(),
      effort: bot.effort === "default" ? null : bot.effort,
      options: {},
    },
  };
}

/** Resolve the contact for a new chat, including when delegation is off. */
export async function readChief(projectId: string, signal?: AbortSignal) {
  const { status, chief } = await readDraftCrewState(projectId, signal);
  if (status === "unconfigured") return null;
  if (!chief) throw new Error(chiefUnavailable);
  return chief;
}
