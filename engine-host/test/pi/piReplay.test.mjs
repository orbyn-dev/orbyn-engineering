import assert from "node:assert/strict";
import { test } from "node:test";
import { SDK_VERSION } from "../../src/families/pi.mjs";
import { extraArgs, replayPi } from "./replayPi.mjs";
import { settle as settleMs } from "../support/harness.mjs";
import { expectClean, fixture, MODEL, open, ready, run, summary } from "./piHelpers.mjs";

test("hello names the family and the requests it implements", async () => {
  const { h } = await ready("simple").then((c) => ({ h: c.h }));
  const hello = h.all.find((f) => f.type === "hello");
  assert.equal(hello.family, "pi");
  assert.equal(hello.sdk.name, "pi --mode rpc");
  assert.equal(hello.sdk.version, SDK_VERSION);
  assert.deepEqual(hello.capabilities, [
    "steer", "fork", "rollback", "models", "usage", "readHistory",
    "one_shot", "compact", "setRuntimeMode", "setServiceTier", "setPreparedCompaction", "setCompactionPointReporting",
  ]);
});

test("simple: one prompt streams Pi's own events and ends once as completed with its token usage and turn id", async () => {
  const ctx = await ready("simple");
  const engineSessionId = await open(ctx);
  assert.equal(engineSessionId, "/pi-sessions/session-1.jsonl");
  const r = await run(ctx, "Respond with the following text: fixture simple ok");
  assert.equal(r.accepted.result.runId, `run-${r.sendId}`);
  assert.equal(r.accepted.result.engineSessionId, engineSessionId);
  assert.equal(r.text, "fixture simple ok");
  assert.equal(r.thinking, 'The user wants me to respond with a specific text: "fixture simple ok". Let me do that.');
  assert.equal(r.runDones.length, 1);
  assert.equal(r.done.ok, true);
  assert.equal(r.done.result.reason, "completed");
  assert.equal(r.done.result.threadDisposition, "reusable");
  assert.deepEqual(r.done.result.usage, { inputTokens: 1786, outputTokens: 28, cachedInputTokens: 0, cacheWrite: 0, reasoningTokens: 22, cost: { total: 0.00007710612 }, contextWindow: 1048576 });
  assert.match(r.turnId, /^[0-9a-f]{8}$/, "the user message entry is the turn id");
  // The frames go out in order: the response that accepts the run, then the run's own frames, the turn id last before runDone.
  const order = r.frames.map((f) => f.type);
  assert.equal(order.at(-1), "runDone");
  assert.equal(order.at(-2), "session");
  assert.equal(order.at(0), "delta");
  assert.ok(ctx.h.all.indexOf(r.accepted) < ctx.h.all.indexOf(r.frames[0]), "no delta overtakes the send response");
  assert.ok(!ctx.h.all.some((f) => f.type === "permission" || f.type === "question"), "no approval frames: Pi has no gate");
  // agent_end repeats the whole conversation; only its type is forwarded.
  const end = r.deltas.find((u) => u.type === "agent_end");
  assert.deepEqual(end, { type: "agent_end" });
  assert.ok(r.deltas.some((u) => u.type === "agent_settled"));
  expectClean(ctx.replay);
  // T3 reads Pi's state before every prompt but the first of a session; the host does, so that one read is answered from the recording.
  assert.deepEqual(ctx.replay.fallbacks, ["get_state"]);
});

test("simple: the prompt goes out as T3 sends it and the process is started with the recording's arguments", async () => {
  const ctx = await ready("simple");
  await open(ctx);
  await run(ctx, "Respond with the following text: fixture simple ok");
  assert.deepEqual(ctx.replay.commands("prompt").map(({ id, ...p }) => p), [
    { type: "prompt", message: "Respond with the following text: fixture simple ok", streamingBehavior: "steer" },
  ]);
  assert.deepEqual(ctx.replay.spawns[0].args.slice(0, 2), ["--mode", "rpc"]);
  assert.equal(ctx.replay.spawns[0].cwd, "/work");
});

