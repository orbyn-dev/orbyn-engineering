import type { JsonValue } from "../../api/types";
import { jsonRecord as asRecord, readText } from "./state/projectionState";
import type { SubagentActivity } from "./types";

const MAX_RECENT_TOOLS = 8;
const MAX_RECENT_TEXT_CHARS = 400;
const TERMINAL_STATUS = /^(completed|done|finished|success|failed|errored|error|cancel)/i;

function readTools(value: JsonValue | undefined): string[] {
  if (!Array.isArray(value)) return [];
  const out: string[] = [];
  for (const entry of value) {
    if (typeof entry === "string" && entry.trim()) out.push(entry.trim());
  }
  return out;
}

function capTail(value: string, max: number): string {
  return value.length <= max ? value : `…${value.slice(value.length - (max - 1))}`;
}

function matchesSubagent(agent: SubagentActivity, id: string, parentToolCallId: string | null): boolean {
  // An activity id can equal a sibling's call id. Explicit parent links win.
  if (parentToolCallId && agent.parentToolCallId) return agent.parentToolCallId === parentToolCallId;
  if (agent.id === id) return true;
  if (parentToolCallId !== null) {
    return agent.parentToolCallId === parentToolCallId || agent.id === parentToolCallId;
  }
  return agent.parentToolCallId === id;
}

/** Merges one `subagent.activity` custom event payload into the thread's subagent list. */
export function applySubagentActivity(
  list: readonly SubagentActivity[],
  value: JsonValue,
): SubagentActivity[] {
  const body = asRecord(value);
  if (!body) return [...list];
  const parentToolCallId = readText(body, "parentToolCallId");
  const id = readText(body, "id") ?? parentToolCallId;
  if (!id) return [...list];

  const rawAgentThreadId = readText(body, "agentThreadId");
  const at = list.findIndex((agent) => {
    // Neither a reused activity id nor a shared call may rebind a known child.
    if (rawAgentThreadId && agent.agentThreadId && agent.agentThreadId !== rawAgentThreadId) return false;
    return matchesSubagent(agent, id, parentToolCallId);
  });
  const prev = at >= 0 ? list[at] : undefined;

  const kind = readText(body, "kind");
  const rawTool = readText(body, "tool");
  const rawStatus = readText(body, "status");
  const rawAgentPath = readText(body, "agentPath");
  const rawModel = readText(body, "model");
  const rawEffort = readText(body, "effort") ?? readText(body, "reasoningEffort");
  const rawTranscriptPath = readText(body, "transcriptPath");
  const rawText = typeof body.text === "string" && body.text.length > 0 ? body.text : null;
  const frameTools = readTools(body.tools);

  let toolCount = prev?.toolCount;
  const reportedCount = typeof body.toolCount === "number" && Number.isFinite(body.toolCount) && body.toolCount > 0
    ? Math.floor(body.toolCount)
    : null;
  if (reportedCount !== null) {
    toolCount = frameTools.length > 0
      ? (prev?.toolCount ?? 0) + reportedCount
      : Math.max(prev?.toolCount ?? 0, reportedCount);
  } else if (kind === "tool-call-started") {
    toolCount = (prev?.toolCount ?? 0) + 1;
  }

  let recentTools = prev?.recentTools;
  if (frameTools.length > 0) {
    recentTools = [...(prev?.recentTools ?? []), ...frameTools].slice(-MAX_RECENT_TOOLS);
  } else if (kind === "tool-call-started" && rawTool) {
    recentTools = [...(prev?.recentTools ?? []), rawTool].slice(-MAX_RECENT_TOOLS);
  }

  let recentText = prev?.recentText ?? null;
  if (rawText !== null) {
    if (kind === "text-delta" || kind === "thinking-delta") {
      recentText = capTail((prev?.recentText ?? "") + rawText, MAX_RECENT_TEXT_CHARS).trim() || null;
    } else {
      const trimmed = rawText.trim();
      recentText = trimmed.length > MAX_RECENT_TEXT_CHARS
        ? `${trimmed.slice(0, MAX_RECENT_TEXT_CHARS - 1)}…`
        : trimmed || null;
    }
  }

  const mergedParent = parentToolCallId ?? prev?.parentToolCallId ?? null;
  const mergedAgentThreadId = rawAgentThreadId ?? prev?.agentThreadId ?? null;
  const mergedModel = rawModel ?? prev?.model ?? null;
  const mergedEffort = rawEffort ?? prev?.effort ?? null;
  const mergedTranscript = rawTranscriptPath ?? prev?.transcriptPath ?? null;

  const next: SubagentActivity = {
    id,
    tool: rawTool ?? prev?.tool ?? null,
    status: rawStatus ?? prev?.status ?? null,
    agentPath: rawAgentPath ?? prev?.agentPath ?? null,
    ...(mergedParent !== null ? { parentToolCallId: mergedParent } : {}),
    ...(mergedAgentThreadId !== null ? { agentThreadId: mergedAgentThreadId } : {}),
    ...(mergedModel !== null ? { model: mergedModel } : {}),
    ...(mergedEffort !== null ? { effort: mergedEffort } : {}),
    ...(toolCount !== undefined && toolCount > 0 ? { toolCount } : {}),
    ...(recentTools && recentTools.length > 0 ? { recentTools } : {}),
    ...(mergedTranscript !== null ? { transcriptPath: mergedTranscript } : {}),
    ...(recentText !== null ? { recentText } : {}),
  };

  if (at === -1) return [...list, next];
  const copy = [...list];
  copy[at] = next;
  return copy;
}

/** Updates a matching subagent's status when its parent tool call settles. */
export function settleSubagentForTool(
  list: readonly SubagentActivity[],
  toolCallId: string,
  status: "completed" | "failed",
): SubagentActivity[] {
  let changed = false;
  const next = list.map((agent) => {
    if ((agent.parentToolCallId ?? agent.id) !== toolCallId) return agent;
    if (status === "completed" && agent.status && TERMINAL_STATUS.test(agent.status)) return agent;
    if (agent.status === status) return agent;
    changed = true;
    return { ...agent, status };
  });
  return changed ? next : [...list];
}

/** Finds the projected subagent activity matching a tool call id, if any. */
export function findSubagentForCall(
  list: readonly SubagentActivity[] | undefined,
  callId: string,
): SubagentActivity | undefined {
  if (!callId.trim()) return undefined;
  let match: SubagentActivity | undefined;
  for (const agent of list ?? []) {
    if ((agent.parentToolCallId ?? agent.id) !== callId) continue;
    if (match) return undefined;
    match = agent;
  }
  return match;
}
