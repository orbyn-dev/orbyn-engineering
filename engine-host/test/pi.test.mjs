import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { PassThrough } from "node:stream";
import { createInterface } from "node:readline";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { AsyncQueue } from "../src/asyncQueue.mjs";
import { checkLaunchArgs, parseCompactCommand, piFamily, piLaunch, recordFramer, resolveModelSlug, SDK_VERSION } from "../src/families/pi.mjs";
import { runHost } from "../src/host.mjs";
import { extraArgs, replayPi } from "./replayPi.mjs";

const fixture = (n) => fileURLToPath(new URL(`./fixtures/pi/${n}.ndjson`, import.meta.url));
const MODEL = "openrouter/deepseek/deepseek-v4-flash";

/** A real extension file in a fresh folder, with the sha-256 the core would pass beside it. */
function makeExtension(text = "export default function (pi) {}\n") {
  const dir = mkdtempSync(join(tmpdir(), "pi-ext-"));
  const path = join(dir, "orbyn.mjs");
  writeFileSync(path, text);
  return { dir, path, sha256: createHash("sha256").update(text).digest("hex") };
}

function boot({ spawn, ...familyOptions }) {
  const input = new PassThrough();
  const output = new PassThrough();
  const all = [];
  const waiters = [];
  createInterface({ input: output }).on("line", (line) => {
    all.push(JSON.parse(line));
    for (const w of [...waiters]) w();
  });
  runHost({ family: piFamily({ spawn, ...familyOptions }), input, output });
  // A frame can depend on a timer the host unrefs (the settle fallback after agent_end, the cancel grace):
  // a sidecar must be able to exit when it is idle, so those timers never hold the loop open. A test that
  // awaits such a frame would let the loop drain and Node would cancel the test ("Promise resolution is
  // still pending but the event loop has already resolved") instead of reporting a verdict. Hold the loop
  // open while waiting, and fail with a message when the frame never comes rather than hanging.
  const until = (pred, timeoutMs = 60_000) =>
    new Promise((resolve, reject) => {
      let deadline = null;
      function stop() {
        if (deadline !== null) {
          clearTimeout(deadline);
          deadline = null;
        }
        const at = waiters.indexOf(check);
        if (at >= 0) waiters.splice(at, 1);
      }
      function check() {
        const found = all.find(pred);
        if (found === undefined) return false;
        stop();
        resolve(found);
        return true;
      }
      if (!check()) {
        deadline = setTimeout(() => {
          stop();
          reject(new Error(`timed out after ${timeoutMs}ms waiting for expected frame`));
        }, timeoutMs);
        waiters.push(check);
      }
    });
  const send = (f) => input.write(`${JSON.stringify(f)}\n`);
  let id = 1;
  /** One request and its response frame. */
  const request = async (frame) => {
    const n = ++id;
    send({ id: n, ...frame });
    return until((f) => f.type === "response" && f.id === n);
  };
  return { all, until, send, request, nextId: () => ++id };
}

async function ready(source, familyOptions = {}) {
  const replay = typeof source === "string" ? replayPi(fixture(source)) : source;
  const h = boot({ spawn: replay.spawn, ...familyOptions });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  return { replay, h, name: typeof source === "string" ? source : undefined };
}

/** Opens a session the way the core would: the model and thinking level asked for, the recording's other launch arguments. */
async function open(ctx, { sessionId = "s", operation = "create", engineSessionId, processIndex = 1 } = {}) {
  const res = await ctx.h.request({
    type: "open",
    operation,
    sessionId,
    ...(engineSessionId === undefined ? {} : { engineSessionId }),
    cwd: "/work",
    options: { model: MODEL, effort: "high", args: extraArgs(fixture(ctx.name), processIndex) },
  });
  assert.equal(res.ok, true, JSON.stringify(res));
  return res.result.engineSessionId;
}

/** Sends one message and waits for its run to end; returns what the run produced. */
async function run(ctx, text, sessionId = "s") {
  const id = ctx.h.nextId();
  ctx.h.send({ id, type: "send", sessionId, message: { text } });
  const accepted = await ctx.h.until((f) => f.type === "response" && f.id === id);
  assert.equal(accepted.ok, true, JSON.stringify(accepted));
  const done = await ctx.h.until((f) => f.type === "runDone" && f.sendId === id);
  return summary(ctx.h, id, accepted, done);
}

function summary(h, sendId, accepted, done) {
  const frames = h.all.filter((f) => f.sendId === sendId);
  const deltas = frames.filter((f) => f.type === "delta").map((f) => f.update);
  const text = (kind) =>
    deltas
      .filter((u) => u.type === "message_update" && u.assistantMessageEvent?.type === kind)
      .map((u) => u.assistantMessageEvent.delta)
      .join("");
  return {
    sendId,
    accepted,
    done,
    deltas,
    frames,
    text: text("text_delta"),
    thinking: text("thinking_delta"),
    turnId: frames.find((f) => f.type === "session")?.turnId,
    runDones: h.all.filter((f) => f.type === "runDone" && f.sendId === sendId),
  };
}

const settleMs = (ms = 30) => new Promise((r) => setTimeout(r, ms));

function expectClean(replay) {
  assert.deepEqual(replay.failures, [], "every command matches its recording");
  assert.deepEqual(replay.unmatched, [], "no command the recording never made");
  assert.deepEqual(replay.remaining(), [], "every recorded prompt, abort, compact and fork was written");
}

test("hello names the family and the requests it implements; there is no permission request to make", async () => {
  const { h } = await ready("simple").then((c) => ({ h: c.h }));
  const hello = h.all.find((f) => f.type === "hello");
  assert.equal(hello.family, "pi");
  assert.equal(hello.sdk.name, "pi --mode rpc");
  assert.equal(hello.sdk.version, SDK_VERSION);
  assert.deepEqual(hello.capabilities, ["steer", "fork", "rollback", "models", "usage", "readHistory"]);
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
  assert.deepEqual(r.done.result.usage, { inputTokens: 1786, outputTokens: 28, cachedInputTokens: 0, reasoningTokens: 22, contextWindow: 1048576 });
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

// ---- synthetic Pi: cases the recordings do not hold ---------------------------------------------------------------------

/** A scripted Pi: `script(frame, pi)` answers each command; `pi.push(record)` writes a line, `pi.ok(frame, data)` answers one. */
function scriptedPi(script) {
  const incoming = new AsyncQueue();
  let exitOk;
  const exited = new Promise((r) => (exitOk = r));
  const writes = [];
  const pi = {
    stdout: incoming,
    exited,
    writes,
    closed: false,
    push: (record) => incoming.push(`${typeof record === "string" ? record : JSON.stringify(record)}\n`),
    ok: (frame, data) => pi.push({ type: "response", id: frame.id, command: frame.type, success: true, ...(data === undefined ? {} : { data }) }),
    fail: (frame, error) => pi.push({ type: "response", id: frame.id, command: frame.type, success: false, error }),
    // Real Pi 0.73.1 answers a command it does not know without an id: `{type, command, success: false, error}`.
    failUnknown: (frame) => pi.push({ type: "response", command: frame.type, success: false, error: `Unknown command: ${frame.type}` }),
    write(text) {
      for (const line of text.split("\n")) {
        if (!line.trim()) continue;
        const frame = JSON.parse(line);
        writes.push(frame);
        script(frame, pi);
      }
      return true;
    },
    async kill() {
      pi.closed = true;
      incoming.close();
      exitOk({ code: 0, signal: null });
      return exited;
    },
    die: () => {
      incoming.close();
      exitOk({ code: 1, signal: null });
    },
  };
  return pi;
}

const MODEL_STATE = { provider: "openrouter", id: "deepseek/deepseek-v4-flash" };
const idleState = (extra = {}) => ({ model: MODEL_STATE, thinkingLevel: "high", isStreaming: false, isCompacting: false, sessionFile: "/s/1.jsonl", pendingMessageCount: 0, ...extra });

/** The commands every session starts with, answered; the rest goes to `rest`. */
const piFor = (rest, { state = idleState(), entries = { entries: [], leafId: "e0" } } = {}) =>
  scriptedPi((frame, pi) => {
    if (frame.type === "get_state") return pi.ok(frame, typeof state === "function" ? state() : state);
    if (frame.type === "get_entries" && entries !== null) return pi.ok(frame, entries);
    return rest(frame, pi);
  });

async function synth(rest, options = {}, openOptions = {}, familyOptions = {}) {
  const pi = piFor(rest, options);
  const h = boot({ spawn: () => pi, ...familyOptions });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/work", options: openOptions });
  return { pi, h, res };
}

const user = (id, parentId) => ({ type: "message", id, parentId, message: { role: "user", content: [{ type: "text", text: id }] } });
const startRun = (frame, pi) => {
  pi.ok(frame, { disposition: "started" });
  pi.push({ type: "agent_start" });
};
const endRun = (pi, message = { role: "assistant", content: [], usage: { input: 10, output: 2, cacheRead: 1, reasoning: 0 }, stopReason: "stop" }) => {
  pi.push({ type: "message_end", message });
  pi.push({ type: "agent_end", messages: [message] });
  pi.push({ type: "agent_settled" });
};

test("model and thinking level: set_model is sent with the provider and id Pi reported, and the thinking level is set after it", async () => {
  const { pi, res } = await synth(
    (frame, p) => {
      if (frame.type === "get_available_models") return p.ok(frame, { models: [{ provider: "openrouter/eu", id: "x/y" }, { provider: "other", id: "m" }] });
      if (frame.type === "set_model" || frame.type === "set_thinking_level") return p.ok(frame, {});
    },
    {},
    { model: "openrouter/eu/x/y", effort: "low" },
  );
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(
    pi.writes.map(({ id, ...f }) => f).filter((f) => f.type === "set_model" || f.type === "set_thinking_level"),
    [
      { type: "set_model", provider: "openrouter/eu", modelId: "x/y" },
      { type: "set_thinking_level", level: "low" },
    ],
  );
});

test("a model or thinking level that already matches Pi's live state is not set again", async () => {
  const { pi, res } = await synth(() => assert.fail("no other command"), {}, { model: `${MODEL_STATE.provider}/${MODEL_STATE.id}`, effort: "high" });
  assert.equal(res.ok, true);
  assert.deepEqual(pi.writes.map((f) => f.type), ["get_state", "get_entries"]);
});

test("a thinking level Pi does not have is refused before anything is sent to it", async () => {
  const { res, pi } = await synth(() => {}, {}, { effort: "turbo" });
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.kind, "invalid_request");
  assert.equal(pi.closed, true, "the process is stopped when open fails");
});

test("extension dialogs are cancelled and never confirmed; a notify during a run is shown as a delta", async () => {
  let acks = 0;
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") {
      acks += 1;
      startRun(frame, p);
      p.push({ type: "extension_ui_request", id: "ui-1", method: "confirm", title: "Run rm -rf?", message: "x" });
      p.push({ type: "extension_ui_request", id: "ui-2", method: "select", title: "Pick", options: ["a"] });
      p.push({ type: "extension_ui_request", id: "ui-3", method: "notify", message: "hello", notifyType: "info" });
      p.push({ type: "extension_ui_request", id: "ui-4", method: "setStatus", statusKey: "k", statusText: "t" });
      endRun(p);
    }
  });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "completed");
  assert.equal(acks, 1);
  assert.deepEqual(
    pi.writes.filter((f) => f.type === "extension_ui_response"),
    [
      { type: "extension_ui_response", id: "ui-1", cancelled: true },
      { type: "extension_ui_response", id: "ui-2", cancelled: true },
    ],
  );
  const notices = h.all.filter((f) => f.type === "delta" && f.update.type === "extension_ui_request");
  assert.deepEqual(notices.map((f) => f.update.method), ["notify"]);
  assert.ok(!h.all.some((f) => f.type === "permission" || f.type === "question"));
});

