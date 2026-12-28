// @vitest-environment node
import { describe, expect, it } from "vitest";
import { applySubagentActivity, findSubagentForCall, settleSubagentForTool } from "./subagent";

describe("applySubagentActivity", () => {
  it("captures agentThreadId on create and preserves it across subsequent updates", () => {
    const created = applySubagentActivity([], {
      id: "sub-1",
      parentToolCallId: "call-1",
      agentThreadId: "child-thread-42",
      tool: "Task",
      status: "running",
      agentPath: "reviewer",
    });

    expect(created).toHaveLength(1);
    expect(created[0]?.agentThreadId).toBe("child-thread-42");

    // Subsequent update omits agentThreadId: existing value is preserved.
    const updated = applySubagentActivity(created, {
      id: "sub-1",
      parentToolCallId: "call-1",
      kind: "tool-call-started",
      tool: "read_file",
      status: "running",
    });

    expect(updated).toHaveLength(1);
    expect(updated[0]?.agentThreadId).toBe("child-thread-42");
    expect(updated[0]?.toolCount).toBe(1);

    // Settling the parent tool call also preserves agentThreadId.
    const settled = settleSubagentForTool(updated, "call-1", "completed");
    expect(settled[0]?.agentThreadId).toBe("child-thread-42");
    expect(settled[0]?.status).toBe("completed");

    // A conflicting child must not replace the settled call’s existing binding.
    const replay = applySubagentActivity(settled, {
      id: "sub-1",
      agentThreadId: "child-thread-99",
    });
    expect(findSubagentForCall(replay, "call-1")?.agentThreadId).toBe("child-thread-42");
    expect(findSubagentForCall(replay, "sub-1")?.agentThreadId).toBe("child-thread-99");
  });

  it("omits agentThreadId when absent or whitespace-only", () => {
    const created = applySubagentActivity([], {
      id: "sub-2",
      agentThreadId: "   ",
      status: "running",
    });

    expect(created).toHaveLength(1);
    expect(created[0]?.agentThreadId).toBeUndefined();
  });
});

describe("historical subagent calls", () => {
  const activity = { tool: "Task", agentPath: "Reviewer", status: "completed" };
  it("prefers an explicit call link over a sibling activity id and never borrows another call", () => {
    const first = { ...activity, id: "call-b", parentToolCallId: "call-a", agentThreadId: "a" };
    const second = { ...activity, id: "event-b", parentToolCallId: "call-b", agentThreadId: "b" };
    const replay = applySubagentActivity(applySubagentActivity([], first), second);
    expect(replay).toHaveLength(2);
    const settled = settleSubagentForTool(replay, "call-b", "failed");
    expect(findSubagentForCall(settled, "call-a")).toMatchObject({ agentThreadId: "a", status: "completed" });
    expect(findSubagentForCall(settled, "call-b")).toMatchObject({ agentThreadId: "b", status: "failed" });
    expect(findSubagentForCall([first, second], "call-b")).toBe(second);
    expect(findSubagentForCall([first], "call-b")).toBeUndefined();
    expect(findSubagentForCall([first, second], "call-a")).toBe(first);
  });

  it("keeps a legacy child separate from a sibling with the same activity id in either replay order", () => {
    const first = { ...activity, id: "call-b", parentToolCallId: "call-a", agentThreadId: "a" };
    const legacy = { ...activity, id: "call-b", agentThreadId: "b" };
    for (const [a, b] of [[first, legacy], [legacy, first]] as const) {
      const replay = applySubagentActivity(applySubagentActivity([], a), b);
      expect(findSubagentForCall(replay, "call-a")?.agentThreadId).toBe("a");
      expect(findSubagentForCall(replay, "call-b")?.agentThreadId).toBe("b");
      expect(applySubagentActivity(applySubagentActivity(replay, a), b)).toEqual(replay);
    }
  });

  it("rejects ambiguous links and preserves the implicit call id on legacy events", () => {
    const first = { ...activity, id: "call", agentThreadId: "a" };
    const second = { ...activity, id: "event", parentToolCallId: "call", agentThreadId: "b" };
    for (const [start, next] of [[first, second], [second, first]] as const) {
      const replay = applySubagentActivity(applySubagentActivity([], start), next);
      expect(replay.map((agent) => agent.agentThreadId)).toEqual([start.agentThreadId, next.agentThreadId]);
      expect(findSubagentForCall(replay, "call")).toBeUndefined();
      const repeated = applySubagentActivity(replay, next);
      expect(repeated).toEqual(replay);
    }
    expect(findSubagentForCall([first], "call")).toBe(first);
  });
});
