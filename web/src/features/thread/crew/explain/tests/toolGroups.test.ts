import { afterEach, describe, expect, it, vi } from "vitest";
import {
  getCrewToolGroups,
  trustedChildDuration,
  trustedChildState,
  trustedGroupWarning,
  trustedToolGroupsOf,
} from "../toolGroups";

const group = (over: Record<string, unknown> = {}) => ({
  parent_tool_call_id: "tc-code", parent_tool_name: "mcp__orbyn_engineering__orbyn_code_run",
  parent_description: "Code Mode run", run_id: "run_7c41e2", trusted: true, child_count: 2,
  children: [
    { tool_call_id: "code-run:run_7c41e2:1", index: 1, tool: "orbyn_thread_list", status: "ok", duration_ms: 12 },
    { tool_call_id: "code-run:run_7c41e2:2", index: 2, tool: "orbyn_thread_read", status: "failed", duration_ms: 1500 },
  ],
  ...over,
});

afterEach(() => vi.unstubAllGlobals());

describe("trustedToolGroupsOf", () => {
  it("keeps only trusted groups with a parent call and at least one child", () => {
    expect(trustedToolGroupsOf({ thread_id: "w2", groups: [group()] })).toEqual([{
      parent_tool_call_id: "tc-code", parent_tool_name: "mcp__orbyn_engineering__orbyn_code_run",
      parent_description: "Code Mode run", run_id: "run_7c41e2", trusted: true, child_count: 2,
      children: [
        { tool_call_id: "code-run:run_7c41e2:1", index: 1, tool: "orbyn_thread_list", status: "ok", duration_ms: 12 },
        { tool_call_id: "code-run:run_7c41e2:2", index: 2, tool: "orbyn_thread_read", status: "failed", duration_ms: 1500 },
      ],
    }]);
    expect(trustedToolGroupsOf({ groups: [group({ trusted: false }), group({ parent_tool_call_id: "" }), group({ children: [] })] })).toEqual([]);
    expect(trustedToolGroupsOf({ groups: "no" })).toEqual([]);
    expect(trustedToolGroupsOf(null)).toEqual([]);
  });

  it("defaults a missing description and drops malformed children instead of inventing calls", () => {
    const [only] = trustedToolGroupsOf({ groups: [group({
      parent_description: "  ",
      children: [
        { tool_call_id: "c1", index: 1, tool: "orbyn_thread_list", status: "ok", duration_ms: 12 },
        { tool_call_id: "", index: 2, tool: "skip", status: "ok" },
        { tool_call_id: "c3", index: "x", tool: "orbyn_thread_read", status: "  " },
        { tool_call_id: "c4", index: 4, tool: "orbyn_thread_update", status: "  ", duration_ms: -1 },
      ],
    })] });
    expect(only!.parent_description).toBe("Code Mode run");
    expect(only!.child_count).toBe(2);
    expect(only!.children).toEqual([
      { tool_call_id: "c1", index: 1, tool: "orbyn_thread_list", status: "ok", duration_ms: 12 },
      { tool_call_id: "c4", index: 4, tool: "orbyn_thread_update", status: "unknown" },
    ]);
  });
});

describe("trusted child formatting", () => {
  it("maps recorded statuses onto the existing child state labels and tones", () => {
    expect(trustedChildState("ok")).toEqual({ state: "done", label: "Succeeded", tone: "good" });
    expect(trustedChildState("failed")).toEqual({ state: "failed", label: "Failed", tone: "bad" });
    expect(trustedChildState("denied")).toEqual({ state: "denied", label: "Denied", tone: "bad" });
    expect(trustedChildState("running")).toEqual({ state: "running", label: "Running", tone: "info" });
    expect(trustedChildState("odd")).toEqual({ state: "done", label: "odd", tone: "muted" });
  });

  it("formats milliseconds under a second and reuses the elapsed format above it", () => {
    expect(trustedChildDuration(12)).toBe("12 ms");
    expect(trustedChildDuration(0)).toBe("0 ms");
    expect(trustedChildDuration(1500)).toBe("2 s");
    expect(trustedChildDuration(null)).toBeNull();
    expect(trustedChildDuration(undefined)).toBeNull();
    expect(trustedChildDuration(-1)).toBeNull();
  });

  it("keeps failed and denied counts visible for a collapsed group", () => {
    expect(trustedGroupWarning([])).toBeNull();
    expect(trustedGroupWarning([{ tool_call_id: "1", index: 1, tool: "a", status: "ok" }])).toBeNull();
    expect(trustedGroupWarning([
      { tool_call_id: "1", index: 1, tool: "a", status: "failed" },
      { tool_call_id: "2", index: 2, tool: "b", status: "denied" },
      { tool_call_id: "3", index: 3, tool: "c", status: "failed" },
    ])).toBe("2 failed · 1 denied");
  });
});

describe("getCrewToolGroups", () => {
  it("reads the worker-scoped Local endpoint without a person key or a path", async () => {
    const fetch = vi.fn(async (_input: string, _init?: RequestInit) => new Response(JSON.stringify({ thread_id: "w2", groups: [] }), { status: 200 }));
    vi.stubGlobal("fetch", fetch);
    await expect(getCrewToolGroups("w2")).resolves.toEqual({ thread_id: "w2", groups: [] });
    expect(vi.mocked(fetch)).toHaveBeenCalledTimes(1);
    const [url, init] = vi.mocked(fetch).mock.calls[0]!;
    expect(url).toBe("/api/crew/threads/w2/tool-groups");
    expect(init?.method).toBe("GET");
    expect(new Headers(init?.headers as HeadersInit | undefined).get("x-orbyn-person")).toBeNull();
  });
});
