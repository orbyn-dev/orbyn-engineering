import { useAsync } from "../../../../lib/useAsync";
import { request } from "../../../../api/client";
import { formatElapsedMs } from "../session/sessionFormat";

/**
 * W2 trusted Code Mode tool-group read: GET /api/crew/threads/{thread_id}/tool-groups (Local,
 * Crew Preview gated). A group exists only where a recorded Code Mode parent call is matched to a
 * recorded run; children are the run record's calls in index order, never provider child events.
 * Local mirror of W2's generated TS (ThreadToolGroups, ToolCallGroup, ToolCallGroupChild) until
 * the generated files land; swap these definitions to the generated imports then.
 */
export interface ToolCallGroupChild {
  tool_call_id: string;
  index: number;
  tool: string;
  status: string;
  /** Recorded call duration; omitted when the run record did not report one. */
  duration_ms?: number;
}

export interface ToolCallGroup {
  parent_tool_call_id: string;
  parent_tool_name: string;
  parent_description: string;
  run_id: string;
  trusted: boolean;
  child_count: number;
  children: ToolCallGroupChild[];
}

export interface ThreadToolGroups {
  thread_id: string;
  groups: ToolCallGroup[];
}

export const TRUSTED_GROUP_DESCRIPTION = "Code Mode run";

const recordOf = (value: unknown): Record<string, unknown> | null =>
  typeof value === "object" && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : null;

/** Validates the read defensively: only trusted groups with a parent id and at least one child count. */
export function trustedToolGroupsOf(value: unknown): ToolCallGroup[] {
  const body = recordOf(value);
  const raw = Array.isArray(body?.groups) ? body.groups : [];
  const groups: ToolCallGroup[] = [];
  for (const entry of raw) {
    const group = recordOf(entry);
    if (!group || group.trusted !== true) continue;
    const parentId = typeof group.parent_tool_call_id === "string" ? group.parent_tool_call_id.trim() : "";
    if (!parentId) continue;
    const children: ToolCallGroupChild[] = [];
    for (const rawChild of Array.isArray(group.children) ? group.children : []) {
      const child = recordOf(rawChild);
      if (!child || typeof child.tool_call_id !== "string" || !child.tool_call_id.trim() || typeof child.tool !== "string") continue;
      if (typeof child.index !== "number" || !Number.isFinite(child.index)) continue;
      const durationMs = typeof child.duration_ms === "number" && Number.isFinite(child.duration_ms) && child.duration_ms >= 0 ? child.duration_ms : undefined;
      children.push({
        tool_call_id: child.tool_call_id,
        index: child.index,
        tool: child.tool,
        status: typeof child.status === "string" && child.status.trim() ? child.status.trim() : "unknown",
        ...(durationMs !== undefined ? { duration_ms: durationMs } : {}),
      });
    }
    if (children.length === 0) continue;
    const description = typeof group.parent_description === "string" && group.parent_description.trim()
      ? group.parent_description.trim()
      : TRUSTED_GROUP_DESCRIPTION;
    const childCount = typeof group.child_count === "number" && Number.isFinite(group.child_count) && group.child_count >= 0
      ? group.child_count
      : children.length;
    groups.push({
      parent_tool_call_id: parentId,
      parent_tool_name: typeof group.parent_tool_name === "string" ? group.parent_tool_name : "",
      parent_description: description,
      run_id: typeof group.run_id === "string" ? group.run_id : "",
      trusted: true,
      child_count: childCount,
      children,
    });
  }
  return groups;
}

/** One recorded child status, in the same labels the heuristic child rows use. */
export function trustedChildState(status: string): { state: "done" | "failed" | "running" | "stopped" | "denied"; label: string; tone: "good" | "bad" | "info" | "muted" } {
  switch (status) {
    case "ok": return { state: "done", label: "Succeeded", tone: "good" };
    case "failed": return { state: "failed", label: "Failed", tone: "bad" };
    case "denied": return { state: "denied", label: "Denied", tone: "bad" };
    case "running": return { state: "running", label: "Running", tone: "info" };
    default: return { state: "done", label: status.trim() || "Outcome unknown", tone: "muted" };
  }
}

/** Child duration: milliseconds under a second, otherwise the shared duration format. */
export function trustedChildDuration(durationMs: number | null | undefined): string | null {
  if (durationMs === null || durationMs === undefined || !Number.isFinite(durationMs) || durationMs < 0) return null;
  if (durationMs < 1000) return Math.round(durationMs) + " ms";
  return formatElapsedMs(durationMs);
}

/** Failures and denials stay visible while a trusted group is collapsed. */
export function trustedGroupWarning(children: readonly ToolCallGroupChild[]): string | null {
  const failed = children.filter((child) => child.status === "failed").length;
  const denied = children.filter((child) => child.status === "denied").length;
  const parts: string[] = [];
  if (failed > 0) parts.push(failed + " failed");
  if (denied > 0) parts.push(denied + " denied");
  return parts.length > 0 ? parts.join(" · ") : null;
}

/** Reads one worker thread's trusted Code Mode groups; a Local read, never a path. */
export function getCrewToolGroups(threadId: string, signal?: AbortSignal): Promise<unknown> {
  return request<unknown>("GET", "/api/crew/threads/" + encodeURIComponent(threadId) + "/tool-groups", undefined, signal, { fresh: true });
}

export interface TrustedToolGroupsState {
  status: "idle" | "loading" | "ready" | "error";
  groups: ToolCallGroup[];
  error: string | null;
  reload: () => void;
}

/**
 * Reads the trusted mapping for one worker while Tools or Timeline is showing. The read is keyed
 * by worker and loaded item count, so a later tool call reads again; while loading or on failure
 * the caller falls back to the existing operation-label grouping and says so honestly.
 */
export function useTrustedToolGroups(threadId: string | null | undefined, enabled: boolean, version: number): TrustedToolGroupsState {
  const on = Boolean(threadId) && enabled;
  const read = useAsync<ToolCallGroup[]>(
    "explain:tool-groups:" + (threadId ?? "") + ":" + (on ? "on" : "off") + ":" + version,
    async (signal) => (on && threadId ? trustedToolGroupsOf(await getCrewToolGroups(threadId, signal)) : []),
    { enabled: on, fresh: true },
  );
  return { status: on ? read.status : "idle", groups: on ? read.data ?? [] : [], error: on ? read.error?.message ?? null : null, reload: read.reload };
}
