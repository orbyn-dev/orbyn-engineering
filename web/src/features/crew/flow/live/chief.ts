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

/** Resolve draft Crew status and Chief defaults, allowing non-ready states for Solo mode. */
export async function readDraftCrewState(projectId: string, signal?: AbortSignal): Promise<DraftCrewState> {
  const profile = await getProjectCrewProfile(projectId, signal);
  if (profile.project_id !== projectId) throw new Error(chiefUnavailable);
  if (profile.state !== "ready") return { status: profile.state, chief: null };
  const bot = profile.roster.find((entry) => entry.id.toLowerCase() === "chief" && entry.enabled);
  if (!bot?.provider.trim()) throw new Error(chiefUnavailable);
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
      engine: bot.provider,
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
