import assert from "node:assert/strict";
import { test } from "node:test";
import { idleState, run, synth } from "./piHelpers.mjs";

test("Pi runtime accumulates cacheWrite and cost across assistant messages and forwards them in runDone.usage", async () => {
  const ctx = await synth((frame, p) => {
    if (frame.type === "prompt") {
      p.ok(frame, { disposition: "started" });
      p.push({ type: "agent_start" });
      p.push({
        type: "message_end",
        message: {
          role: "assistant",
          usage: {
            input: 100,
            output: 20,
            cacheRead: 300,
            cacheWrite: 50,
            reasoning: 5,
            cost: { total: 0.0015, currency: "USD" },
          },
          stopReason: "toolUse",
        },
      });
      p.push({
        type: "message_end",
        message: {
          role: "assistant",
          usage: {
            input: 40,
            output: 30,
            cacheRead: 400,
            cacheWrite: 25,
            reasoning: 10,
            cost: { total: 0.0025, currency: "USD" },
          },
          stopReason: "stop",
        },
      });
      p.push({ type: "agent_end" });
      p.push({ type: "agent_settled" });
    }
  }, { state: idleState() });

  const summary = await run({ h: ctx.h }, "go");
  assert.equal(summary.done.ok, true, JSON.stringify(summary.done));
  const usage = summary.done.result.usage;
  assert.equal(usage.inputTokens, 140);
  assert.equal(usage.outputTokens, 50);
  assert.equal(usage.cachedInputTokens, 700);
  assert.equal(usage.cacheWrite, 75);
  assert.equal(usage.reasoningTokens, 15);
  assert.equal(usage.cost.currency, "USD");
  assert.ok(Math.abs(usage.cost.total - 0.004) < 1e-9, `expected 0.004, got ${usage.cost.total}`);
});
