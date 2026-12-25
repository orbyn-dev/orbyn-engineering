import { pluralWord } from "../../lib/format";
import type { ReasoningItem, ToolItem } from "./types";

/** What a tool call did, in the words the timeline uses for it. */
export type ToolAction = "command" | "edit" | "read" | "web" | "code-search" | "browser" | "other";

export interface ToolTrace {
  action: ToolAction;
  /** A verb-object sentence, or the command itself. */
  label: string;
  /** The command to show above its output. */
  command: string | null;
}

const READ = /^(read|view|cat|open|image_view|notebookread)/i;
const EDIT = /^(edit|multiedit|write|notebookedit|apply_patch|file_change)/i;
const CODE_SEARCH = /^(grep|glob|ls|find|search_files|search$)/i;
const WEB = /^(web_?search|web_?fetch)/i;
const BROWSER = /(^|[._])(browser|preview)/i;
const COMMAND = /^(command|bash|shell|exec|powershell)/i;

export const parsed = (args: string): Record<string, unknown> => {
  try {
    const value: unknown = JSON.parse(args);
    return value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
  } catch {
    // Arguments still streaming.
    return {};
  }
};

const firstText = (body: Record<string, unknown>, ...keys: string[]): string | null => {
  for (const key of keys) {
    const value = body[key];
    if (typeof value === "string" && value.trim()) return value.trim();
  }
  return null;
};

export const paths = (body: Record<string, unknown>): string[] => {
  const list = body.paths;
  if (Array.isArray(list)) return list.filter((entry): entry is string => typeof entry === "string");
  const one = firstText(body, "file_path", "path", "notebook_path");
  return one ? [one] : [];
};

export const baseName = (path: string) => path.split(/[\\/]/).pop() || path;

/** Reads what a call did from its name and arguments; engines name tools differently. */
export function traceTool(item: Pick<ToolItem, "name" | "args">): ToolTrace {
  const body = parsed(item.args);
  const name = item.name;
  const files = paths(body);
  const named = files.length === 1 ? baseName(files[0] ?? "") : `${files.length} files`;
  if (COMMAND.test(name)) {
    const command = firstText(body, "command", "cmd");
    return { action: "command", label: command ?? "Ran a command", command };
  }
  if (EDIT.test(name)) return { action: "edit", label: files.length ? `Changed ${named}` : "Changed files", command: null };
  if (READ.test(name)) return { action: "read", label: files.length ? `Read ${named}` : "Read a file", command: null };
  if (CODE_SEARCH.test(name)) {
    const query = firstText(body, "pattern", "query", "path");
    return { action: "code-search", label: query ? `Searched code for ${query}` : "Searched code", command: null };
  }
  if (WEB.test(name)) {
    const query = firstText(body, "query", "url");
    return { action: "web", label: query ? `Searched the web for ${query}` : "Searched the web", command: null };
  }
  if (BROWSER.test(name)) {
    const target = firstText(body, "url");
    return { action: "browser", label: target ? `Used browser on ${target}` : "Used browser", command: null };
  }
  const subject = firstText(body, "title", "name", "path", "query");
  return { action: "other", label: subject ? `${name} ${subject}` : name, command: null };
}

/** Commands, edits and other changes lead; a summary names at most two kinds of work. */
const PRIORITY: Record<ToolAction, number> = {
  command: 0,
  edit: 0,
  read: 1,
  web: 1,
  "code-search": 1,
  browser: 1,
  other: 2,
};

/** Count full recorded paths, never basenames or an assumed file per call. */
export function readSummary(reads: readonly ToolItem[]): string {
  const files = new Set<string>();
  const operations = `${reads.length} read ${pluralWord(reads.length, "operation", "operations")}`;
  for (const read of reads) {
    const body = parsed(read.args);
    const names = paths(body);
    if (!names.length || (Array.isArray(body.paths) && body.paths.length !== names.length)) return operations;
    for (const path of names) {
      if (!path.trim() || /[\r\n]|\[redacted\]|\[masked\]/i.test(path)) return operations;
      files.add(path);
    }
  }
  if (files.size === 1 && reads.length > 1) {
    return reads.every((read) => callOutcome(read) === "success") ? `Read 1 file ${reads.length} times` : operations;
  }
  return `Read ${files.size} ${pluralWord(files.size, "file", "files")}`;
}

function actionSentence(action: ToolAction, count: number, reads: readonly ToolItem[]): string {
  switch (action) {
    case "command":
      return `Ran ${count} ${pluralWord(count, "command", "commands")}`;
    case "edit":
      return `Changed ${count} ${pluralWord(count, "file", "files")}`;
    case "read":
      return readSummary(reads);
    case "web":
      return `Searched the web ${count} ${pluralWord(count, "time", "times")}`;
    case "code-search":
      return `Searched code ${count} ${pluralWord(count, "time", "times")}`;
    case "browser":
      return `Used browser ${count} ${pluralWord(count, "time", "times")}`;
    case "other":
      return `Used ${count} ${pluralWord(count, "tool", "tools")}`;
  }
}