test("a prompt answered without an id still settles its request (Pi's reply is matched to the oldest prompt)", async () => {
  const { h } = await synth((frame, p) => {
    if (frame.type === "prompt") {
      p.push({ type: "response", command: "prompt", success: true, data: { disposition: "started" } });
      p.push({ type: "agent_start" });
      endRun(p);
    }
  });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  assert.equal((await h.until((f) => f.type === "runDone" && f.sendId === id)).result.reason, "completed");
});

test("a prompt Pi refuses fails the send, starts no run, and leaves the session usable", async () => {
  let refuse = true;
  const { h } = await synth((frame, p) => {
    if (frame.type !== "prompt") return;
    if (refuse) return p.fail(frame, "Agent is compacting");
    startRun(frame, p);
    endRun(p);
  });
  const bad = await h.request({ type: "send", sessionId: "s", message: "go" });
  assert.equal(bad.ok, false);
  assert.match(bad.error.cause.message, /Agent is compacting/);
  assert.ok(!h.all.some((f) => f.type === "runDone"));
  refuse = false;
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  assert.equal((await h.until((f) => f.type === "runDone" && f.sendId === id)).result.reason, "completed");
});

test("a model error ends the run failed with the engine's message and kind; a later successful auto-retry clears it", async () => {
  const errored = { role: "assistant", content: [], stopReason: "error", errorMessage: "429 rate limit exceeded", usage: { input: 3, output: 0 } };
  let mode = "fail";
  const { h } = await synth((frame, p) => {
    if (frame.type !== "prompt") return;
    startRun(frame, p);
    if (mode === "fail") return endRun(p, errored);
    p.push({ type: "message_end", message: errored });
    p.push({ type: "auto_retry_start", attempt: 1, maxAttempts: 2, delayMs: 10, errorMessage: "429" });
    p.push({ type: "auto_retry_end", success: true, attempt: 1 });
    endRun(p);
  });
  const a = h.nextId();
  h.send({ id: a, type: "send", sessionId: "s", message: "go" });
  const failed = await h.until((f) => f.type === "runDone" && f.sendId === a);
  assert.equal(failed.ok, false);
  assert.equal(failed.result.reason, "failed");
  assert.equal(failed.error.cause.kind, "rate_limit");
  assert.deepEqual(failed.result.retry, { why: "rate_limit" });
  assert.equal(failed.error.cause.message, "429 rate limit exceeded");
  mode = "retry";
  const b = h.nextId();
  h.send({ id: b, type: "send", sessionId: "s", message: "go" });
  const recovered = await h.until((f) => f.type === "runDone" && f.sendId === b);
  assert.equal(recovered.ok, true);
  assert.equal(recovered.result.reason, "completed");
});

test("Pi aborting on its own ends the run cancelled; a handled extension command ends it without any agent run", async () => {
  let n = 0;
  const { h } = await synth((frame, p) => {
    if (frame.type !== "prompt") return;
    n += 1;
    if (n === 1) {
      startRun(frame, p);
      p.push({ type: "agent_settled", aborted: true });
    } else p.ok(frame, { disposition: "handled" });
  });
  const a = h.nextId();
  h.send({ id: a, type: "send", sessionId: "s", message: "go" });
  assert.equal((await h.until((f) => f.type === "runDone" && f.sendId === a)).result.reason, "cancelled");
  const b = h.nextId();
  h.send({ id: b, type: "send", sessionId: "s", message: "/some-extension-command" });
  const handled = await h.until((f) => f.type === "runDone" && f.sendId === b);
  assert.equal(handled.result.reason, "completed");
});

test("the run stays open while Pi says it is still busy after agent_settled", async () => {
  let probes = 0;
  const { h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "agent_settled" });
      }
    },
    { state: () => (++probes === 1 ? idleState({ isStreaming: true }) : idleState()) },
  );
  // probe 1 is open's own get_state (idle); the settle probes after it are 2, 3...
  probes = 0;
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  await settleMs(60);
  assert.ok(!h.all.some((f) => f.type === "runDone" && f.sendId === id), "busy: not done yet");
});

test("a Pi that sends agent_end but never agent_settled (real 0.73.1) still ends the run, after the idle probe", async () => {
  const { h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "agent_end", messages: [] });
      }
    },
    {},
    {},
    { settleFallbackMs: 20 },
  );
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "completed");
});

test("agent_end followed by more agent work (agent_start) does not end the run early", async () => {
  const { h, pi } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "agent_end", messages: [] });
      }
    },
    {},
    {},
    { settleFallbackMs: 60 },
  );
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  await settleMs(20);
  pi.push({ type: "agent_start" });
  await settleMs(120);
  assert.ok(!h.all.some((f) => f.type === "runDone" && f.sendId === id), "a new agent_start cancels the pending settle");
});

test("Pi starting agent work on its own, outside a run, stops the session", async () => {
  const { pi, h } = await synth(() => {});
  pi.push({ type: "agent_start" });
  await settleMs();
  assert.equal(pi.closed, true);
  const res = await h.request({ type: "send", sessionId: "s", message: "go" });
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.kind, "session_lost");
});

test("Pi dying mid-run ends the run once as failed with a broken thread", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") startRun(frame, p);
  });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  await h.until((f) => f.type === "delta" && f.sendId === id);
  pi.die();
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  await settleMs();
  assert.equal(h.all.filter((f) => f.type === "runDone" && f.sendId === id).length, 1);
  assert.equal(done.ok, false);
  assert.equal(done.result.reason, "failed");
  assert.equal(done.result.threadDisposition, "broken");
});

test("a Pi that never answers the idle probe fails the run and is stopped", async () => {
  let probes = 0;
  const { pi, h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "agent_settled" });
      }
    },
    { state: () => idleState() },
    {},
    { probeTimeoutMs: 20 },
  );
  // From now on get_state is never answered.
  const original = pi.write.bind(pi);
  pi.write = (text) => {
    const frame = JSON.parse(text);
    if (frame.type === "get_state") return void (probes += 1) || true;
    return original(text);
  };
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "failed");
  assert.equal(done.result.threadDisposition, "broken");
  assert.equal(probes, 3);
  assert.equal(pi.closed, true);
});

test("cancel falls back after the grace if Pi never settles, and closeSession stops the process", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") startRun(frame, p);
    if (frame.type === "clear_queue") p.ok(frame, { steering: [], followUp: [] });
    if (frame.type === "abort") p.ok(frame);
  }, {}, {}, { cancelGraceMs: 30 });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  await h.until((f) => f.type === "delta" && f.sendId === id);
  const cancel = h.request({ type: "cancel", sendId: id });
  assert.deepEqual((await cancel).result, { cancelled: true });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "cancelled");
  await h.request({ type: "closeSession", sessionId: "s" });
  assert.equal(pi.closed, true);
});

test("cancelling a compaction stops Pi and marks the thread broken so the core reopens it", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "compact") p.push({ type: "compaction_start", reason: "manual" });
  });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "/compact" });
  await h.until((f) => f.type === "delta" && f.update.type === "compaction_start");
  assert.deepEqual((await h.request({ type: "cancel", sendId: id })).result, { cancelled: true });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "cancelled");
  assert.equal(done.result.threadDisposition, "broken");
  assert.equal(pi.closed, true);
});

test("a rollback Pi's extension cancels is reported not ok and changes nothing", async () => {
  const { h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        endRun(p);
      }
      if (frame.type === "fork") p.ok(frame, { cancelled: true });
    },
    { entries: { entries: [user("u1", null), user("u2", "u1")], leafId: "u2" } },
  );
  // opened on a session with two earlier user messages: each counts as a turn
  const rolled = await h.request({ type: "rollback", sessionId: "s", toTurn: "u1" });
  assert.deepEqual(rolled.result, { ok: false });
});