test("multi_turn: two prompts run one after another, each with its own run, turn id and usage", async () => {
  const ctx = await ready("multi_turn");
  await open(ctx);
  const [first, second] = ctx.replay.promptTexts();
  const a = await run(ctx, first);
  const b = await run(ctx, second);
  assert.equal(a.text, "first fixture turn complete");
  assert.equal(b.text, "second fixture turn complete");
  assert.notEqual(a.turnId, undefined);
  assert.notEqual(b.turnId, undefined);
  assert.notEqual(a.turnId, b.turnId);
  assert.equal(a.runDones.length + b.runDones.length, 2);
  assert.equal(a.done.result.reason, "completed");
  assert.equal(b.done.result.reason, "completed");
  expectClean(ctx.replay);
});

test("a second send while a run is open is refused", async () => {
  const ctx = await ready("simple");
  await open(ctx);
  const id = ctx.h.nextId();
  ctx.h.send({ id, type: "send", sessionId: "s", message: { text: "Respond with the following text: fixture simple ok" } });
  const second = await ctx.h.request({ type: "send", sessionId: "s", message: { text: "again" } });
  assert.equal(second.ok, false);
  assert.equal(second.error.cause.kind, "invalid_request");
  await ctx.h.until((f) => f.type === "runDone" && f.sendId === id);
});

test("turn_interrupt_mid_tool: cancel clears the queue, aborts, and the run ends once as cancelled after the tool is cut", async () => {
  const ctx = await ready("turn_interrupt_mid_tool");
  await open(ctx);
  const [text] = ctx.replay.promptTexts();
  const id = ctx.h.nextId();
  ctx.h.send({ id, type: "send", sessionId: "s", message: { text } });
  await ctx.h.until((f) => f.type === "delta" && f.sendId === id && f.update.type === "tool_execution_update");
  const cancelled = await ctx.h.request({ type: "cancel", sendId: id });
  assert.deepEqual(cancelled.result, { cancelled: true });
  const done = await ctx.h.until((f) => f.type === "runDone" && f.sendId === id);
  await settleMs();
  const r = summary(ctx.h, id, undefined, done);
  assert.equal(r.runDones.length, 1);
  assert.equal(done.ok, true);
  assert.equal(done.result.reason, "cancelled");
  assert.equal(done.result.threadDisposition, "reusable");
  const toolEnd = r.deltas.find((u) => u.type === "tool_execution_end");
  assert.equal(toolEnd.isError, true);
  assert.equal(toolEnd.result.content[0].text, "Command aborted");
  assert.deepEqual(ctx.replay.commands().map((c) => c.type).filter((t) => t === "clear_queue" || t === "abort"), ["clear_queue", "abort"]);
  expectClean(ctx.replay);
  // The session is usable again afterwards.
  assert.equal((await ctx.h.request({ type: "cancel", sendId: id })).result.cancelled, false);
});

test("message_steering: a steer is queued behind the running turn and the run ends only after Pi has read it", async () => {
  const ctx = await ready("message_steering");
  await open(ctx);
  const [first, steer] = ctx.replay.promptTexts();
  const id = ctx.h.nextId();
  ctx.h.send({ id, type: "send", sessionId: "s", message: { text: first } });
  await ctx.h.until((f) => f.type === "delta" && f.sendId === id && f.update.type === "message_end" && f.update.message.role === "user");
  const steered = await ctx.h.request({ type: "steer", sendId: id, messageId: "m-2", text: steer });
  assert.deepEqual(steered.result, { outcome: "queued", messageId: "m-2" });
  const done = await ctx.h.until((f) => f.type === "runDone" && f.sendId === id);
  const r = summary(ctx.h, id, undefined, done);
  assert.equal(r.runDones.length, 1);
  assert.equal(done.result.reason, "completed");
  assert.equal(r.text, "steering fixture initial responsesteering fixture observed", "both messages streamed into the one run");
  const queue = r.deltas.filter((u) => u.type === "queue_update").map((u) => u.steering.length);
  assert.deepEqual(queue, [1, 0], "the queue showed the steer, then Pi read it");
  assert.equal(ctx.replay.commands("prompt").length, 2);
  assert.equal(ctx.replay.commands("prompt")[1].streamingBehavior, "steer");
  assert.equal(r.turnId !== undefined, true);
  expectClean(ctx.replay);
});

