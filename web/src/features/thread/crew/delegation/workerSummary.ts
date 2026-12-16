import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { botFaceStateOf, isDelegatedBotLive } from "../botMapping";

function category(bot: DelegatedBotSummary) {
  const state = botFaceStateOf(bot);
  if (state === "waiting" || state === "failed") return state;
  if (bot.state === "queued") return "queued";
  if (isDelegatedBotLive(bot)) return "working";
  const label = bot.status_label.trim();
  if (/^(cancelled|canceled|stopped)\b/i.test(label)) return "stopped";
  if (/^(done|complete|completed|finished)\b/i.test(label)) return "finished";
  return "inactive";
}

/** One current snapshot per worker. Dormant or retired alone says nothing about success. */
export function workerSummary(bots: readonly DelegatedBotSummary[]) {
  const latest = new Map<string, DelegatedBotSummary>();
  for (const bot of bots) {
    if (bot.bot_id.trim().toLowerCase() !== "chief") latest.set(bot.bot_id, bot);
  }
  const workers = [...latest.values()];
  const counts = { working: 0, waiting: 0, queued: 0, failed: 0, stopped: 0, finished: 0, inactive: 0 };
  for (const bot of workers) counts[category(bot)]++;
  const working = workers.find((bot) => category(bot) === "working");
  const waiting = workers.find((bot) => category(bot) === "waiting");
  const primary = working ?? waiting ?? workers.find((bot) => category(bot) === "failed") ?? workers[0];
  const label = Object.entries(counts)
    .filter(([, count]) => count > 0)
    .map(([kind, count]) => kind === "waiting" ? count + (count === 1 ? " needs you" : " need you") : count + " " + kind)
    .join(" · ");
  return { workers, primary, waiting, label, live: counts.working + counts.waiting + counts.queued };
}