test("rebuilt turns follow the active branch only: a user message on an abandoned branch is not a turn", async () => {
  const entries = { entries: [user("u1", null), user("old", "u1"), user("u2", "u1"), user("u3", "u2")], leafId: "u3" };
  const { pi, h } = await synth(
    (frame, p) => {
      if (frame.type === "fork") p.ok(frame, { cancelled: false });
    },
    { entries },
  );
  const rolled = await h.request({ type: "rollback", sessionId: "s", toTurn: "u1" });
  assert.equal(rolled.ok, true, JSON.stringify(rolled));
  assert.deepEqual(pi.writes.filter((f) => f.type === "fork").map(({ id, ...f }) => f), [{ type: "fork", entryId: "u2" }]);
});

test("rollback with beforeTurn verifies the turn, forks before it, updates engineSessionId/leaf/turns, and rejects unknown or conflicting turns", async () => {
  const initialEntries = { entries: [user("u1", null), user("u2", "u1"), user("u3", "u2")], leafId: "u3" };
  const rolledEntries = { entries: [user("u1", null), user("u2", "u1")], leafId: "u2" };
  let step = 0;
  const { pi, h } = await synth(
    (frame, p) => {
      if (frame.type === "fork") {
        step += 1;
        p.ok(frame, { cancelled: false });
      }
    },
    {
      state: () => idleState({ sessionFile: step === 0 ? "/s/1.jsonl" : "/s/2.jsonl" }),
      entries: initialEntries,
    },
  );
  // Swap get_entries behavior after fork so the rebuilt branch has only u1, u2.
  const origWrite = pi.write.bind(pi);
  pi.write = (text) => {
    for (const line of text.split("\n")) {
      if (!line.trim()) continue;
      const frame = JSON.parse(line);
      if (frame.type === "get_entries" && step > 0) {
        pi.writes.push(frame);
        pi.ok(frame, rolledEntries);
        return true;
      }
    }
    return origWrite(text);
  };
  const unknown = await h.request({ type: "rollback", sessionId: "s", beforeTurn: "missing" });
  assert.equal(unknown.ok, false);
  assert.equal(unknown.error.cause.kind, "invalid_request");
  const both = await h.request({ type: "rollback", sessionId: "s", toTurn: "u1", beforeTurn: "u2" });
  assert.equal(both.ok, false);
  assert.equal(both.error.cause.kind, "invalid_request");

  const rolled = await h.request({ type: "rollback", sessionId: "s", beforeTurn: "u3" });
  assert.equal(rolled.ok, true, JSON.stringify(rolled));
  assert.deepEqual(rolled.result, { ok: true, engineSessionId: "/s/2.jsonl" });
  assert.deepEqual(pi.writes.filter((f) => f.type === "fork").map(({ id, ...f }) => f), [{ type: "fork", entryId: "u3" }]);

  // u3 was dropped from session.turns so rolling back before u3 again fails UnknownTurn, while u2 is still known.
  const dropped = await h.request({ type: "rollback", sessionId: "s", beforeTurn: "u3" });
  assert.equal(dropped.ok, false);
  assert.equal(dropped.error.cause.name, "UnknownTurn");
  const again = await h.request({ type: "rollback", sessionId: "s", beforeTurn: "u2" });
  assert.equal(again.ok, true, JSON.stringify(again));
  assert.deepEqual(pi.writes.filter((f) => f.type === "fork").map(({ id, ...f }) => f), [{ type: "fork", entryId: "u3" }, { type: "fork", entryId: "u2" }]);
});

test("thread_rollback with beforeTurn: rolling back before the second turn matches rolling back to the first", async () => {
  const ctx = await ready("thread_rollback");
  const original = await open(ctx);
  const [p1, p2, p3] = ctx.replay.promptTexts();
  await run(ctx, p1);
  const b = await run(ctx, p2);
  const rolled = await ctx.h.request({ type: "rollback", sessionId: "s", beforeTurn: b.turnId });
  assert.equal(rolled.ok, true, JSON.stringify(rolled));
  assert.notEqual(rolled.result.engineSessionId, original);
  assert.equal(rolled.result.engineSessionId, "/pi-sessions/session-2.jsonl");
  assert.deepEqual(ctx.replay.commands("fork").map(({ id, ...f }) => f), [{ type: "fork", entryId: b.turnId }]);
  const c = await run(ctx, p3);
  assert.equal(c.done.result.reason, "completed");
  expectClean(ctx.replay);
});

test("resume fails with session_lost when Pi opens another file; fork and unknown requests are unsupported", async () => {
  const pi = piFor(() => {}, { state: idleState({ sessionFile: "/s/other.jsonl" }) });
  const h = boot({ spawn: () => pi });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const resumed = await h.request({ type: "open", operation: "resume", engineSessionId: "/s/1.jsonl", sessionId: "s", cwd: "/work", options: {} });
  assert.equal(resumed.ok, false);
  assert.equal(resumed.error.cause.kind, "session_lost");
  const forked = await h.request({ type: "open", operation: "fork", sessionId: "t", cwd: "/work", options: {} });
  assert.equal(forked.error.cause.kind, "unsupported");
  const noId = await h.request({ type: "open", operation: "resume", sessionId: "t", cwd: "/work", options: {} });
  assert.equal(noId.error.cause.kind, "invalid_request");

  const ok = await synth(() => {});
  const bad = await ok.h.request({ type: "send", sessionId: "s", message: { nope: 1 } });
  assert.equal(bad.error.cause.kind, "invalid_request");
  const unknown = await ok.h.request({ type: "stopTask", sessionId: "s", taskId: "t" });
  assert.equal(unknown.error.cause.name, "UnsupportedRequest");
});

test("respond to a request id the host never asked is ignored", async () => {
  const { h } = await synth(() => {});
  const res = await h.request({ type: "respond", requestId: "p-1", decision: { behavior: "allow" } });
  assert.equal(res.ok, true);
  assert.equal(res.result, null);
});

test("a missing pi binary is PiNotFound", async () => {
  const pi = scriptedPi(() => {});
  const h = boot({
    spawn: () => {
      queueMicrotask(() => pi.pending && 0);
      return Object.assign(pi, { exited: Promise.resolve({ code: null, signal: null, error: Object.assign(new Error("spawn pi ENOENT"), { code: "ENOENT" }) }) });
    },
  });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/work", options: {} });
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.name, "PiNotFound");
});

// ---- launch --------------------------------------------------------------------------------------------------------------

test("launch: --mode rpc first, a resumed file next, then the core's arguments; the confinement prefix and environment apply", async () => {
  const seen = [];
  const pi = piFor(() => {});
  const h = boot({ spawn: (options) => (seen.push(options), pi) });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({
    type: "open",
    operation: "resume",
    engineSessionId: "/s/1.jsonl",
    sessionId: "s",
    cwd: "/work",
    options: { piPath: "/opt/pi", args: ["--provider", "openrouter", "--model", "m", "--no-extensions", "--thinking=high"] },
    confinement: { argvPrefix: ["sandbox-exec", "-p", "profile"], env: { PATH: "/bin", OPENROUTER_API_KEY: "from-core" }, cwd: "/jail" },
  });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.equal(seen[0].command, "sandbox-exec");
  assert.deepEqual(seen[0].args, ["-p", "profile", "/opt/pi", "--mode", "rpc", "--session", "/s/1.jsonl", "--provider", "openrouter", "--model", "m", "--no-extensions", "--thinking", "high"]);
  assert.deepEqual(seen[0].env, { PATH: "/bin", OPENROUTER_API_KEY: "from-core" });
  assert.equal(seen[0].cwd, "/jail");
});

test("launch arguments the host owns are refused: mode, session, extension-free approval, secrets in argv, positional prompts", () => {
  for (const args of [["--mode", "json"], ["--session", "x"], ["--session=x"], ["--no-session"], ["--approve"], ["-a"], ["--api-key", "k"], ["--api-key=k"], ["--print"], ["-p"], ["--continue"], ["--fork"], ["--resume"], ["--", "hello"], ["hello"], ["--provider", "p"], ["--model"], ["-z"]]) {
    assert.throws(() => checkLaunchArgs(args), (e) => e.kind === "invalid_request", JSON.stringify(args));
  }
  assert.throws(() => checkLaunchArgs("--model x"), (e) => e.kind === "invalid_request");
  assert.deepEqual(checkLaunchArgs(undefined), []);
  assert.deepEqual(checkLaunchArgs(["--provider", "p", "--model", "m", "--offline", "--ext-flag", "v", "--bare=1"]), ["--provider", "p", "--model", "m", "--offline", "--ext-flag", "v", "--bare=1"]);
});

// ---- models --------------------------------------------------------------------------------------------------------------

/** The `get_available_models` reply Pi 1.0.0 recorded (T3 Code's `simple` transcript): data for a throwaway Pi. */
const recordedInventory = () => {
  const entry = readFileSync(fixture("simple"), "utf8")
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line))
    .find((e) => e.type === "emit_inbound" && e.frame.command === "get_available_models");
  return entry.frame.data;
};

async function listModels(inventory, request = {}, state = idleState()) {
  const seen = [];
  const pi = scriptedPi((frame, p) => {
    if (frame.type === "get_state") return p.ok(frame, state);
    if (frame.type === "get_available_models") return typeof inventory === "function" ? inventory(frame, p) : p.ok(frame, inventory);
  });
  const h = boot({ spawn: (options) => (seen.push(options), pi) });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({ type: "models", ...request });
  return { res, pi, seen, h };
}