test("steer with no open run is rejected", async () => {
  const ctx = await ready("simple");
  await open(ctx);
  const res = await ctx.h.request({ type: "steer", sendId: 999, messageId: "m", text: "hi" });
  assert.deepEqual(res.result, { outcome: "rejected", messageId: "m" });
});

test("pi_compaction: /compact runs Pi's compaction as its own run; a refusal fails it, a success completes it, later prompts still work", async () => {
  const ctx = await ready("pi_compaction");
  await open(ctx);
  const prompts = ctx.replay.promptTexts();
  const first = await run(ctx, prompts[0]);
  assert.equal(first.done.result.reason, "completed");

  const refused = await run(ctx, "/compact keep the opaque marker compaction-marker-4Z7Q");
  assert.equal(refused.done.ok, false);
  assert.equal(refused.done.result.reason, "failed");
  assert.equal(refused.done.result.threadDisposition, "reusable");
  assert.match(refused.done.error.cause.message, /Nothing to compact \(session too small\)/);
  assert.equal(refused.done.error.cause.kind, "engine");
  assert.deepEqual(refused.deltas.map((u) => u.type), ["compaction_start", "compaction_end"]);
  assert.equal(refused.deltas[1].errorMessage, "Compaction failed: Nothing to compact (session too small)");
  assert.equal(refused.deltas[1].result, undefined, "a refused compaction carries no result and no count");
  assert.equal("coveredItems" in refused.deltas[1], false);
  assert.equal(refused.turnId, undefined, "a compaction is not a turn");

  const second = await run(ctx, prompts[1]);
  const third = await run(ctx, prompts[2]);
  assert.equal(second.text, "second compaction fixture turn");
  assert.equal(third.text, "third compaction fixture turn");

  const compacted = await run(ctx, "/compact");
  assert.equal(compacted.done.ok, true);
  assert.equal(compacted.done.result.reason, "completed");
  const end = compacted.deltas.find((u) => u.type === "compaction_end");
  assert.equal(end.reason, "manual");
  assert.equal(typeof end.result.summary, "string");
  assert.match(end.result.summary, /compaction-marker-4Z7Q/);
  // Derived from the active branch: 8 entries precede the retained entry 70c802be (model/thinking/session/message entries).
  assert.equal(end.result.firstKeptEntryId, "70c802be");
  assert.equal(end.result.coveredItems, 8);
  assert.equal(end.result.coveredItemsSource, "derived");
  assert.equal("coveredTokens" in end.result, false, "Pi reports no covered tokens and none is derived");

  const last = await run(ctx, prompts[3]);
  assert.match(last.text, /compaction-marker-4Z7Q/);
  assert.deepEqual(ctx.replay.commands("compact").map(({ id, ...c }) => c), [
    { type: "compact", customInstructions: "keep the opaque marker compaction-marker-4Z7Q" },
    { type: "compact" },
  ]);
  expectClean(ctx.replay);
});

test("thread_rollback: rolling back to the first turn forks Pi before the second, and the next prompt runs on the forked session", async () => {
  const ctx = await ready("thread_rollback");
  const original = await open(ctx);
  const [p1, p2, p3] = ctx.replay.promptTexts();
  const a = await run(ctx, p1);
  const b = await run(ctx, p2);
  assert.notEqual(a.turnId, b.turnId);
  const rolled = await ctx.h.request({ type: "rollback", sessionId: "s", toTurn: a.turnId });
  assert.equal(rolled.ok, true, JSON.stringify(rolled));
  assert.equal(rolled.result.ok, true);
  assert.notEqual(rolled.result.engineSessionId, original, "Pi's fork is a new session file");
  assert.equal(rolled.result.engineSessionId, "/pi-sessions/session-2.jsonl");
  assert.deepEqual(ctx.replay.commands("fork").map(({ id, ...f }) => f), [{ type: "fork", entryId: b.turnId }]);
  const c = await run(ctx, p3);
  assert.equal(c.done.result.reason, "completed");
  assert.notEqual(c.turnId, b.turnId);
  assert.notEqual(c.turnId, undefined);
  expectClean(ctx.replay);
});

