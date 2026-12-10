import type { AutopilotWatch } from "../../../../generated/AutopilotWatch";
import type { CommitRow, CommitState, WatchData } from "./model";

const clock = (unix: number) => new Date(unix * 1000).toLocaleTimeString("en-US", { hour: "2-digit", minute: "2-digit", hour12: false });
const clockOf = (iso: string) => {
  const at = Date.parse(iso);
  return Number.isNaN(at) ? "" : clock(at / 1000);
};
const short = (sha: string) => sha.slice(0, 7);
const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/**
 * Watch on main as the screens draw it, from the service's read alone. The strip says what the watch knows: a break (with a bisect's
 * progress when one runs), a revert that made main healthy again, or that main is healthy. The list holds the merges since the last green
 * main, oldest first, with the state of each the bisect has found. Nothing is guessed: no failing-check text is shown, because the read
 * carries none.
 */
export function watchOf(watch: AutopilotWatch): WatchData {
  const bisect = watch.bisect ?? null;
  const broke = watch.rows.some((row) => row.watch === "broken") || watch.broken > 0;
  const revert = watch.recent.find((row) => row.kind === "reverted");
  const brokeAt = watch.recent.find((row) => row.kind === "main_broken");
  const ask = watch.rows.find((row) => row.needs_person?.trim());

  const checked = new Map((bisect?.checked ?? []).map((one) => [one.commit, one.passes]));
  const stateOf = (sha: string): CommitState => (bisect?.testing === sha ? "testing" : checked.has(sha) ? (checked.get(sha) ? "passes" : "fails") : "untested");
  const candidates: CommitRow[] = watch.rows
    .filter((row) => row.watch !== "green" && row.review_state !== "reverted")
    .sort((a, b) => a.merged_unix - b.merged_unix)
    .map((row) => ({ sha: short(row.merge_commit), title: row.task_id, merged: `Merged ${clock(row.merged_unix)}`, state: stateOf(row.merge_commit), ...(row.flaky ? { flaky: true } : {}) }));
  const flaky = watch.rows.some((row) => row.flaky);

  const strip: WatchData["strip"] = bisect
    ? {
        tone: "bad",
        text: `Bisecting: tested ${bisect.tested} of at most ${bisect.steps} steps.${bisect.after && bisect.before ? ` The cause is between ${short(bisect.after)} and ${short(bisect.before)}.` : ""}`,
        actions: [],
      }
    : broke
      ? {
          tone: "bad",
          heading: brokeAt ? `Main broke at ${clockOf(brokeAt.at)}.` : "Main is broken.",
          text: ask ? "Crew is not certain which merge caused it." : "Crew is finding the merge that caused it.",
          actions: [],
        }
      : revert
        ? {
            tone: "ok",
            heading: `Main is healthy again at ${clockOf(revert.at)}.`,
            text: revert.title ? `Crew reverted “${revert.title}” because the failing check fails with it and passes without it.` : "Crew reverted the merge that broke it.",
            actions: [],
          }
        : {
            tone: "ok",
            heading: "Main is healthy.",
            text: watch.unwatched > 0 ? `${plural(watch.unwatched, "merge is", "merges are")} not watched yet.` : "Every merge to main is watched.",
            actions: [],
          };

  return {
    health: strip.heading ?? strip.text,
    ...(flaky ? { flaky: true } : {}),
    strip,
    ...(ask && broke ? { ask: { heading: "Crew needs you to decide", text: ask.needs_person ?? "", actions: [] } } : {}),
    ...(broke || bisect ? { list: { heading: "Merges since the last green main", summary: `${plural(candidates.length, "candidate", "candidates")} · oldest at the top`, rows: candidates } } : {}),
  };
}