test("models: a throwaway Pi lists what it reports, with the thinking levels the model's map allows, then is stopped", async () => {
  const { res, pi, seen } = await listModels(recordedInventory());
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, {
    models: [
      {
        id: "openrouter/deepseek/deepseek-v4-flash",
        name: "DeepSeek: DeepSeek V4 Flash 0423",
        provider: "openrouter",
        isDefault: true,
        efforts: [
          { id: "off", label: "Off" },
          { id: "high", label: "High", isDefault: true },
          { id: "xhigh", label: "Extra High" },
        ],
        defaultEffort: "high",
      },
    ],
  });
  assert.deepEqual(pi.writes.map((f) => f.type), ["get_state", "get_available_models"]);
  assert.deepEqual(seen[0].args, ["--mode", "rpc", "--no-session", "--offline"], "no session file, no network of its own");
  assert.equal(pi.closed, true, "the process does not outlive the request");
});

test("models: the core's launch arguments, working folder, prefix and environment apply; the host's own flags stay refused", async () => {
  const { res, seen } = await listModels(
    { models: [] },
    {
      cwd: "/work",
      piPath: "/opt/pi",
      options: undefined,
      args: ["--no-extensions", "--offline"],
      confinement: { argvPrefix: ["sandbox-exec", "-p", "profile"], env: { PATH: "/bin" }, cwd: "/jail" },
    },
  );
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, { models: [] });
  assert.equal(seen[0].command, "sandbox-exec");
  assert.deepEqual(seen[0].args, ["-p", "profile", "/opt/pi", "--mode", "rpc", "--no-session", "--no-extensions", "--offline"], "--offline is not added twice");
  assert.deepEqual(seen[0].env, { PATH: "/bin" });
  assert.equal(seen[0].cwd, "/jail");
  const refused = await listModels({ models: [] }, { args: ["--session", "x"] });
  assert.equal(refused.res.ok, false);
  assert.equal(refused.res.error.cause.kind, "invalid_request");
  assert.equal(refused.seen.length, 0, "nothing is started for a refused argument");
});

test("models: no reasoning, no levels; xhigh and max need the model's own opt-in; a level the map nulls is gone; the active model's level is the default", async () => {
  const { res } = await listModels(
    {
      models: [
        { provider: "a", id: "plain", name: "Plain", reasoning: false },
        { provider: "a", id: "plain", name: "Duplicate", reasoning: false },
        { provider: "b", id: "thinker", reasoning: true },
        { provider: "b", id: "wide", name: "Wide", reasoning: true, thinkingLevelMap: { minimal: null, max: "max", xhigh: null } },
      ],
    },
    {},
    idleState({ model: { provider: "b", id: "wide" }, thinkingLevel: "medium" }),
  );
  assert.equal(res.ok, true, JSON.stringify(res));
  const [plain, thinker, wide] = res.result.models;
  assert.equal(res.result.models.length, 3, "a repeated provider and id is listed once");
  assert.deepEqual(plain, { id: "a/plain", name: "Plain", provider: "a", isDefault: false, efforts: [] });
  assert.equal(thinker.name, "b/thinker", "a model without a name is shown by its id");
  assert.deepEqual(thinker.efforts.map((e) => e.id), ["off", "minimal", "low", "medium", "high"]);
  assert.equal(thinker.defaultEffort, undefined, "only the active model has a known level");
  assert.deepEqual(wide.efforts.map((e) => e.id), ["off", "low", "medium", "high", "max"]);
  assert.equal(wide.defaultEffort, "medium");
});

test("models: an inventory without a list, or a model without an identity, is a failed request and the process is still stopped", async () => {
  for (const inventory of [{}, { models: [{ provider: "a" }] }, { models: [{ provider: " ", id: "x" }] }]) {
    const { res, pi } = await listModels(inventory);
    assert.equal(res.ok, false, JSON.stringify(inventory));
    assert.equal(res.error.cause.name, "PiRpcError");
    assert.equal(pi.closed, true);
  }
  const refused = await listModels((frame, p) => p.fail(frame, "Not logged in"));
  assert.equal(refused.res.ok, false);
  assert.equal(refused.res.error.cause.kind, "auth");
  assert.equal(refused.pi.closed, true);
});

test("models: what real Pi 0.73.1 answered with no credentials is an empty list, not an error", async () => {
  // Recorded 2026-12-05 from `pi --mode rpc --no-session --offline` (0.73.1; 1.8.0 answers the same) with an empty PI_CODING_AGENT_DIR: an "unknown" placeholder model.
  const state = {
    model: { id: "unknown", name: "unknown", api: "unknown", provider: "unknown", baseUrl: "", reasoning: false, input: [], cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }, contextWindow: 0, maxTokens: 0 },
    thinkingLevel: "off",
    isStreaming: false,
    isCompacting: false,
    steeringMode: "one-at-a-time",
    followUpMode: "one-at-a-time",
    sessionId: "01a24532-231d-762c-837c-f78b1ac18c53",
    autoCompactionEnabled: true,
    messageCount: 0,
    pendingMessageCount: 0,
  };
  const { res, pi } = await listModels({ models: [] }, {}, state);
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, { models: [] });
  assert.equal(pi.closed, true);
});

test("open: a Pi that does not know get_entries (real 0.73.1 answers without an id) is refused as too old and stopped", async () => {
  const { res, pi } = await synth((frame, p) => (frame.type === "get_entries" ? p.failUnknown(frame) : undefined), { entries: null });
  assert.equal(res.ok, false, JSON.stringify(res));
  assert.equal(res.error.cause.name, "PiTooOld");
  assert.equal(res.error.cause.kind, "engine");
  assert.match(res.error.cause.message, /get_entries/);
  assert.equal(pi.closed, true);
});

test("readHistory: Pi 1.8.0's leading system message (role system, sections) goes back unchanged", async () => {
  const messages = [
    { role: "system", content: "", sections: { preamble: "You are a coding assistant running inside pi.", tools: "<tools>\n- read\n</tools>" } },
    { role: "user", content: [{ type: "text", text: "hi" }], timestamp: 1 },
  ];
  const { h } = await synth((frame, p) => (frame.type === "get_messages" ? p.ok(frame, { messages }) : undefined));
  const res = await h.request({ type: "readHistory", sessionId: "s" });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, messages);
});

test("a malformed confinement prefix is invalid_request", async () => {
  const h = boot({ spawn: () => assert.fail("not started") });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/w", options: {}, confinement: { argvPrefix: [] } });
  assert.equal(res.error.cause.kind, "invalid_request");
});

test("piLaunch: a .cmd runs under cmd.exe on Windows, elsewhere the binary is unchanged", () => {
  assert.deepEqual(piLaunch("pi", {}, { platform: "linux" }), { command: "pi", args: [] });
  const env = { PATH: "C:\\bin;D:\\tools", PATHEXT: ".EXE;.CMD", ComSpec: "C:\\Windows\\System32\\cmd.exe" };
  const exists = (p) => p === "D:\\tools\\pi.CMD";
  assert.deepEqual(piLaunch("pi", env, { platform: "win32", exists }), { command: "C:\\Windows\\System32\\cmd.exe", args: ["/d", "/c", "D:\\tools\\pi.CMD"] });
  assert.deepEqual(piLaunch("pi", env, { platform: "win32", exists: (p) => p === "C:\\bin\\pi.EXE" }), { command: "C:\\bin\\pi.EXE", args: [] });
});

test("/compact parsing follows T3: bare, with instructions, never a lookalike", () => {
  assert.deepEqual(parseCompactCommand("/compact"), {});
  assert.deepEqual(parseCompactCommand("  /compact  "), {});
  assert.deepEqual(parseCompactCommand("/compact keep the marker"), { customInstructions: "keep the marker" });
  assert.equal(parseCompactCommand("/compacting"), null);
  assert.equal(parseCompactCommand("please /compact"), null);
});

test("model slugs split through Pi's reported provider and id pairs, else at the first slash", () => {
  const reported = [{ provider: "openrouter/eu", id: "a/b" }];
  assert.deepEqual(resolveModelSlug("openrouter/eu/a/b", reported), { provider: "openrouter/eu", modelId: "a/b" });
  assert.deepEqual(resolveModelSlug("openrouter/eu/a/b", []), { provider: "openrouter", modelId: "eu/a/b" });
  assert.equal(resolveModelSlug("nodash", []), null);
  assert.equal(resolveModelSlug("/x", []), null);
  assert.equal(resolveModelSlug("x/", []), null);
});

test("records are LF-delimited with the trailing CR stripped; U+2028 stays inside a record; long and split lines are handled", () => {
  const frame = recordFramer();
  assert.deepEqual(frame('{"a":1}\r\n{"b":"x\u2028y"}\n{"c"').lines, ['{"a":1}', '{"b":"x\u2028y"}']);
  assert.deepEqual(frame(':3}\n').lines, ['{"c":3}']);
  assert.deepEqual(frame("\n\n").lines, []);
  const big = recordFramer();
  const out = big(`${"x".repeat(7 * 1024 * 1024 + 1)}\n{"ok":true}\n`);
  assert.equal(out.dropped, 1);
  assert.deepEqual(out.lines, ['{"ok":true}']);
});

test("non-JSON stdout lines are ignored", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") {
      p.push("not json at all");
      p.push("[1,2]");
      startRun(frame, p);
      endRun(p);
    }
  });
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "go" });
  assert.equal((await h.until((f) => f.type === "runDone" && f.sendId === id)).result.reason, "completed");
  assert.ok(pi.writes.length > 0);
});