test("rolling back to the latest turn forks nothing; an unknown turn and an open run are refused", async () => {
  const ctx = await ready("multi_turn");
  await open(ctx);
  const [p1] = ctx.replay.promptTexts();
  const a = await run(ctx, p1);
  const same = await ctx.h.request({ type: "rollback", sessionId: "s", toTurn: a.turnId });
  assert.deepEqual(same.result, { ok: true, engineSessionId: "/pi-sessions/session-1.jsonl" });
  assert.equal(ctx.replay.commands("fork").length, 0);
  const unknown = await ctx.h.request({ type: "rollback", sessionId: "s", toTurn: "deadbeef" });
  assert.equal(unknown.ok, false);
  assert.equal(unknown.error.cause.kind, "invalid_request");
  const id = ctx.h.nextId();
  ctx.h.send({ id, type: "send", sessionId: "s", message: { text: ctx.replay.promptTexts()[1] } });
  const busy = await ctx.h.request({ type: "rollback", sessionId: "s", toTurn: a.turnId });
  assert.equal(busy.ok, false);
  assert.equal(busy.error.cause.kind, "invalid_request");
  await ctx.h.until((f) => f.type === "runDone" && f.sendId === id);
});

test("provider_thread_resume: a session reopened from its file starts Pi on that file and carries on", async () => {
  const ctx = await ready("provider_thread_resume");
  const first = await open(ctx);
  const [p1, p2] = ctx.replay.promptTexts();
  await run(ctx, p1);
  assert.deepEqual((await ctx.h.request({ type: "closeSession", sessionId: "s" })).result, null);
  assert.equal(ctx.replay.procs[0].closed, true, "closeSession stops Pi");
  const resumed = await open(ctx, { operation: "resume", engineSessionId: first, processIndex: 2 });
  assert.equal(resumed, first);
  assert.deepEqual(ctx.replay.spawns[1].args.slice(0, 4), ["--mode", "rpc", "--session", first]);
  const second = await run(ctx, p2);
  assert.equal(second.done.result.reason, "completed");
  assert.match(second.text, /provider thread resume fixture second turn complete/);
  expectClean(ctx.replay);
});

test("thread_rollback_after_stop: after a cancelled turn and a reopen, a rollback to the first turn forks before the stopped one", async () => {
  const ctx = await ready("thread_rollback_after_stop");
  const file = await open(ctx);
  const [p1, stopped, p3, p4] = ctx.replay.promptTexts();
  const a = await run(ctx, p1);

  const id = ctx.h.nextId();
  ctx.h.send({ id, type: "send", sessionId: "s", message: { text: stopped } });
  await ctx.h.until((f) => f.type === "delta" && f.sendId === id && f.update.type === "tool_execution_update");
  assert.deepEqual((await ctx.h.request({ type: "cancel", sendId: id })).result, { cancelled: true });
  const done = await ctx.h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "cancelled");
  await ctx.h.request({ type: "closeSession", sessionId: "s" });

  assert.equal(await open(ctx, { operation: "resume", engineSessionId: file, processIndex: 2 }), file);
  const c = await run(ctx, p3);
  assert.equal(c.done.result.reason, "completed");
  // After the reopen the host rebuilds its turn list from Pi's entries: the first turn is still addressable by its entry id.
  const rolled = await ctx.h.request({ type: "rollback", sessionId: "s", toTurn: a.turnId });
  assert.equal(rolled.result.ok, true, JSON.stringify(rolled));
  const [fork] = ctx.replay.commands("fork");
  assert.equal(typeof fork.entryId, "string");
  const d = await run(ctx, p4);
  assert.equal(d.done.result.reason, "completed");
  expectClean(ctx.replay);
});

test("deltas are Pi's own events untouched (only agent_end loses its message list)", async () => {
  const ctx = await ready("simple");
  await open(ctx);
  const r = await run(ctx, "Respond with the following text: fixture simple ok");
  const wire = ctx.replay.procs;
  assert.equal(wire.length, 1);
  const first = r.deltas.find((u) => u.type === "message_start" && u.message.role === "user");
  assert.deepEqual(first.message.content, [{ type: "text", text: "Respond with the following text: fixture simple ok" }]);
  for (const u of r.deltas.filter((x) => x.type === "message_update")) assert.equal(typeof u.assistantMessageEvent.type, "string");
});
