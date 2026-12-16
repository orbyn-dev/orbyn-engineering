// Driven by T3 Code codex_transcript.ndjson recordings (MIT, Copyright (c) 2026 T3 Tools Inc.,
// commit 9168ca73d02003557725430b515b44e1551544af; see test/fixtures/NOTICE) and by synthetic
// data shaped like T3's CodexTurnTokenUsage, codexUsageLimits and model/list tests.
import assert from "node:assert/strict";
import { test } from "node:test";
import { SDK_VERSION } from "../../src/families/codex.mjs";
import { replayCodex } from "./replayCodex.mjs";
import { handshake, settle } from "../support/harness.mjs";
import { assertAsking, basicEngine, boot, fakeServer, fixture, open, ready, runs, send } from "./codexHelpers.mjs";

test("hello names the codex family, the pinned app-server version and the requests it implements", async () => {
  const fake = fakeServer(basicEngine);
  const h = boot({ spawn: fake.spawn });
  const hello = await h.next((frame) => frame.type === "hello");
  assert.equal(hello.family, "codex");
  assert.equal(hello.sdk.name, "codex app-server");
  assert.equal(hello.sdk.version, SDK_VERSION);
  assert.equal(SDK_VERSION, "0.156.1");
  assert.deepEqual(hello.capabilities, ["steer", "fork", "rollback", "models", "usage", "readHistory", "backgroundReport"]);
});