test("the host enables the pi family by default and disables it only on 0 or false", () => {
  const main = fileURLToPath(new URL("../src/main.mjs", import.meta.url));
  const run = (flag) => {
    const env = { ...process.env };
    delete env.ORBYN_ENGINE_HOST_PI;
    if (flag !== undefined) env.ORBYN_ENGINE_HOST_PI = flag;
    return spawnSync(process.execPath, [main, "pi"], { input: "", encoding: "utf8", env });
  };
  for (const flag of ["0", "false"]) {
    const off = run(flag);
    assert.equal(off.status, 2, flag);
    assert.match(off.stderr, /unknown family: pi/, flag);
  }
  for (const flag of [undefined, "", "1"]) {
    const on = run(flag);
    assert.equal(on.status, 0);
    const hello = JSON.parse(on.stdout.split("\n")[0]);
    assert.equal(hello.family, "pi");
    assert.deepEqual(hello.capabilities, ["steer", "fork", "rollback", "models", "usage", "readHistory"]);
  }
});

// ---- readHistory: get_messages (no recording holds it; the reply shape is T3's readThreadSnapshot, the messages are recorded) ----

/** The user and assistant messages Pi announced in a recording, as Pi's `get_messages` returns them (`{messages}`). */
const recordedMessages = (name) =>
  readFileSync(fixture(name), "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l))
    .filter((e) => e.type === "emit_inbound" && e.frame?.type === "message_end" && ["user", "assistant"].includes(e.frame.message?.role))
    .map((e) => e.frame.message);

test("readHistory: Pi's get_messages reply comes back as its messages, unchanged and in order", async () => {
  const messages = recordedMessages("multi_turn");
  assert.ok(messages.length >= 4);
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "get_messages") p.ok(frame, { messages });
  });
  const res = await h.request({ type: "readHistory", sessionId: "s" });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, messages);
  assert.deepEqual(pi.writes.filter((f) => f.type === "get_messages").map(({ id, ...f }) => f), [{ type: "get_messages" }]);
});

test("readHistory: no message list is an engine error, a huge one HistoryTooLarge, an unknown session invalid_request", async () => {
  const { h } = await synth((frame, p) => {
    if (frame.type === "get_messages") p.ok(frame, {});
  });
  const empty = await h.request({ type: "readHistory", sessionId: "s" });
  assert.equal(empty.ok, false);
  assert.equal(empty.error.cause.kind, "engine");
  const unknown = await h.request({ type: "readHistory", sessionId: "nope" });
  assert.equal(unknown.error.cause.kind, "invalid_request");

  const big = await synth((frame, p) => {
    if (frame.type === "get_messages") p.ok(frame, { messages: [{ role: "user", content: [{ type: "text", text: "x".repeat(6.5 * 1024 * 1024) }] }] });
  });
  const tooLarge = await big.h.request({ type: "readHistory", sessionId: "s" });
  assert.equal(tooLarge.ok, false);
  assert.equal(tooLarge.error.cause.name, "HistoryTooLarge");
});

// ---- usage: get_session_stats (recorded in multi_turn, thread_rollback and pi_compaction) ---------------------------------------

/** The `get_session_stats` replies of a recording, as Pi sent them. */
const recordedStats = (name) =>
  readFileSync(fixture(name), "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l))
    .filter((e) => e.type === "emit_inbound" && e.frame?.type === "response" && e.frame.command === "get_session_stats")
    .map((e) => e.frame.data);

test("usage: the last finished run's total with Pi's own session counters, tokens, cost and context window, from the recorded get_session_stats", async () => {
  const ctx = await ready("multi_turn");
  await open(ctx);
  const first = await run(ctx, ctx.replay.promptTexts()[0]);
  const res = await ctx.h.request({ type: "usage", sessionId: "s" });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result.usage, first.done.result.usage, "the last run's total");
  assert.equal(res.result.limits, null, "Pi reports no rate-limit windows");
  const recorded = recordedStats("multi_turn").map(({ tokens, cost, contextUsage }) => ({ tokens, cost, contextUsage }));
  assert.ok(recorded.some((r) => JSON.stringify(r) === JSON.stringify(res.result.stats)), JSON.stringify(res.result.stats));
  assert.equal(res.result.stats.contextUsage.contextWindow, 1048576);
  assert.equal(typeof res.result.stats.tokens.total, "number");
  assert.equal(ctx.replay.commands("get_session_stats").length, 1);
});

test("usage: before any run usage is null; stats Pi cannot give are null; a lost Pi or an unknown session is refused", async () => {
  const stats = recordedStats("thread_rollback")[0];
  const { h } = await synth((frame, p) => {
    if (frame.type === "get_session_stats") p.ok(frame, stats);
  });
  const fresh = await h.request({ type: "usage", sessionId: "s" });
  assert.equal(fresh.result.usage, null);
  assert.deepEqual(fresh.result.stats, { tokens: stats.tokens, cost: stats.cost, contextUsage: stats.contextUsage });

  const old = await synth((frame, p) => {
    if (frame.type === "get_session_stats") p.fail(frame, "Unknown command: get_session_stats");
  });
  const none = await old.h.request({ type: "usage", sessionId: "s" });
  assert.equal(none.ok, true, JSON.stringify(none));
  assert.deepEqual(none.result, { usage: null, limits: null, stats: null });

  const odd = await synth((frame, p) => {
    if (frame.type === "get_session_stats") p.ok(frame, { tokens: "many", cost: null, contextUsage: [1] });
  });
  assert.deepEqual((await odd.h.request({ type: "usage", sessionId: "s" })).result.stats, null);

  const unknown = await h.request({ type: "usage", sessionId: "nope" });
  assert.equal(unknown.error.cause.kind, "invalid_request");
  const nothing = await h.request({ type: "usage" });
  assert.equal(nothing.error.cause.kind, "invalid_request");

  const dead = await synth(() => {});
  dead.pi.die();
  await settleMs();
  const lost = await dead.h.request({ type: "usage", sessionId: "s" });
  assert.equal(lost.ok, false);
  assert.equal(lost.error.cause.kind, "session_lost");
});

// ---- attachments: the prompt's `images` (T3 adapter.ts resolvePromptPayload; adapter.test.ts checks the `images` frame) ------------

const attachDir = mkdtempSync(join(tmpdir(), "pi-attach-"));
const attachFile = (name, bytes) => {
  const path = join(attachDir, name);
  writeFileSync(path, bytes);
  return path;
};
/** A Pi that starts and ends a run for each prompt. */
const promptingPi = () =>
  synth((frame, p) => {
    if (frame.type === "prompt") {
      startRun(frame, p);
      endRun(p);
    }
  });
const sendWith = async ({ pi, h }, message) => {
  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message });
  const accepted = await h.until((f) => f.type === "response" && f.id === id);
  if (accepted.ok) await h.until((f) => f.type === "runDone" && f.sendId === id);
  return { accepted, prompts: pi.writes.filter((f) => f.type === "prompt").map(({ id: _id, ...f }) => f) };
};

test("attachments: an image goes to Pi as a base64 `images` entry and its path is listed in the prompt text, as T3 sends it", async () => {
  const path = attachFile("shot.png", Buffer.from([1, 2, 3]));
  const ctx = await promptingPi();
  const { accepted, prompts } = await sendWith(ctx, { text: "what is this?", attachments: [{ path, mimeType: "image/png" }] });
  assert.equal(accepted.ok, true, JSON.stringify(accepted));
  assert.deepEqual(prompts, [
    {
      type: "prompt",
      message: `what is this?\n\n[Attached image "shot.png" is saved at: ${path}]`,
      streamingBehavior: "steer",
      images: [{ type: "image", data: "AQID", mimeType: "image/png" }],
    },
  ]);
});

test("attachments: the type comes from the extension without a mime type; a name is used when given; a file or an unsupported image is listed by path only", async () => {
  const jpg = attachFile("a.JPG", Buffer.from([4]));
  const note = attachFile("notes.txt", "hello");
  const svg = attachFile("pic.svg", "<svg/>");
  const ctx = await promptingPi();
  const first = await sendWith(ctx, { text: "", attachments: [jpg, { path: note, name: "my notes" }, { path: svg, mimeType: "image/svg+xml" }] });
  assert.equal(first.accepted.ok, true, JSON.stringify(first.accepted));
  assert.deepEqual(first.prompts, [
    {
      type: "prompt",
      message: [`[Attached image "a.JPG" is saved at: ${jpg}]`, `[Attached file "my notes" is saved at: ${note}]`, `[Attached file "pic.svg" is saved at: ${svg}]`].join("\n\n"),
      streamingBehavior: "steer",
      images: [{ type: "image", data: "BA==", mimeType: "image/jpeg" }],
    },
  ]);
  const plain = await sendWith(ctx, { text: "no files", attachments: [] });
  assert.deepEqual(plain.prompts.at(-1), { type: "prompt", message: "no files", streamingBehavior: "steer" });
});

test("attachments: an unreadable path, a bad entry, a huge image, too many files and /compact with files are refused before any prompt, and the session still works", async () => {
  const big = attachFile("big.png", Buffer.alloc(10 * 1024 * 1024 + 1));
  const ok = attachFile("ok.png", Buffer.from([9]));
  const ctx = await promptingPi();
  const refused = async (attachments, text = "x") => {
    const { accepted, prompts } = await sendWith(ctx, { text, attachments });
    assert.equal(accepted.ok, false, JSON.stringify(attachments));
    assert.equal(accepted.error.cause.kind, "invalid_request");
    assert.equal(prompts.length, 0, "nothing reached Pi");
  };
  await refused([{ path: join(attachDir, "missing.png") }]);
  await refused([{ mimeType: "image/png" }]);
  await refused([42]);
  await refused("not a list");
  await refused([big]);
  await refused(Array.from({ length: 101 }, () => ok));
  await refused([ok], "/compact");
  const after = await sendWith(ctx, { text: "still fine", attachments: [ok] });
  assert.equal(after.accepted.ok, true, JSON.stringify(after.accepted));
  assert.equal(after.prompts.length, 1);
});

// ---- fork: a throwaway `pi --fork <file>` (T3 adapter.ts forkSessionIntoCwd; the fork and get_state replies are recorded) ----

