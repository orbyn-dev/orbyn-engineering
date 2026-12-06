import type { TimelineEntry } from "../../../product/timeline/types";
import { traceTool } from "../../../product/timeline/toolTrace";
import { workDuration } from "../../../lib/format";

export type ActivityFilter = "all" | "commands" | "edits";

const TOOL = /^Tool: /;

const isCall = (entry: TimelineEntry) => TOOL.test(entry.label);
const action = (entry: TimelineEntry) => traceTool({ name: entry.label.replace(TOOL, ""), args: "{}" }).action;

/** All, or only the tool calls that ran a command or changed files. */
export function filterActivity(entries: readonly TimelineEntry[], filter: ActivityFilter): TimelineEntry[] {
  if (filter === "all") return [...entries];
  const wanted = filter === "commands" ? "command" : "edit";
  return entries.filter((entry) => (isCall(entry) ? action(entry) === wanted : filter === "edits" && entry.label === "Files changed"));
}

/** The calls made and the time from the first to the last; the time needs two stamped calls. */
export function summarizeActivity(entries: readonly TimelineEntry[]): string | null {
  let count = 0;
  let stamped = 0;
  let min = Infinity;
  let max = -Infinity;
  for (const entry of entries) {
    if (!isCall(entry)) continue;
    count += 1;
    const time = Date.parse(entry.ts);
    if (!Number.isNaN(time)) {
      stamped += 1;
      if (time < min) min = time;
      if (time > max) max = time;
    }
  }
  if (count === 0) return null;
  const label = `${count} ${count === 1 ? "call" : "calls"}`;
  return stamped >= 2 ? `${label} · ${workDuration(max - min)}` : label;
}