test("simple: thread/start, one turn, deltas, usage and exactly one runDone", async () => {
  const { replay, h, opened } = await ready("simple");
  assert.equal(opened.result.engineSessionId, replay.sessionId());
  const accepted = await send(h, replay, 0);
  assert.equal(accepted.result.engineSessionId, replay.sessionId());
  assert.ok(accepted.result.turnId);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.equal(done.ok, true);
  assert.equal(done.result.reason, "completed");
  assert.equal(done.result.threadDisposition, "reusable");
  assert.ok(done.result.usage.inputTokens > 0);
  assert.ok(h.all.some((frame) => frame.type === "delta" && frame.sendId === 3 && frame.update.method === "item/agentMessage/delta"));
  assertAsking(replay);
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("multi_turn: two sends on one thread, one runDone each", async () => {
  const { replay, h } = await ready("multi_turn");
  await send(h, replay, 0, 3);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  await send(h, replay, 1, 4);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 4)).result.reason, "completed");
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.equal(runs(h, 4).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("message_steering: steer reaches turn/steer and is accepted", async () => {
  const { replay, h } = await ready("message_steering");
  await send(h, replay, 0);
  h.send({ id: 4, type: "steer", sendId: 3, messageId: "m1", text: "Actually, respond with exactly: steering fixture observed" });
  const steered = await h.next((frame) => frame.id === 4);
  assert.deepEqual(steered.result, { outcome: "accepted", messageId: "m1" });
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("queued_turn: a second send starts after the first run ends", async () => {
  const { replay, h } = await ready("queued_turn");
  await send(h, replay, 0, 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  await send(h, replay, 1, 4);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 4)).result.reason, "completed");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("turn_interrupt: cancel sends turn/interrupt and ends the run cancelled, once", async () => {
  const { replay, h } = await ready("turn_interrupt");
  await send(h, replay, 0);
  h.send({ id: 4, type: "cancel", sendId: 3 });
  assert.deepEqual((await h.next((frame) => frame.id === 4)).result, { cancelled: true });
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.equal(done.ok, true);
  assert.equal(done.result.reason, "cancelled");
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("turn_interrupt_mid_tool: cancel mid command streams deltas and ends cancelled", async () => {
  const { replay, h } = await ready("turn_interrupt_mid_tool");
  await send(h, replay, 0);
  await h.next((frame) => frame.type === "delta" && frame.update.method === "item/started" && frame.update.params?.item?.type === "commandExecution");
  h.send({ id: 4, type: "cancel", sendId: 3 });
  assert.deepEqual((await h.next((frame) => frame.id === 4)).result, { cancelled: true });
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "cancelled");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("tool_call_read_only_on_request: the ask is a permission frame and allow is once-only", async () => {
  const { replay, h } = await ready("tool_call_read_only_on_request");
  await send(h, replay, 0);
  const ask = await h.next((frame) => frame.type === "permission" && frame.sendId === 3);
  assert.equal(ask.tool, "command");
  assert.match(ask.input.command, /codex-probe-write-action/);
  h.send({ id: 4, type: "respond", requestId: ask.requestId, decision: { behavior: "allow" } });
  assert.deepEqual((await h.next((frame) => frame.id === 4)).result, null);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  const replies = replay.outbound.filter((frame) => frame.method === undefined && frame.result);
  assert.deepEqual(replies.map((frame) => frame.result.decision), ["accept"]);
  assert.ok(!JSON.stringify(replies).includes("acceptForSession"));
  assertAsking(replay);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("tool_call_restricted_granular: deny answers decline and the turn continues", async () => {
  const { replay, h } = await ready("tool_call_restricted_granular");
  await send(h, replay, 0);
  const ask = await h.next((frame) => frame.type === "permission");
  assert.equal(ask.tool, "fileChange");
  h.send({ id: 4, type: "respond", requestId: ask.requestId, decision: { behavior: "deny", message: "no" } });
  await h.next((frame) => frame.id === 4);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  const reply = replay.outbound.find((frame) => frame.method === undefined && frame.result);
  assert.equal(reply.result.decision, "decline");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("tool_call_workspace_never: the recorded never/full-access values are replaced by asking one", async () => {
  const { replay, h } = await ready("tool_call_workspace_never");
  await send(h, replay, 0);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  assertAsking(replay);
  assert.ok(!JSON.stringify(replay.outbound).includes('"never"'));
  assert.ok(!JSON.stringify(replay.outbound).includes("dangerFullAccess"));
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("command_output_streaming: command output notifications pass through as deltas", async () => {
  const { replay, h } = await ready("command_output_streaming");
  await send(h, replay, 0);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  assert.ok(h.all.some((frame) => frame.type === "delta" && frame.update.method === "item/commandExecution/outputDelta"));
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("plan_questions: requestUserInput is a question frame answered by question text", async () => {
  const { replay, h } = await ready("plan_questions");
  await send(h, replay, 0);
  const question = await h.next((frame) => frame.type === "question" && frame.sendId === 3);
  assert.equal(question.tool, "request_user_input");
  assert.equal(question.input.questions[0].id, "schema_preference");
  h.send({ id: 4, type: "respond", requestId: question.requestId, decision: { answers: { "Should this fixture prefer strict schemas or UI flexibility?": "Strict schemas (Recommended)" } } });
  assert.equal((await h.next((frame) => frame.id === 4)).ok, true);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  const reply = replay.outbound.find((frame) => frame.method === undefined && frame.result);
  assert.deepEqual(reply.result.answers, { schema_preference: { answers: ["Strict schemas (Recommended)"] } });
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("proposed_plan: plan deltas pass through and the run completes", async () => {
  const { replay, h } = await ready("proposed_plan");
  await send(h, replay, 0);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  assert.ok(h.all.some((frame) => frame.type === "delta" && frame.update.method === "item/plan/delta"));
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("todo_list: turn/plan/updated passes through and the run completes", async () => {
  const { replay, h } = await ready("todo_list");
  await send(h, replay, 0);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  assert.ok(h.all.some((frame) => frame.type === "delta" && frame.update.method === "turn/plan/updated"));
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("web_search: a webSearch item passes through untouched", async () => {
  const { replay, h } = await ready("web_search");
  await send(h, replay, 0);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  const searched = h.all.find((frame) => frame.type === "delta" && frame.update.method === "item/completed" && frame.update.params?.item?.type === "webSearch");
  assert.ok(searched, "webSearch item/completed");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("provider_thread_resume: close the process, resume by thread id in a new app-server", async () => {
  const { replay, h } = await ready("provider_thread_resume");
  const sessionId = replay.sessionId();
  await send(h, replay, 0, 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  h.send({ id: 4, type: "closeSession", sessionId: "s" });
  assert.equal((await h.next((frame) => frame.id === 4)).ok, true);
  await settle();
  assert.equal(replay.closed(), true, "the first app-server was shut down");
  h.send({ id: 5, type: "open", operation: "resume", sessionId: "s", engineSessionId: sessionId, cwd: "/work", options: { model: replay.model() } });
  const resumed = await h.next((frame) => frame.id === 5);
  assert.equal(resumed.ok, true, JSON.stringify(resumed));
  assert.deepEqual(resumed.result, { engineSessionId: sessionId });
  await send(h, replay, 1, 6);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 6)).result.reason, "completed");
  assert.equal(replay.spawns.length, 2);
  assert.ok(replay.methods().includes("thread/resume"));
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("thread_fork_native_prior_turn: fork at the earlier turn through thread/fork, then start a turn on the fork", async () => {
  const { replay, h } = await ready("thread_fork_native_prior_turn");
  const first = await send(h, replay, 0, 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  await send(h, replay, 1, 4);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 4);
  h.send({ id: 5, type: "open", operation: "fork", sessionId: "f", engineSessionId: replay.sessionId(), cwd: "/work", options: { model: replay.model(), atTurn: first.result.turnId } });
  const forked = await h.next((frame) => frame.id === 5);
  assert.equal(forked.ok, true, JSON.stringify(forked));
  assert.ok(forked.result.engineSessionId);
  h.send({ id: 6, type: "send", sessionId: "f", message: replay.promptTexts()[2] });
  assert.equal((await h.next((frame) => frame.id === 6)).ok, true);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 6)).result.reason, "completed");
  assert.ok(replay.outbound.some((frame) => frame.method === "thread/fork" && frame.params.lastTurnId === first.result.turnId));
  assert.equal(replay.spawns.length, 1, "the fork stays in the same app-server");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("thread_rollback: rollback keeps toTurn, reverts later turns, then the thread continues", async () => {
  const { replay, h } = await ready("thread_rollback");
  const first = await send(h, replay, 0, 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  const second = await send(h, replay, 1, 4);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 4);
  // toTurn is kept; the recording reverts the one turn after it.
  h.send({ id: 5, type: "rollback", sessionId: "s", toTurn: first.result.turnId });
  assert.deepEqual((await h.next((frame) => frame.id === 5)).result, { ok: true });
  await send(h, replay, 2, 6);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 6)).result.reason, "completed");
  assert.ok(replay.outbound.some((frame) => frame.method === "thread/revert" && frame.params.beforeTurnId === second.result.turnId));
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("thread_rollback_after_restart: resume, load on demand, revert, reload, then continue", async () => {
  const { replay, h } = await ready("thread_rollback_after_restart");
  const sessionId = replay.sessionId();
  const first = await send(h, replay, 0, 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  const second = await send(h, replay, 1, 4);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 4);
  h.send({ id: 5, type: "closeSession", sessionId: "s" });
  await h.next((frame) => frame.id === 5);
  await settle();
  h.send({ id: 6, type: "open", operation: "resume", sessionId: "s", engineSessionId: sessionId, cwd: "/work", options: { model: replay.model() } });
  assert.equal((await h.next((frame) => frame.id === 6)).ok, true);
  h.send({ id: 7, type: "rollback", sessionId: "s", toTurn: first.result.turnId });
  assert.deepEqual((await h.next((frame) => frame.id === 7)).result, { ok: true });
  await send(h, replay, 2, 8);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 8)).result.reason, "completed");
  assert.ok(replay.outbound.some((frame) => frame.method === "thread/revert" && frame.params.beforeTurnId === second.result.turnId));
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("thread_rollback_to_stopped_turn: an interrupted turn is a rollback target", async () => {
  const { replay, h } = await ready("thread_rollback_to_stopped_turn");
  await send(h, replay, 0, 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  const stopped = await send(h, replay, 1, 4);
  h.send({ id: 5, type: "cancel", sendId: 4 });
  assert.deepEqual((await h.next((frame) => frame.id === 5)).result, { cancelled: true });
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 4)).result.reason, "cancelled");
  const after = await send(h, replay, 2, 6);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 6);
  // toTurn is kept: rolling back to the stopped turn reverts the completed turn after it.
  h.send({ id: 7, type: "rollback", sessionId: "s", toTurn: stopped.result.turnId });
  assert.deepEqual((await h.next((frame) => frame.id === 7)).result, { ok: true });
  await send(h, replay, 3, 8);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 8)).result.reason, "completed");
  assert.ok(replay.outbound.some((frame) => frame.method === "thread/revert" && frame.params.beforeTurnId === after.result.turnId));
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("subagent: child threads are background frames and one runDone follows the parent's turn", async () => {
  const { replay, h } = await ready("subagent");
  await send(h, replay, 0);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.equal(done.result.reason, "completed");
  const started = h.all.filter((frame) => frame.type === "background" && frame.event.type === "started");
  const ended = h.all.filter((frame) => frame.type === "background" && frame.event.type === "ended");
  assert.ok(started.length > 0, "background started");
  assert.ok(ended.length > 0, "background ended");
  assert.ok(started.every((frame) => frame.event.kind === "agent"));
  assert.ok(started.every((frame) => typeof frame.event.id === "string" && frame.event.id.length > 0));
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("subagent_continue: a second root turn resumes the same child and each turn ends once", async () => {
  const { replay, h } = await ready("subagent_continue");
  await send(h, replay, 0, 3);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  await send(h, replay, 1, 4);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 4)).result.reason, "completed");
  assert.ok(h.all.some((frame) => frame.type === "background" && frame.event.type === "started"));
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.equal(runs(h, 4).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("subagent_v2: multi-agent v2 activity is reported and the run ends once", async () => {
  const { replay, h } = await ready("subagent_v2");
  await send(h, replay, 0);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  assert.ok(h.all.some((frame) => frame.type === "background" && frame.event.type === "started" && frame.event.kind === "agent"));
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("subagent_v2_approval: a subagent's approval reaches the run as a permission frame", async () => {
  const { replay, h } = await ready("subagent_v2_approval");
  await send(h, replay, 0);
  const ask = await h.next((frame) => frame.type === "permission" && frame.sendId === 3);
  assert.equal(ask.tool, "command");
  h.send({ id: 4, type: "respond", requestId: ask.requestId, decision: { behavior: "allow" } });
  assert.equal((await h.next((frame) => frame.id === 4)).ok, true);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("subagent_v2_nested: a chain of agents is reported and the run ends once", async () => {
  const { replay, h } = await ready("subagent_v2_nested");
  await send(h, replay, 0);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  const ids = new Set(h.all.filter((frame) => frame.type === "background" && frame.event.type === "started").map((frame) => frame.event.id));
  assert.ok(ids.size >= 3, "three agents reported");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("subagent_v2_nested_approval: a nested agent's approval is answered on the parent run", async () => {
  const { replay, h } = await ready("subagent_v2_nested_approval");
  await send(h, replay, 0);
  const ask = await h.next((frame) => frame.type === "permission" && frame.sendId === 3);
  h.send({ id: 4, type: "respond", requestId: ask.requestId, decision: { behavior: "allow" } });
  await h.next((frame) => frame.id === 4);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("thread_merge_back_siblings: forks and the source share one app-server and each turn ends once", async () => {
  const { replay, h } = await ready("thread_merge_back_siblings");
  const first = await send(h, replay, 0, 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  for (const [id, session, prompt, sendId] of [[4, "f1", 1, 5], [6, "f2", 2, 7]]) {
    h.send({ id, type: "open", operation: "fork", sessionId: session, engineSessionId: replay.sessionId(), cwd: "/work", options: { model: replay.model(), atTurn: first.result.turnId } });
    assert.equal((await h.next((frame) => frame.id === id)).ok, true);
    h.send({ id: sendId, type: "send", sessionId: session, message: replay.promptTexts()[prompt] });
    assert.equal((await h.next((frame) => frame.id === sendId)).ok, true);
    assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === sendId)).result.reason, "completed");
  }
  for (const [index, id] of [3, 4, 5].entries()) {
    h.send({ id: 8 + index, type: "send", sessionId: "s", message: replay.promptTexts()[index + 3] });
    assert.equal((await h.next((frame) => frame.id === 8 + index)).ok, true);
    assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 8 + index)).result.reason, "completed");
  }
  assert.equal(replay.spawns.length, 1, "all threads stay in one app-server");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("delegated_task_status: another thread's turns never end the parent run", async () => {
  const { replay, h } = await ready("delegated_task_status");
  await send(h, replay, 0);
  await settle(50);
  assert.equal(runs(h, 3).length, 0, "the parent turn is still open");
  assert.ok(h.all.some((frame) => frame.type === "delta" && frame.update.method === "turn/completed"));
  h.send({ id: 4, type: "cancel", sendId: 3 });
  assert.deepEqual((await h.next((frame) => frame.id === 4)).result, { cancelled: true });
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.equal(done.result.reason, "cancelled");
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.deepEqual(replay.failures, []);
});

test("codex_model_reroute: model/rerouted passes through and the next turn still completes", async () => {
  const { replay, h } = await ready("codex_model_reroute");
  await send(h, replay, 0, 3);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 3)).result.reason, "completed");
  assert.ok(h.all.some((frame) => frame.type === "delta" && frame.update.method === "model/rerouted"));
  await send(h, replay, 1, 4);
  assert.equal((await h.next((frame) => frame.type === "runDone" && frame.sendId === 4)).result.reason, "completed");
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