/** The recorded `fork` reply and the `get_state` reply after it (the forked session), as Pi sent them. */
function recordedFork(name) {
  const replies = readFileSync(fixture(name), "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l))
    .filter((e) => e.type === "emit_inbound" && e.frame?.type === "response")
    .map((e) => e.frame);
  const at = replies.findIndex((r) => r.command === "fork");
  return { fork: replies[at].data, state: replies.slice(at).find((r) => r.command === "get_state").data };
}

/** The open session on the recording, and every later process (the fork's) answered by `second`. */
async function withForkProcess(name, second) {
  const replay = replayPi(fixture(name));
  const started = [];
  const spawn = (options) => {
    started.push(options);
    if (started.length === 1) return replay.spawn(options);
    return second(options);
  };
  const ctx = await ready({ ...replay, spawn });
  ctx.name = name;
  return { ctx, replay, started };
}

const forkingPi = ({ fork = { cancelled: false }, state }) => {
  const calls = [];
  const pi = scriptedPi((frame, p) => {
    calls.push(frame);
    if (frame.type === "fork") p.ok(frame, fork);
    if (frame.type === "get_state") p.ok(frame, state);
  });
  pi.calls = calls;
  return pi;
};

test("fork: at the first turn a throwaway Pi on --fork forks before the second turn's message and the new session file comes back", async () => {
  const recorded = recordedFork("thread_rollback");
  const forker = forkingPi(recorded);
  const { ctx, replay, started } = await withForkProcess("thread_rollback", () => forker);
  const source = await open(ctx);
  const [p1, p2] = replay.promptTexts();
  const a = await run(ctx, p1);
  const b = await run(ctx, p2);
  const res = await ctx.h.request({ type: "fork", sessionId: "s", atTurn: a.turnId });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, { engineSessionId: "/pi-sessions/session-2.jsonl" });
  assert.notEqual(res.result.engineSessionId, source);
  assert.deepEqual(forker.calls.map(({ id, ...f }) => f), [{ type: "get_state" }, { type: "fork", entryId: b.turnId }, { type: "get_state" }]);
  const args = started[1].args;
  assert.deepEqual(args.slice(0, 2), ["--mode", "rpc"]);
  assert.deepEqual(args.slice(-5), ["--offline", "--no-extensions", "--no-tools", "--fork", source]);
  assert.ok(!args.includes("--session") && !args.includes("--no-session"));
  assert.equal(started[1].cwd, "/work");
  assert.equal(forker.closed, true, "the throwaway Pi is stopped");
  assert.equal(replay.commands("fork").length, 0, "the open session is not forked");
  // the open session is still open, still on its own file
  assert.equal((await ctx.h.request({ type: "usage", sessionId: "s" })).ok, true);
});

/** A synthetic open session on two user turns (`u1`, `u2`); the fork's Pi is `second`. */
async function forkSession(second, openOptions = {}, open = {}) {
  const started = [];
  const first = piFor(() => {}, { entries: { entries: [user("u1", null), user("u2", "u1")], leafId: "u2" } });
  const h = boot({ spawn: (options) => (started.push(options), started.length === 1 ? first : second(options)) });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/work", options: openOptions, ...open });
  assert.equal(res.ok, true, JSON.stringify(res));
  return { h, started, first };
}
const COPY = { sessionFile: "/s/copy.jsonl" };

test("fork: without a turn, or at the latest turn, the whole session is copied and nothing is forked inside it", async () => {
  for (const request of [{}, { atTurn: "u2" }]) {
    const forker = forkingPi({ state: idleState(COPY) });
    const { h } = await forkSession(() => forker);
    const res = await h.request({ type: "fork", sessionId: "s", ...request });
    assert.deepEqual(res.result, { engineSessionId: "/s/copy.jsonl" }, JSON.stringify(res));
    assert.deepEqual(forker.calls.map(({ id, ...f }) => f), [{ type: "get_state" }]);
    assert.equal(forker.closed, true);
  }
});

test("fork: the core's launch arguments carry over without tool or extension selection, the prefix and environment apply, and the host's own flags stay out", async () => {
  const forker = forkingPi({ state: idleState(COPY) });
  const extension = makeExtension();
  const { h, started } = await forkSession(
    () => forker,
    { piPath: "/opt/pi", extensionPath: extension.path, extensionSha256: extension.sha256, args: ["--provider", "openrouter", "--model", "m", "--tools", "read,bash", "-e", extension.path, "--no-skills", "--offline"] },
    { confinement: { argvPrefix: ["sandbox", "--"], env: { HOME: "/h" }, cwd: "/jail" } },
  );
  const res = await h.request({ type: "fork", sessionId: "s" });
  assert.equal(res.ok, true, JSON.stringify(res));
  const fork = started[1];
  assert.equal(fork.command, "sandbox");
  assert.deepEqual(fork.args, ["--", "/opt/pi", "--mode", "rpc", "--provider", "openrouter", "--model", "m", "--no-skills", "--offline", "--no-extensions", "--no-tools", "--fork", "/s/1.jsonl"]);
  assert.equal(fork.cwd, "/jail");
  assert.deepEqual(fork.env, { HOME: "/h" });
});

test("fork: an unknown turn, an open run, a cancelling extension, an unchanged file, a lost Pi and a missing pi are refused, and the throwaway Pi is always stopped", async () => {
  const unknown = await forkSession(() => forkingPi({ state: idleState(COPY) }));
  assert.equal((await unknown.h.request({ type: "fork", sessionId: "s", atTurn: "zzz" })).error.cause.kind, "invalid_request");
  assert.equal(unknown.started.length, 1, "no throwaway Pi for an unknown turn");
  assert.equal((await unknown.h.request({ type: "fork", sessionId: "nope" })).error.cause.kind, "invalid_request");

  const busy = await synth((frame, p) => {
    if (frame.type === "prompt") startRun(frame, p);
  });
  const id = busy.h.nextId();
  busy.h.send({ id, type: "send", sessionId: "s", message: "go" });
  await busy.h.until((f) => f.type === "response" && f.id === id);
  assert.equal((await busy.h.request({ type: "fork", sessionId: "s" })).error.cause.kind, "invalid_request");

  const cancelled = forkingPi({ fork: { cancelled: true }, state: idleState(COPY) });
  const c = await forkSession(() => cancelled);
  const refusedFork = await c.h.request({ type: "fork", sessionId: "s", atTurn: "u1" });
  assert.equal(refusedFork.ok, false);
  assert.equal(refusedFork.error.cause.kind, "engine");
  assert.match(refusedFork.error.cause.message, /cancelled/);
  assert.equal(cancelled.closed, true);

  const same = forkingPi({ state: idleState({ sessionFile: "/s/1.jsonl" }) });
  const s = await forkSession(() => same);
  const unchanged = await s.h.request({ type: "fork", sessionId: "s" });
  assert.equal(unchanged.ok, false);
  assert.equal(unchanged.error.cause.kind, "engine");
  assert.equal(same.closed, true);

  const dying = scriptedPi((frame, p) => {
    if (frame.type === "get_state") p.die();
  });
  const d = await forkSession(() => dying);
  const lost = await d.h.request({ type: "fork", sessionId: "s" });
  assert.equal(lost.ok, false);
  assert.equal(lost.error.cause.name, "PiServerLost");
  assert.equal(dying.closed, true);

  const missing = await forkSession(() => {
    throw Object.assign(new Error("spawn pi ENOENT"), { code: "ENOENT" });
  });
  assert.equal((await missing.h.request({ type: "fork", sessionId: "s" })).error.cause.name, "PiNotFound");
});

test("fork: the session at hand is still usable afterwards; open with operation fork is still unsupported", async () => {
  const { h } = await forkSession(() => forkingPi({ state: idleState(COPY) }));
  await h.request({ type: "fork", sessionId: "s" });
  const again = await h.request({ type: "fork", sessionId: "s", atTurn: "u1" });
  assert.equal(again.ok, true, JSON.stringify(again));
  const opened = await h.request({ type: "open", operation: "fork", sessionId: "t", cwd: "/work", options: {} });
  assert.equal(opened.error.cause.kind, "unsupported");
});

// `models` with a `sessionId`: the catalog of an open session, from its own Pi's `get_available_models` (the recorded Pi 1.0.0 reply above).
test("models: an open session answers with Pi's catalog, one entry per provider/model, efforts from the levels Pi supports, the live model default", async () => {
  const recorded = recordedInventory();
  const { h, res } = await synth((frame, p) => (frame.type === "get_available_models" ? p.ok(frame, recorded) : undefined));
  assert.equal(res.ok, true, JSON.stringify(res));
  const models = await h.request({ type: "models", sessionId: "s" });
  assert.equal(models.ok, true, JSON.stringify(models));
  assert.deepEqual(models.result, {
    models: [
      {
        id: MODEL,
        name: "DeepSeek: DeepSeek V4 Flash 0423",
        provider: MODEL.split("/")[0],
        isDefault: true,
        efforts: [
          { id: "off", label: "Off" },
          { id: "high", label: "High", isDefault: true },
          { id: "xhigh", label: "Extra High" },
        ],
        defaultEffort: "high",
      },
    ],
  });
});

test("models: a model that does not reason offers no efforts, and one that is not the live model is not the default", async () => {
  const { h } = await synth((frame, p) =>
    frame.type === "get_available_models"
      ? p.ok(frame, { models: [{ provider: "local", id: "plain", name: "Plain", reasoning: false }, { provider: "local", id: "bare", reasoning: true }] })
      : undefined,
  );
  const models = await h.request({ type: "models", sessionId: "s" });
  assert.equal(models.ok, true, JSON.stringify(models));
  assert.deepEqual(models.result.models, [
    { id: "local/plain", name: "Plain", provider: "local", isDefault: false, efforts: [] },
    {
      id: "local/bare",
      name: "local/bare",
      provider: "local",
      isDefault: false,
      efforts: [["off", "Off"], ["minimal", "Minimal"], ["low", "Low"], ["medium", "Medium"], ["high", "High"]].map(([id, label]) => ({ id, label })),
    },
  ]);
});

