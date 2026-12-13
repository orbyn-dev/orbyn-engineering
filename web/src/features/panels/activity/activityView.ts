import { withoutRewound } from "../../../product/timeline/projection";
import { planSteps } from "../../../product/timeline/snapshots";
import { workDuration } from "../../../lib/format";
import { parseDroppedMetadata } from "../../../product/timeline/toolOutput";
import { baseName, callOutcome, parsed, paths, toolFailed, traceTool, type ToolAction } from "../../../product/timeline/toolTrace";
import type { PlanStep, ThreadLog, ToolItem } from "../../../product/timeline/types";

import type { ActivityRow } from "./activityRow";
import { planReceipts } from "./planReceipts";
import { skillEvidence } from "./skillEvidence";

export type { ActivityRow } from "./activityRow";

export type ActivityFilter = "all" | "commands" | "edits" | "failures";

const labels: Record<ToolAction, string> = {
  command: "Shell command", edit: "File edit", read: "File read", web: "Web search",
  "code-search": "Code search", browser: "Browser action", other: "Tool call",
};

function describe(name: string, tool?: ToolItem) {
  const args = tool?.args ?? "{}";
  const normalized = name.split(/__|\./).at(-1) ?? name;
  const trace = traceTool({ name: normalized, args });
  const action = normalized.toLowerCase() === "search" ? "code-search" : trace.action;
  const outcome = tool && callOutcome(tool);
  const failed = outcome === "failed";
  // Summaries identify the executable without copying flags, shell scripts or assignments.
  const executable = trace.command?.trim().match(/^([a-zA-Z][a-zA-Z0-9_.-]{0,39})(?:\s|$)/)?.[1];
  if (action === "command") {
    const title = failed ? "Shell command failed" : "Shell command";
    return { action, label: executable ? `${title} · ${executable}` : title };
  }
  const body = parsed(args);
  const file = paths(body)[0] ?? (typeof body.filePath === "string" ? body.filePath : undefined)
    ?? parseDroppedMetadata(tool?.result)?.files[0]?.path;
  const subject = file && !/[\r\n]/.test(file) ? baseName(file) : "";
  let label = labels[action];
  if (action === "edit" && failed) label = `Edit failed · ${subject || "file unknown"}`;
  else if (action === "edit" && outcome === "success" && subject) label = `Edited ${subject}`;
  else if (action === "read" && outcome === "success" && subject) label = `Read ${subject}`;
  else {
    if (failed) label += " failed";
    if (subject) label += ` · ${subject}`;
  }
  return { action, label };
}

/** Sequence identifies an attempt. A repeated engine id must never borrow another attempt's evidence. */
export function activityRows(log: Pick<ThreadLog, "items" | "events" | "timeline">, receiptThread?: string): ActivityRow[] {
  const events = withoutRewound(log.events);
  const loaded = receiptThread ? planReceipts(events, receiptThread) : [];
  const tools = new Map<number, ToolItem>();
  const runs = new Map<number, string | null>();
  const plans = new Map<number, PlanStep[]>();
  for (const item of log.items) if (item.kind === "tool") tools.set(item.seq, item);
  for (const { seq, event, run_id, ts } of events) {
    if (run_id && event.type === "CUSTOM" && event.name === "skill.loaded") {
      const skill = skillEvidence(event.value);
      if (skill) {
        const label = `Loaded · ${skill.id}`;
        const detail = skill.source === "Device" ? "Device" : `Library · ${skill.revision?.slice(0, 12) ?? "Revision unknown"}`;
        loaded.push({ entry: { seq, ts, label, detail, tone: "neutral" }, label, skill,
          runId: run_id, failed: false, action: null });
      }
    }
    runs.set(seq, run_id);
    if (event.type === "ACTIVITY_SNAPSHOT" && event.activityType === "plan") plans.set(seq, planSteps(event.content));
  }
  const rows: ActivityRow[] = log.timeline.map((entry) => {
    const candidate = tools.get(entry.seq);
    const tool = candidate && (!entry.call || entry.call === candidate.key) &&
      (!runs.has(entry.seq) || runs.get(entry.seq) === candidate.runId) ? candidate : undefined;
    const runId = runs.get(entry.seq) ?? tool?.runId ?? null;
    const failed = entry.tone === "error" || (!!tool && toolFailed(tool));
    const description = entry.label.startsWith("Tool: ")
      ? describe(tool?.name ?? entry.label.slice(6), tool)
      : { action: null, label: entry.label };
    return { entry, tool, runId, failed, steps: plans.get(entry.seq), ...description };
  });
  return loaded.length ? rows.concat(loaded).sort((a, b) => a.entry.seq - b.entry.seq) : rows;
}

export function filterActivity(rows: readonly ActivityRow[], filter: ActivityFilter, query = ""): ActivityRow[] {
  const needle = query.trim().toLowerCase();
  return rows.filter(({ action, failed, label, entry }) => {
    if (filter === "failures" && !failed) return false;
    if (filter === "commands" && action !== "command") return false;
    if (filter === "edits" && action !== "edit" && entry.label !== "Files changed") return false;
    return !needle || `${label} ${entry.detail ?? ""}`.toLowerCase().includes(needle);
  });
}

/** Gaps count toward the span. Never add overlapping durations or substitute the run length. */
export function summarizeActivity(rows: readonly ActivityRow[]) {
  let count = 0;
  let first = Infinity;
  let last = -Infinity;
  let stamped = 0;
  for (const { entry, action } of rows) {
    if (!action) continue;
    count += 1;
    const time = Date.parse(entry.ts);
    if (!Number.isFinite(time)) continue;
    stamped += 1;
    first = Math.min(first, time);
    last = Math.max(last, time);
  }
  return { count, span: stamped >= 2 && stamped === count ? workDuration(last - first) : null };
}
