// @vitest-environment node
import { describe, expect, it } from "vitest";
import { applySubagentActivity, settleSubagentForTool } from "./subagent";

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

    // A later explicit agentThreadId replaces the previous value.
    const replaced = applySubagentActivity(settled, {
      id: "sub-1",
      agentThreadId: "child-thread-99",
    });
    expect(replaced[0]?.agentThreadId).toBe("child-thread-99");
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
