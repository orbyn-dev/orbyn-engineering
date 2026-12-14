// @vitest-environment node
import { describe, expect, it } from "vitest";
import { isBotFailed, resolveBotFaceState } from "./effectiveState";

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