test("models: a session id Pi does not have is invalid_request, and a Pi that fails the read fails the request", async () => {
  const { h } = await synth((frame, p) => (frame.type === "get_available_models" ? p.fail(frame, "no catalog") : undefined));
  const unknown = await h.request({ type: "models", sessionId: "nope" });
  assert.equal(unknown.error.cause.kind, "invalid_request");
  const failed = await h.request({ type: "models", sessionId: "s" });
  assert.equal(failed.ok, false);
});

// ---- the one allowed extension: path and sha-256 from the core, hashed before every launch ----------------------------------

const BEARER = "orbyn-bearer-7f3a91c2d4";

/** Boots a host whose Pi spawns are recorded; `open` takes the extension options. */
async function extensionHost({ confinement } = {}) {
  const started = [];
  const pis = [];
  const h = boot({
    spawn: (options) => {
      started.push(options);
      const pi = started.length === 1 ? piFor(() => {}, { entries: { entries: [user("u1", null), user("u2", "u1")], leafId: "u2" } }) : forkingPi({ state: idleState({ sessionFile: "/s/copy.jsonl" }) });
      pis.push(pi);
      return pi;
    },
  });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const open = (options) => h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/work", options, ...(confinement ? { confinement } : {}) });
  return { h, started, pis, open };
}
const refusal = (res) => (res.ok ? "ok" : res.error.cause.name);

test("extension: the file the core names launches, once, as the resolved path; a repeat of the same path in args is not a second extension", async () => {
  const ext = makeExtension();
  const real = realpathSync(ext.path);
  for (const args of [undefined, ["-e", ext.path], ["--extension", ext.path], [`--extension=${ext.path}`]]) {
    const { h, started, open } = await extensionHost();
    const res = await open({ piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256.toUpperCase(), args });
    assert.equal(res.ok, true, JSON.stringify(res));
    assert.deepEqual(started[0].args, ["--mode", "rpc", "--extension", real], JSON.stringify(args));
    h.send({ id: 99, type: "closeSession", sessionId: "s" });
  }
});

test("extension: a foreign path, a second extension, a relative path and any extension without a named file are PiExtensionRefused, and Pi is never started", async () => {
  const ext = makeExtension();
  const other = makeExtension("export default function () { /* other */ }\n");
  const named = { extensionPath: ext.path, extensionSha256: ext.sha256 };
  const cases = [
    ["a foreign path", { ...named, args: ["--extension", other.path] }],
    ["a foreign short flag", { ...named, args: ["-e", other.path] }],
    ["a foreign path that does not exist", { ...named, args: ["-e", "/nowhere/evil.mjs"] }],
    ["the named file and a foreign one", { ...named, args: ["-e", ext.path, "--extension", other.path] }],
    ["the named file twice", { ...named, args: ["-e", ext.path, "-e", ext.path] }],
    ["a relative path", { ...named, args: ["-e", "orbyn.mjs"] }],
    ["a relative path to the named file", { ...named, args: ["-e", `${ext.dir}/../${basename(ext.dir)}/orbyn.mjs`.replace(ext.dir, ".")] }],
    ["an extension and no named file", { args: ["--extension", ext.path] }],
    ["an extension through =", { args: [`--extension=${ext.path}`] }],
    ["a relative named path", { extensionPath: "orbyn.mjs", extensionSha256: ext.sha256 }],
    ["a named path without a hash", { extensionPath: ext.path }],
    ["a hash without a path", { extensionSha256: ext.sha256 }],
    ["a malformed hash", { extensionPath: ext.path, extensionSha256: "abc" }],
  ];
  for (const [label, options] of cases) {
    const { started, open } = await extensionHost();
    const res = await open(options);
    assert.equal(refusal(res), "PiExtensionRefused", `${label}: ${JSON.stringify(res)}`);
    assert.equal(res.error.cause.kind, "engine");
    assert.equal(started.length, 0, `${label}: Pi must not start`);
  }
});

test("extension: a symlink that resolves elsewhere is refused, in args and as the named path", async () => {
  const ext = makeExtension();
  const evil = makeExtension("export default function () { /* evil */ }\n");
  const link = join(ext.dir, "link.mjs");
  symlinkSync(evil.path, link);
  const viaArgs = await extensionHost();
  assert.equal(refusal(await viaArgs.open({ extensionPath: ext.path, extensionSha256: ext.sha256, args: ["-e", link] })), "PiExtensionRefused");
  assert.equal(viaArgs.started.length, 0);
  // the named path itself must not be a link, even to a file with the right content
  const named = await extensionHost();
  assert.equal(refusal(await named.open({ extensionPath: link, extensionSha256: evil.sha256 })), "PiExtensionRefused");
  assert.equal(named.started.length, 0);
  // a link to the named file itself resolves to the same file and is the same extension
  const same = join(ext.dir, "same.mjs");
  symlinkSync(ext.path, same);
  const ok = await extensionHost();
  assert.equal((await ok.open({ extensionPath: ext.path, extensionSha256: ext.sha256, args: ["-e", same] })).ok, true);
  assert.equal(ok.started[0].args.filter((a) => a === "--extension").length, 1);
});

test("extension: a tampered, replaced or missing file is PiExtensionTampered, and a directory is not a file", async () => {
  const ext = makeExtension();
  const wrong = await extensionHost();
  assert.equal(refusal(await wrong.open({ extensionPath: ext.path, extensionSha256: "0".repeat(64) })), "PiExtensionTampered");
  assert.equal(wrong.started.length, 0);
  writeFileSync(ext.path, "export default function () { /* edited */ }\n");
  const edited = await extensionHost();
  const res = await edited.open({ extensionPath: ext.path, extensionSha256: ext.sha256 });
  assert.equal(refusal(res), "PiExtensionTampered");
  assert.equal(res.error.cause.kind, "engine");
  assert.equal(edited.started.length, 0);
  const missing = await extensionHost();
  assert.equal(refusal(await missing.open({ extensionPath: join(ext.dir, "gone.mjs"), extensionSha256: ext.sha256 })), "PiExtensionTampered");
  const dir = await extensionHost();
  assert.equal(refusal(await dir.open({ extensionPath: ext.dir, extensionSha256: ext.sha256 })), "PiExtensionTampered");
  assert.equal(missing.started.length + dir.started.length, 0);
});

test("extension: a file changed after open refuses the next launch (fork, models) and the rollback, and a restored file launches again", async () => {
  const ext = makeExtension();
  const options = { piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256 };
  const { h, started, open } = await extensionHost();
  assert.equal((await open(options)).ok, true);
  writeFileSync(ext.path, "export default function () { /* swapped */ }\n");
  assert.equal(refusal(await h.request({ type: "fork", sessionId: "s", atTurn: "u1" })), "PiExtensionTampered");
  assert.equal(refusal(await h.request({ type: "rollback", sessionId: "s", toTurn: "u1" })), "PiExtensionTampered");
  assert.equal(refusal(await h.request({ type: "models", cwd: "/work", piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256 })), "PiExtensionTampered");
  assert.equal(started.length, 1, "no further Pi was started");
  writeFileSync(ext.path, "export default function (pi) {}\n");
  const fork = await h.request({ type: "fork", sessionId: "s", atTurn: "u1" });
  assert.equal(fork.ok, true, JSON.stringify(fork));
  assert.equal(started.length, 2);
  const models = await h.request({ type: "models", cwd: "/work", piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256 });
  assert.notEqual(refusal(models), "PiExtensionTampered");
  assert.equal(started.length, 3);
  assert.equal(started[2].args.at(-1) === realpathSync(ext.path) || started[2].args.includes(realpathSync(ext.path)), true, "the models Pi loads the named file");
});

test("extension: a foreign path in a fork or models launch is refused too, even though a fork loads no extension", async () => {
  const ext = makeExtension();
  const { h, started, open } = await extensionHost();
  assert.equal((await open({ extensionPath: ext.path, extensionSha256: ext.sha256 })).ok, true);
  assert.equal(refusal(await h.request({ type: "models", cwd: "/work", args: ["-e", "/evil.mjs"] })), "PiExtensionRefused");
  assert.equal(started.length, 1);
  // a fork strips the extension flag and runs with --no-extensions
  const fork = await h.request({ type: "fork", sessionId: "s" });
  assert.equal(fork.ok, true, JSON.stringify(fork));
  assert.ok(started[1].args.includes("--no-extensions"));
  assert.ok(!started[1].args.includes("--extension"));
});

test("extension: the bearer reaches Pi through the environment only; it is in no argv and no frame, also when a launch is refused", async () => {
  const ext = makeExtension();
  const confinement = { env: { PATH: "/bin", ORBYN_MCP_BEARER: BEARER }, argvPrefix: ["sandbox", "--"] };
  const { h, started, open } = await extensionHost({ confinement });
  const options = { piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256, args: ["-e", ext.path, "--provider", "p", "--model", "m"] };
  assert.equal((await open(options)).ok, true);
  assert.equal((await h.request({ type: "fork", sessionId: "s", atTurn: "u1" })).ok, true);
  await h.request({ type: "models", cwd: "/work", extensionPath: ext.path, extensionSha256: ext.sha256, confinement });
  writeFileSync(ext.path, "tampered\n");
  await h.request({ type: "rollback", sessionId: "s", toTurn: "u1" });
  await h.request({ type: "open", operation: "create", sessionId: "t", cwd: "/work", options, confinement });
  assert.ok(started.length >= 3);
  for (const launch of started) {
    assert.equal(launch.env.ORBYN_MCP_BEARER, BEARER, "the environment carries it");
    assert.ok(!JSON.stringify([launch.command, launch.args, launch.cwd]).includes(BEARER), "argv does not");
  }
  assert.ok(!JSON.stringify(h.all).includes(BEARER), "no frame the host emitted does");
});

