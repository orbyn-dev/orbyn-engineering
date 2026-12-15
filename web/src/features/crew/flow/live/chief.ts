import { getCrewSettings, getProjectCrewProfile } from "../../home/crewChannelApi";

export const chiefUnavailable = "Chief of Staff is unavailable. Check your project’s Crew settings.";

/** Resolve the contact for a new chat, including when delegation is off. */
export async function readChief(projectId: string, signal?: AbortSignal) {
  const profile = await getProjectCrewProfile(projectId, signal);
  if (profile.project_id !== projectId) throw new Error(chiefUnavailable);
  if (profile.state === "unconfigured") return null;
  const mode = profile.default_thread_mode ?? (await getCrewSettings(signal)).default_thread_mode;
  const bot = profile.roster.find((entry) => entry.id.toLowerCase() === "chief" && entry.enabled);
  if (profile.state !== "ready" || !bot?.provider.trim()) throw new Error(chiefUnavailable);
  return {
    mode, engine: bot.provider,
    model: /^(default|antigravity-default)?$/i.test(bot.model.trim()) ? null : bot.model.trim(),
    effort: bot.effort === "default" ? null : bot.effort,
  };
}
