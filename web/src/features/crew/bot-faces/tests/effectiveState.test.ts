// @vitest-environment node
import { describe, expect, it } from "vitest";
import { botFailureReason, botRunningActivity, isBotFailed, resolveBotFaceState } from "../effectiveState";

describe("bot face state", () => {
  it("reads a settled bot with no label as failed only when it stored an error", () => {
    expect(isBotFailed({ state: "dormant", last_error: "tests failed" })).toBe(true);
    expect(isBotFailed({ state: "dormant" })).toBe(false);
    expect(resolveBotFaceState({ state: "dormant", last_error: "tests failed" })).toBe("failed");
    expect(resolveBotFaceState({ state: "dormant" })).toBe("idle");
  });

  it("keeps an explicit settled label ahead of a stale error", () => {
    expect(isBotFailed({ state: "dormant", status_label: "Done", last_error: "old error" })).toBe(false);
    expect(resolveBotFaceState({ state: "dormant", status_label: "Done", last_error: "old error" })).toBe("idle");
    expect(isBotFailed({ state: "dormant", status_label: "Failed", last_error: null })).toBe(true);
    expect(isBotFailed({ state: "retired", status_label: "Error: timeout" })).toBe(true);
  });

  it("does not call an active bot failed for an error left by an earlier attempt", () => {
    expect(isBotFailed({ state: "executing", last_error: "tests failed" })).toBe(false);
    expect(resolveBotFaceState({ state: "executing", last_error: "tests failed" })).toBe("working");
    expect(resolveBotFaceState({ state: "queued", last_error: "tests failed" })).toBe("idle");
  });
});

describe("bot activity and failure reason", () => {
  it("reads only the running tool call and ignores finished ones", () => {
    const tool = (id: string, kind: "read" | "edit" | "run", running: boolean) => ({ id, kind, label: id, running });
    expect(botRunningActivity({ active_tool_calls: [] })).toBeNull();
    expect(botRunningActivity({})).toBeNull();
    expect(botRunningActivity({ active_tool_calls: [tool("1", "read", false), tool("2", "edit", true)] })).toBe("edit");
    expect(botRunningActivity({ active_tool_calls: [tool("3", "run", true), tool("4", "read", true)] })).toBe("run");
  });

  it("separates quota and rate limits from other failures", () => {
    expect(botFailureReason({ state: "dormant", status_label: "Usage limit reached" })).toBe("quota");
    expect(botFailureReason({ state: "dormant", last_error: "429 Too Many Requests" })).toBe("quota");
    expect(botFailureReason({ state: "dormant", last_error: "Rate limit exceeded, retry later" })).toBe("quota");
    expect(botFailureReason({ state: "dormant", status_label: "Failed", last_error: "tests failed" })).toBe("failure");
    expect(botFailureReason({ state: "dormant", last_error: null })).toBe("failure");
  });
});