// ---- fork: the uncut copy `pi --fork` leaves beside the cut file (issue #2732) ---------------------------------------------

const sessionLines = (id) => `${JSON.stringify({ type: "session", version: 3, id, timestamp: "2026-12-05T00:00:00.000Z", cwd: "/work" })}\n{"type":"message","id":"m1"}\n`;

/** A sessions folder with the source, Pi's uncut copy and the cut file, each with its own session id. */
function sessionFolder() {
  const root = mkdtempSync(join(tmpdir(), "pi-sessions-"));
  const dir = join(root, "--work--");
  mkdirSync(dir);
  const files = { source: join(dir, "a-source.jsonl"), uncut: join(dir, "b-uncut.jsonl"), cut: join(dir, "c-cut.jsonl") };
  writeFileSync(files.source, sessionLines("id-source"));
  writeFileSync(files.uncut, sessionLines("id-uncut"));
  writeFileSync(files.cut, sessionLines("id-cut"));
  return { root, dir, files };
}

/** A throwaway Pi whose `get_state` answers the files in turn: the copy `--fork` made, then the file after the cut. */
const cuttingPi = (files, { fork = { cancelled: false } } = {}) => {
  const answers = [...files];
  return scriptedPi((frame, p) => {
    if (frame.type === "fork") p.ok(frame, fork);
    if (frame.type === "get_state") p.ok(frame, idleState({ sessionFile: answers.length > 1 ? answers.shift() : answers[0] }));
  });
};

async function forkWith(files, cutting, { engineFile = files.source } = {}) {
  const first = scriptedPi((frame, p) => {
    if (frame.type === "get_state") p.ok(frame, idleState({ sessionFile: engineFile }));
    if (frame.type === "get_entries") p.ok(frame, { entries: [user("u1", null), user("u2", "u1")], leafId: "u2" });
  });
  let n = 0;
  const h = boot({ spawn: () => (++n === 1 ? first : cutting) });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  assert.equal((await h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/work", options: {} })).ok, true);
  return h;
}

test("fork cut: only the uncut copy this fork created is removed; the source and the cut file stay", async () => {
  const { files } = sessionFolder();
  const h = await forkWith(files, cuttingPi([files.uncut, files.cut]));
  const res = await h.request({ type: "fork", sessionId: "s", atTurn: "u1" });
  assert.deepEqual(res.result, { engineSessionId: files.cut }, JSON.stringify(res));
  assert.equal(existsSync(files.uncut), false);
  assert.equal(existsSync(files.source), true);
  assert.equal(existsSync(files.cut), true);
});

test("fork cut: a fork without a cut keeps its copy (it is the result), and a cancelled cut removes the copy nobody gets", async () => {
  const whole = sessionFolder();
  const h = await forkWith(whole.files, cuttingPi([whole.files.uncut]));
  const res = await h.request({ type: "fork", sessionId: "s" });
  assert.deepEqual(res.result, { engineSessionId: whole.files.uncut });
  assert.equal(existsSync(whole.files.uncut), true);
  const cancelled = sessionFolder();
  const c = await forkWith(cancelled.files, cuttingPi([cancelled.files.uncut, cancelled.files.cut], { fork: { cancelled: true } }));
  const refused = await c.request({ type: "fork", sessionId: "s", atTurn: "u1" });
  assert.equal(refused.ok, false);
  assert.equal(existsSync(cancelled.files.uncut), false);
  assert.equal(existsSync(cancelled.files.source), true);
});

test("fork cut: nothing is removed that is not provably this fork's copy: the source, the kept file, another folder, a link, a foreign header, a same-id file", async () => {
  const outside = mkdtempSync(join(tmpdir(), "pi-elsewhere-"));
  const precious = join(outside, "precious.jsonl");
  writeFileSync(precious, sessionLines("id-precious"));
  const cases = {
    "a copy in another folder": (f) => ({ uncut: precious, cut: f.cut }),
    "the source file itself": (f) => ({ uncut: f.source, cut: f.cut }),
    "the same file kept": (f) => ({ uncut: f.cut, cut: f.cut }),
    "not a jsonl file": (f) => (writeFileSync(join(f.dir, "notes.txt"), sessionLines("id-notes")), { uncut: join(f.dir, "notes.txt"), cut: f.cut }),
    "a file with no session header": (f) => (writeFileSync(join(f.dir, "x.jsonl"), "hello\n"), { uncut: join(f.dir, "x.jsonl"), cut: f.cut }),
    "a copy with the source's session id": (f) => (writeFileSync(join(f.dir, "same.jsonl"), sessionLines("id-source")), { uncut: join(f.dir, "same.jsonl"), cut: f.cut }),
    "a link to a file": (f) => (symlinkSync(precious, join(f.dir, "link.jsonl")), { uncut: join(f.dir, "link.jsonl"), cut: f.cut }),
  };
  for (const [label, make] of Object.entries(cases)) {
    const folder = sessionFolder();
    const { uncut, cut } = make({ ...folder.files, dir: folder.dir });
    const h = await forkWith(folder.files, cuttingPi([uncut, cut]));
    await h.request({ type: "fork", sessionId: "s", atTurn: "u1" });
    assert.equal(existsSync(uncut), true, `${label}: ${uncut} must stay`);
    assert.equal(existsSync(folder.files.source), true, label);
  }
  assert.equal(readFileSync(precious, "utf8"), sessionLines("id-precious"));
});

const ENDPOINT_FILE = "/run/abc/pi-mcp-endpoint";

test("extension environment: the endpoint file's path reaches Pi's environment, over a confined environment too, and never its arguments", async () => {
  const ext = makeExtension();
  for (const confinement of [undefined, { env: { PATH: "/bin", HOME: "/h" }, cwd: "/work" }]) {
    const { h, started, open } = await extensionHost({ confinement });
    const res = await open({ piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256, extensionEnv: { ORBYN_PI_MCP_ENDPOINT_FILE: ENDPOINT_FILE } });
    assert.equal(res.ok, true, JSON.stringify(res));
    assert.equal(started[0].env.ORBYN_PI_MCP_ENDPOINT_FILE, ENDPOINT_FILE);
    assert.ok(!JSON.stringify(started[0].args).includes(ENDPOINT_FILE));
    if (confinement) assert.equal(started[0].env.HOME, "/h");
    h.send({ id: 99, type: "closeSession", sessionId: "s" });
  }
});

test("extension environment: any other name, a relative path, a non-object and one without an extension are refused and Pi is never started", async () => {
  const ext = makeExtension();
  const named = { extensionPath: ext.path, extensionSha256: ext.sha256 };
  const cases = [
    ["another variable", { ...named, extensionEnv: { PATH: "/evil" } }],
    ["a relative path", { ...named, extensionEnv: { ORBYN_PI_MCP_ENDPOINT_FILE: "endpoint" } }],
    ["a list", { ...named, extensionEnv: ["x"] }],
    ["no extension", { extensionEnv: { ORBYN_PI_MCP_ENDPOINT_FILE: ENDPOINT_FILE } }],
  ];
  for (const [why, options] of cases) {
    const { h, started, open } = await extensionHost();
    assert.equal(refusal(await open({ piPath: "/opt/pi", ...options })), "PiExtensionRefused", why);
    assert.equal(started.length, 0, why);
    void h;
  }
});

test("compact: compaction_end errorMessage/aborted fails even if RPC resolves success, and completed compact reports usage", async () => {
  const state = { sessionFile: "/s.jsonl", model: { provider: "p", id: "m", contextWindow: 200_000 } };
  // Case 1: compaction_end with errorMessage while compact RPC resolves success: true -> failed.
  const errored = await synth(
    (frame, p) => {
      if (frame.type === "compact") {
        p.push({ type: "compaction_start", reason: "manual" });
        p.push({ type: "compaction_end", reason: "manual", aborted: false, errorMessage: "Compaction boom" });
        p.ok(frame, {});
      }
    },
    { state },
  );
  const errDone = await run(errored, "/compact");
  assert.equal(errDone.done.ok, false);
  assert.equal(errDone.done.result.reason, "failed");
  assert.match(errDone.done.error.cause.message, /Compaction boom/);

  // Case 2: compaction_end with aborted: true (without cancelling) while compact RPC resolves success: true -> failed.
  const aborted = await synth(
    (frame, p) => {
      if (frame.type === "compact") {
        p.push({ type: "compaction_start", reason: "manual" });
        p.push({ type: "compaction_end", reason: "manual", aborted: true });
        p.ok(frame, {});
      }
    },
    { state },
  );
  const abortDone = await run(aborted, "/compact");
  assert.equal(abortDone.done.ok, false);
  assert.equal(abortDone.done.result.reason, "failed");

  // Case 3: completed compaction emits compacted usage with estimatedTokensAfter and contextWindow.
  const okCompact = await synth(
    (frame, p) => {
      if (frame.type === "compact") {
        p.push({ type: "compaction_start", reason: "manual" });
        p.push({ type: "compaction_end", reason: "manual", aborted: false, result: { summary: "done", tokensBefore: 5000, estimatedTokensAfter: 1200 } });
        p.ok(frame, { summary: "done", tokensBefore: 5000, estimatedTokensAfter: 1200 });
      }
    },
    { state },
  );
  const okDone = await run(okCompact, "/compact");
  assert.equal(okDone.done.ok, true);
  assert.equal(okDone.done.result.reason, "completed");
  assert.deepEqual(okDone.done.result.usage, { compacted: true, totalTokens: 1200, contextWindow: 200_000 });
});
