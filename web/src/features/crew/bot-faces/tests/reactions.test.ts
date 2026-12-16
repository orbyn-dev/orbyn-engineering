// @vitest-environment node
import { describe, expect, it } from "vitest";
import {
  BOT_REACTION_SPECS,
  MAX_CONSUMED_BOT_REACTIONS,
  consumeBotReaction,
  consumedBotReactionCount,
  reactionFitsState,
  resetBotReactionHistory,
  resolveBotReaction,
} from "../reactions";

describe("bot reaction specifications", () => {
  it("matches the Pass 618 motion.botReactions timings, easing names and guards", () => {
    expect(BOT_REACTION_SPECS).toEqual({
      assigned: { kind: "assigned", durationMs: 320, easing: "cubic-bezier(0.22, 1, 0.36, 1)", easingName: "snappy" },
      reading: { kind: "reading", durationMs: 600, easing: "cubic-bezier(0.4, 0, 0.2, 1)", easingName: "standard" },
      building: { kind: "building", durationMs: 480, easing: "cubic-bezier(0.4, 0, 0.2, 1)", easingName: "standard" },
      waiting: { kind: "waiting", durationMs: 350, easing: "cubic-bezier(0.22, 1, 0.36, 1)", easingName: "snappy" },
      handoff: { kind: "handoff", durationMs: 420, easing: "cubic-bezier(0.22, 1, 0.36, 1)", easingName: "snappy" },
      verified: { kind: "verified", durationMs: 450, easing: "cubic-bezier(0.22, 1, 0.36, 1)", easingName: "snappy" },
      failure: { kind: "failure", durationMs: 180, easing: "ease-out", easingName: "gentle settle" },
    });
  });

  it("only lets a reaction play over its own durable state and never celebrates a failure", () => {
    expect(reactionFitsState("waiting", "waiting")).toBe(true);
    expect(reactionFitsState("waiting", "working")).toBe(false);
    expect(reactionFitsState("verified", "idle")).toBe(true);
    expect(reactionFitsState("verified", "failed")).toBe(false);
    expect(reactionFitsState("verified", "working")).toBe(false);
    expect(reactionFitsState("reading", "working")).toBe(true);
    expect(reactionFitsState("building", "working")).toBe(true);
    expect(reactionFitsState("reading", "idle")).toBe(false);
    expect(reactionFitsState("assigned", "working")).toBe(true);
    expect(reactionFitsState("assigned", "waiting")).toBe(false);
    expect(reactionFitsState("assigned", "failed")).toBe(false);
    expect(reactionFitsState("handoff", "idle")).toBe(true);
    expect(reactionFitsState("handoff", "working")).toBe(true);
    expect(reactionFitsState("handoff", "waiting")).toBe(false);
    expect(reactionFitsState("handoff", "failed")).toBe(false);
    expect(reactionFitsState("failure", "failed")).toBe(true);
    expect(reactionFitsState("failure", "idle")).toBe(true);
  });
});

describe("bot reaction resolution", () => {
  it("maps legacy names onto canonical kinds and handoff sides", () => {
    expect(resolveBotReaction({ id: "a", kind: "look-up" })).toMatchObject({ kind: "waiting", side: undefined });
    expect(resolveBotReaction({ id: "b", kind: "focus" })).toMatchObject({ kind: "building" });
    expect(resolveBotReaction({ id: "c", kind: "success" })).toMatchObject({ kind: "verified" });
    expect(resolveBotReaction({ id: "d", kind: "send" })).toMatchObject({ kind: "handoff", side: "sender" });
    expect(resolveBotReaction({ id: "e", kind: "receive" })).toMatchObject({ kind: "handoff", side: "recipient" });
    expect(resolveBotReaction({ id: "f", kind: "handoff", side: "recipient" })).toMatchObject({ kind: "handoff", side: "recipient" });
    expect(resolveBotReaction({ id: "g", kind: "handoff" })).toMatchObject({ kind: "handoff", side: "sender" });
    expect(resolveBotReaction({ id: "g", kind: "handoff", side: "sender" })).toMatchObject({ direction: "right" });
    expect(resolveBotReaction({ id: "g", kind: "handoff", side: "sender", direction: "down" }))
      .toMatchObject({ direction: "down" });
    expect(resolveBotReaction({ id: "g", kind: "send" })).toMatchObject({ direction: "right" });
    expect(resolveBotReaction({ id: "g", kind: "assigned", direction: "down" })).toMatchObject({ direction: undefined });
    expect(resolveBotReaction({ id: "h", kind: "unknown" as never })).toBeUndefined();
    expect(resolveBotReaction({ id: "", kind: "assigned" })).toBeUndefined();
    expect(resolveBotReaction(undefined)).toBeUndefined();
  });

  it("carries the design duration and a dedupe key over event, attempt, phase and revision", () => {
    const base = { id: "task-1", kind: "reading" as const, attempt: "attempt-1", phase: "read" };
    const first = resolveBotReaction(base)!;
    expect(first.durationMs).toBe(600);
    expect(resolveBotReaction({ ...base })!.key).toBe(first.key);
    expect(resolveBotReaction({ ...base, attempt: "attempt-2" })!.key).not.toBe(first.key);
    expect(resolveBotReaction({ ...base, phase: "edit" })!.key).not.toBe(first.key);
    expect(resolveBotReaction({ ...base, revision: "e421c7" })!.key).not.toBe(first.key);
    expect(resolveBotReaction({ id: "task-1", kind: "handoff", side: "sender" })!.key)
      .toBe(resolveBotReaction({ id: "task-1", kind: "send" })!.key);
    expect(resolveBotReaction({ id: "task-1", kind: "success" })!.key)
      .toBe(resolveBotReaction({ id: "task-1", kind: "verified" })!.key);
    // Direction follows the layout; it is not part of the event identity.
    expect(resolveBotReaction({ id: "task-1", kind: "handoff", side: "sender", direction: "down" })!.key)
      .toBe(resolveBotReaction({ id: "task-1", kind: "handoff", side: "sender", direction: "right" })!.key);
  });
});

describe("bot reaction consume set", () => {
  it("consumes an event once and caps the set oldest-first", () => {
    resetBotReactionHistory();
    expect(consumeBotReaction("event-a")).toBe(true);
    expect(consumeBotReaction("event-a")).toBe(false);
    for (let index = 0; index < MAX_CONSUMED_BOT_REACTIONS + 10; index += 1) {
      consumeBotReaction(`event-${index}`);
    }
    expect(consumedBotReactionCount()).toBe(MAX_CONSUMED_BOT_REACTIONS);
    expect(consumeBotReaction("event-a")).toBe(true);
    resetBotReactionHistory();
    expect(consumedBotReactionCount()).toBe(0);
  });
});