const traceActionAndWeight = (item: Pick<ToolItem, "name" | "args">): { action: ToolAction; weight: number } => {
  const name = item.name;
  if (COMMAND.test(name)) return { action: "command", weight: 1 };
  if (EDIT.test(name)) {
    const count = paths(parsed(item.args)).length;
    return { action: "edit", weight: Math.max(count, 1) };
  }
  if (READ.test(name)) return { action: "read", weight: 1 };
  if (CODE_SEARCH.test(name)) return { action: "code-search", weight: 1 };
  if (WEB.test(name)) return { action: "web", weight: 1 };
  if (BROWSER.test(name)) return { action: "browser", weight: 1 };
  return { action: "other", weight: 1 };
};

export const toolFailed = (item: ToolItem) => item.outcome === "failure" || (item.exitCode !== null && item.exitCode !== 0);

/** What the engine reported for one call; only an exit 0 or a success outcome counts as success. */
export type CallOutcome = "success" | "failed" | "no-result" | "unknown";

/**
 * Four outcomes, never mixed. A call with no result is "no result reported" when the engine ended
 * normally without one, and "unknown" when its run was interrupted, since nobody can say what
 * happened. A finished call that reported no outcome (an older log) is unknown too.
 */
export function callOutcome(item: ToolItem, interrupted = false): CallOutcome {
  if (toolFailed(item)) return "failed";
  const answered = item.done && item.result !== null;
  if ((item.outcome === "success" || item.exitCode === 0) && answered) return "success";
  return answered || interrupted ? "unknown" : "no-result";
}

export interface WorkSummary {
  summary: string;
  action: ToolAction | "mixed" | "reasoning";
  failed: boolean;
}

/** One line for a run of tool calls, such as "Ran 2 commands and changed 1 file". */
export function summarizeWork(items: readonly (ToolItem | ReasoningItem)[]): WorkSummary {
  const tools = items.filter((item): item is ToolItem => item.kind === "tool");
  if (tools.length === 0) {
    return {
      summary: items.length === 1 ? "Thought" : `Thought (×${items.length})`,
      action: "reasoning",
      failed: false,
    };
  }
  const groups = new Map<ToolAction, { calls: number; weight: number; succeededCalls: number; failedCalls: number; order: number }>();
  const reads: ToolItem[] = [];
  const failedCommands: ToolItem[] = [];
  let failed = 0;
  let succeeded = 0;
  let unknown = 0;
  let pending = 0;
  for (const tool of tools) {
    const outcome = callOutcome(tool);
    if (outcome === "failed") {
      failed += 1;
      if (COMMAND.test(tool.name) && tool.exitCode !== null && tool.exitCode !== 0) failedCommands.push(tool);
      continue;
    }
    if (outcome === "unknown") {
      unknown += 1;
      continue;
    }
    if (outcome !== "success") {
      pending += 1;
      continue;
    }
    succeeded += 1;
    const { action, weight } = traceActionAndWeight(tool);
    if (action === "read") reads.push(tool);
    const group = groups.get(action);
    if (group) {
      group.calls += 1;
      group.weight += weight;
      group.succeededCalls += 1;
    } else {
      groups.set(action, { calls: 1, weight, succeededCalls: 1, failedCalls: 0, order: groups.size });
    }
  }
  // A command that exited non-zero still ran, so count it with the run's commands when other work
  // succeeded (matching expanded `Ran N commands · F failed` and the total tool-call footer).
  if (succeeded > 0 && failedCommands.length > 0) {
    const existing = groups.get("command");
    if (existing) {
      existing.calls += failedCommands.length;
      existing.weight += failedCommands.length;
      existing.failedCalls += failedCommands.length;
    } else {
      groups.set("command", {
        calls: failedCommands.length,
        weight: failedCommands.length,
        succeededCalls: 0,
        failedCalls: failedCommands.length,
        order: groups.size,
      });
    }
  }
  const picked = [...groups]
    .sort(([a, x], [b, y]) => PRIORITY[a] - PRIORITY[b] || x.order - y.order)
    .slice(0, 2)
    .sort(([, x], [, y]) => x.order - y.order);
  const labels = picked.map(([action, group]) => {
    const base = actionSentence(action, group.weight, reads);
    return group.failedCalls > 0 ? `${base} (${group.failedCalls} failed)` : base;
  });
  const rest = succeeded - picked.reduce((sum, [, group]) => sum + group.succeededCalls, 0);
  if (rest > 0) labels.push(`Performed ${rest} other ${pluralWord(rest, "action", "actions")}`);
  const sentence = labels.map((label, at) => (at === 0 ? label : label.charAt(0).toLowerCase() + label.slice(1)));
  const work =
    sentence.length < 3 ? sentence.join(" and ") : `${sentence.slice(0, -1).join(", ")}, and ${sentence.at(-1)}`;
  const inlineFailed = picked.reduce((sum, [, group]) => sum + group.failedCalls, 0);
  const remainingFailed = failed - inlineFailed;
  const failedText = remainingFailed
    ? `${remainingFailed} ${inlineFailed > 0 ? "other " : ""}tool ${pluralWord(remainingFailed, "call", "calls")} failed`
    : "";
  const summary = [work, failedText,
    pending ? `${pending} tool ${pluralWord(pending, "call", "calls")} with no result reported` : "",
    unknown ? `${unknown} tool ${pluralWord(unknown, "call", "calls")} with outcome unknown` : ""].filter(Boolean).join("; ");
  return {
    summary,
    action: groups.size === 0 ? traceTool(tools[0]!).action : groups.size === 1 ? (picked[0]?.[0] ?? "other") : "mixed",
    failed: failed > 0,
  };
}
