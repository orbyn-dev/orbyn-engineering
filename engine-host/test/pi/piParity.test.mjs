import assert from "node:assert/strict";
import { test } from "node:test";
import {
  PI_ARGUMENTS_WITHOUT_VALUES,
  RUNTIME_MODE_ENV,
  T3_RUNTIME_MODE_ENV,
  checkLaunchArgs,
} from "../../src/families/pi.mjs";
import { settle as settleMs } from "../support/harness.mjs";
import { boot, endRun, idleState, piFor, scriptedPi, startRun, synth } from "./piHelpers.mjs";

// ---- --no-mcp flag ------------------------------------------------------------------------------------------------------

test("--no-mcp is in PI_ARGUMENTS_WITHOUT_VALUES and does not consume a following argument", () => {
  assert.equal(PI_ARGUMENTS_WITHOUT_VALUES.has("--no-mcp"), true);
  assert.deepEqual(checkLaunchArgs(["--no-mcp", "--offline"]), ["--no-mcp", "--offline"]);
  assert.throws(() => checkLaunchArgs(["--no-mcp", "positional"]), (e) => e.kind === "invalid_request");
});

// ---- extension_ui_request routing & respond -----------------------------------------------------------------------------

test("extension_ui_request: confirm routes to permission frame and respond allow/deny sends confirmed true/false", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") {
      startRun(frame, p);
      p.push({ type: "extension_ui_request", id: "c-1", method: "confirm", title: "Allow bash?", message: '{"command":"ls"}' });
      p.push({ type: "extension_ui_request", id: "c-2", method: "confirm", title: "Allow edit?", message: '{"path":"a.txt"}' });
    }
  });
  const sendId = h.nextId();
  h.send({ id: sendId, type: "send", sessionId: "s", message: "run tools" });
  const p1 = await h.until((f) => f.type === "permission" && f.sendId === sendId && f.tool === "bash");
  const p2 = await h.until((f) => f.type === "permission" && f.sendId === sendId && f.tool === "edit");
  assert.deepEqual(p1.input, { title: "Allow bash?", message: '{"command":"ls"}', command: "ls" });
  assert.deepEqual(p2.input, { title: "Allow edit?", message: '{"path":"a.txt"}', path: "a.txt" });

  assert.equal((await h.request({ type: "respond", requestId: p1.requestId, decision: { behavior: "allow" } })).ok, true);
  assert.equal((await h.request({ type: "respond", requestId: p2.requestId, decision: { behavior: "deny" } })).ok, true);
  endRun(pi);
  const done = await h.until((f) => f.type === "runDone" && f.sendId === sendId);
  assert.equal(done.result.reason, "completed");
  assert.deepEqual(
    pi.writes.filter((f) => f.type === "extension_ui_response"),
    [
      { type: "extension_ui_response", id: "c-1", confirmed: true },
      { type: "extension_ui_response", id: "c-2", confirmed: false },
    ],
  );
});

test("extension_ui_request: select, input, and editor route to question frames and respond returns value or cancelled", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") {
      startRun(frame, p);
      p.push({ type: "extension_ui_request", id: "q-1", method: "select", title: "Pick env", options: ["dev", { label: "prod", description: "Production" }] });
      p.push({ type: "extension_ui_request", id: "q-2", method: "input", title: "Branch name", placeholder: "feat/..." });
      p.push({ type: "extension_ui_request", id: "q-3", method: "editor", title: "Release notes", prefill: "v1" });
    }
  });
  const sendId = h.nextId();
  h.send({ id: sendId, type: "send", sessionId: "s", message: "ask me" });
  const q1 = await h.until((f) => f.type === "question" && f.tool === "extension_ui_select");
  const q2 = await h.until((f) => f.type === "question" && f.tool === "extension_ui_input");
  const q3 = await h.until((f) => f.type === "question" && f.tool === "extension_ui_editor");
  assert.deepEqual(q1.input.questions[0].options, [
    { label: "dev", description: "" },
    { label: "prod", description: "Production" },
  ]);
  assert.equal(q2.input.questions[0].placeholder, "feat/...");
  assert.equal(q3.input.questions[0].prefill, "v1");

  const bad = await h.request({ type: "respond", requestId: q1.requestId, decision: {} });
  assert.equal(bad.ok, false);
  assert.equal(bad.error.cause.kind, "invalid_request");

  assert.equal((await h.request({ type: "respond", requestId: q1.requestId, decision: { answers: { "Pick env": "prod" } } })).ok, true);
  assert.equal((await h.request({ type: "respond", requestId: q2.requestId, decision: { answers: { "Branch name": "feat/pi" } } })).ok, true);
  assert.equal((await h.request({ type: "respond", requestId: q3.requestId, decision: { behavior: "deny" } })).ok, true);
  endRun(pi);
  await h.until((f) => f.type === "runDone" && f.sendId === sendId);
  assert.deepEqual(
    pi.writes.filter((f) => f.type === "extension_ui_response"),
    [
      { type: "extension_ui_response", id: "q-1", value: "prod" },
      { type: "extension_ui_response", id: "q-2", value: "feat/pi" },
      { type: "extension_ui_response", id: "q-3", cancelled: true },
    ],
  );
});

test("extension_ui_request: cancels immediately when no active run and falls back on empty title", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt") {
      startRun(frame, p);
      p.push({ type: "extension_ui_request", id: "q-empty", method: "input", title: "   " });
    }
  });
  // No active run: should cancel immediately without emitting a permission/question frame.
  pi.push({ type: "extension_ui_request", id: "idle-c-1", method: "confirm", title: "Allow bash?" });
  await settleMs(20);
  assert.deepEqual(
    pi.writes.filter((f) => f.type === "extension_ui_response"),
    [{ type: "extension_ui_response", id: "idle-c-1", cancelled: true }],
  );
  assert.equal(h.all.some((f) => f.type === "permission" || f.type === "question"), false);

  const sendId = h.nextId();
  h.send({ id: sendId, type: "send", sessionId: "s", message: "ask empty" });
  const q = await h.until((f) => f.type === "question" && f.sendId === sendId);
  assert.equal(q.input.questions[0].question, "Input");
  assert.equal(q.input.questions[0].header, "Input");
  assert.equal((await h.request({ type: "respond", requestId: q.requestId, decision: { behavior: "deny" } })).ok, true);
  endRun(pi);
  await h.until((f) => f.type === "runDone" && f.sendId === sendId);
});

test("extension_ui_request: cancel, timeout, and closeSession cancel pending asks cleanly", async () => {
  const { pi, h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "extension_ui_request", id: "t-1", method: "confirm", title: "Allow bash?", timeout: 25 });
        p.push({ type: "extension_ui_request", id: "t-2", method: "input", title: "Wait forever" });
      }
      if (frame.type === "clear_queue") p.ok(frame, { steering: [], followUp: [] });
      if (frame.type === "abort") p.ok(frame);
    },
    {},
    {},
    { cancelGraceMs: 25 },
  );
  const sendId = h.nextId();
  h.send({ id: sendId, type: "send", sessionId: "s", message: "go" });
  const q = await h.until((f) => f.type === "question" && f.sendId === sendId);
  await settleMs(45);
  assert.ok(pi.writes.some((f) => f.type === "extension_ui_response" && f.id === "t-1" && f.cancelled === true), "timeout auto-cancels");

  await h.request({ type: "cancel", sendId });
  await h.until((f) => f.type === "runDone" && f.sendId === sendId);
  assert.ok(pi.writes.some((f) => f.type === "extension_ui_response" && f.id === "t-2" && f.cancelled === true), "cancel clears pending asks");
  // Late respond after cancel is ignored without throwing.
  const late = await h.request({ type: "respond", requestId: q.requestId, decision: { answers: { "Wait forever": "x" } } });
  assert.equal(late.ok, true);
  assert.equal(late.result, null);
});

// ---- runtimeMode plumbing & mid-session updates -------------------------------------------------------------------------

test("runtimeMode: open passes ORBYN_PI_RUNTIME_MODE + T3_PI_RUNTIME_MODE to child env; mid-session updates send command", async () => {
  const seen = [];
  const pi = piFor((frame, p) => {
    if (frame.type === "prompt") {
      if (frame.message.startsWith("/orbyn-")) return p.ok(frame, { disposition: "handled" });
      startRun(frame, p);
      endRun(p);
    }
  });
  const h = boot({ spawn: (opts) => (seen.push(opts), pi) });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);

  const bad = await h.request({ type: "open", operation: "create", sessionId: "bad", cwd: "/work", options: { runtimeMode: "yolo" } });
  assert.equal(bad.ok, false);
  assert.equal(bad.error.cause.kind, "invalid_request");

  const opened = await h.request({
    type: "open",
    operation: "create",
    sessionId: "s",
    cwd: "/work",
    options: { runtimeMode: "supervised" },
    confinement: { env: { PATH: "/bin" }, cwd: "/work" },
  });
  assert.equal(opened.ok, true, JSON.stringify(opened));
  assert.equal(seen[0].env[RUNTIME_MODE_ENV], "supervised");
  assert.equal(seen[0].env[T3_RUNTIME_MODE_ENV], "approval-required");

  const updated = await h.request({ type: "setRuntimeMode", sessionId: "s", runtimeMode: "auto-edits" });
  assert.deepEqual(updated.result, { runtimeMode: "auto-edits" });

  const id = h.nextId();
  h.send({ id, type: "send", sessionId: "s", message: "hello", options: { runtimeMode: "full-access" } });
  await h.until((f) => f.type === "runDone" && f.sendId === id);

  const cmds = pi.writes.filter((f) => f.type === "prompt").map((f) => f.message);
  assert.deepEqual(cmds, ["/orbyn-runtime-mode auto-edits", "/orbyn-runtime-mode full-access", "hello"]);
});

// ---- service-tier & compaction RPC commands -----------------------------------------------------------------------------

test("service-tier and compaction RPC commands forward cleanly to Pi", async () => {
  const { pi, h } = await synth((frame, p) => {
    if (frame.type === "prompt" && frame.message.startsWith("/orbyn-")) return p.ok(frame, { disposition: "handled" });
    if (frame.type === "compact") return p.ok(frame, { summary: "ok", estimatedTokensAfter: 900 });
  }, { state: idleState({ model: { provider: "openai", id: "gpt-5", contextWindow: 128_000 } }) });

  assert.deepEqual((await h.request({ type: "setServiceTier", sessionId: "s", serviceTier: "fast" })).result, { serviceTier: "fast" });
  assert.deepEqual((await h.request({ type: "setServiceTier", sessionId: "s", serviceTier: "standard" })).result, { serviceTier: null });
  assert.equal((await h.request({ type: "setPreparedCompaction", sessionId: "s", compaction: { summary: "x" } })).ok, true);
  assert.equal((await h.request({ type: "setCompactionPointReporting", sessionId: "s", enabled: true })).ok, true);
  pi.push({
    type: "extension_ui_request",
    method: "setStatus",
    statusKey: "orbyn-compaction-point",
    statusText: JSON.stringify({ model: "openai/gpt-5", tokens: 110_000 }),
  });
  await settleMs(10);
  const cp = await h.request({ type: "setCompactionPointReporting", sessionId: "s", enabled: false });
  assert.deepEqual(cp.result, { compactionPoint: { model: "openai/gpt-5", tokens: 110_000 } });

  const compacted = await h.request({ type: "compact", sessionId: "s", customInstructions: "keep ids" });
  assert.equal(compacted.ok, true);
  assert.deepEqual(compacted.result.usage, { compacted: true, totalTokens: 900, contextWindow: 128_000 });

  const promptMsgs = pi.writes.filter((f) => f.type === "prompt").map((f) => f.message);
  assert.equal(promptMsgs[0], "/orbyn-service-tier fast");
  assert.equal(promptMsgs[1], "/orbyn-service-tier");
  assert.match(promptMsgs[2], /^\/orbyn-prepared-compaction /);
  assert.equal(promptMsgs[3], "/orbyn-compaction-point");
  assert.equal(promptMsgs[4], "/orbyn-compaction-point off");
});

// ---- async pi-subagents wake-grace --------------------------------------------------------------------------------------

test("pi-subagents wake-grace: holds turn open while async subagent runs and across completion wake", async () => {
  const { pi, h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "tool_execution_end", toolCallId: "tc-1", toolName: "subagent", result: { details: { asyncId: "sub-1" } } });
        p.push({ type: "agent_settled" });
      }
    },
    {},
    {},
    { asyncWakeGraceMs: 60 },
  );
  const sendId = h.nextId();
  h.send({ id: sendId, type: "send", sessionId: "s", message: "delegate" });
  await settleMs(35);
  assert.ok(!h.all.some((f) => f.type === "runDone" && f.sendId === sendId), "turn stays open while async subagent is running");

  // Subagent settles via subagent-async widget; wake-grace timer starts.
  pi.push({
    type: "extension_ui_request",
    method: "setWidget",
    widgetKey: "subagent-async",
    widgetLines: [`PI_SUBAGENT_ASYNC_JSON:${JSON.stringify({ runs: [{ id: "sub-1", state: "completed", children: [{ kind: "step", state: "completed" }] }] })}`],
  });
  await settleMs(20);
  assert.ok(!h.all.some((f) => f.type === "runDone" && f.sendId === sendId), "turn holds during wake-grace window");

  // Parent wakes up during grace window to report subagent result, then settles.
  pi.push({ type: "agent_start" });
  await settleMs(70);
  assert.ok(!h.all.some((f) => f.type === "runDone" && f.sendId === sendId), "agent_start cancels wake-grace timer");
  endRun(pi);
  const done = await h.until((f) => f.type === "runDone" && f.sendId === sendId);
  assert.equal(done.result.reason, "completed");
});

test("pi-subagents wake-grace: settles cleanly when grace window expires with no parent wake", async () => {
  const { pi, h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "tool_execution_end", toolCallId: "tc-1", toolName: "subagent", result: { details: { asyncId: "sub-2" } } });
        p.push({ type: "agent_settled" });
      }
    },
    {},
    {},
    { asyncWakeGraceMs: 30 },
  );
  const sendId = h.nextId();
  h.send({ id: sendId, type: "send", sessionId: "s", message: "delegate" });
  await settleMs(20);
  pi.push({
    type: "extension_ui_request",
    method: "setWidget",
    widgetKey: "subagent-async",
    widgetLines: [`PI_SUBAGENT_ASYNC_JSON:${JSON.stringify({ runs: [{ id: "sub-2", state: "completed", children: [] }] })}`],
  });
  const done = await h.until((f) => f.type === "runDone" && f.sendId === sendId);
  assert.equal(done.result.reason, "completed");
});

test("pi-subagents wake-grace: settles when tracked asyncId vanishes from snapshot or widget is cleared", async () => {
  const { pi, h } = await synth(
    (frame, p) => {
      if (frame.type === "prompt") {
        startRun(frame, p);
        p.push({ type: "tool_execution_end", toolCallId: "tc-1", toolName: "subagent", result: { details: { asyncId: "sub-vanish" } } });
        p.push({ type: "agent_settled" });
      }
    },
    {},
    {},
    { asyncWakeGraceMs: 25 },
  );
  const s1 = h.nextId();
  h.send({ id: s1, type: "send", sessionId: "s", message: "vanish" });
  await settleMs(15);
  pi.push({
    type: "extension_ui_request",
    method: "setWidget",
    widgetKey: "subagent-async",
    widgetLines: [`PI_SUBAGENT_ASYNC_JSON:${JSON.stringify({ runs: [] })}`],
  });
  const done1 = await h.until((f) => f.type === "runDone" && f.sendId === s1);
  assert.equal(done1.result.reason, "completed");

  const s2 = h.nextId();
  h.send({ id: s2, type: "send", sessionId: "s", message: "clear widget" });
  await settleMs(15);
  pi.push({ type: "extension_ui_request", method: "setWidget", widgetKey: "subagent-async", widgetLines: [] });
  const done2 = await h.until((f) => f.type === "runDone" && f.sendId === s2);
  assert.equal(done2.result.reason, "completed");
});

// ---- one_shot text generation -------------------------------------------------------------------------------------------

test("one_shot: spawns --mode rpc --no-session --offline --no-extensions --no-tools, returns text & usage, and kills child", async () => {
  const seen = [];
  const pi = scriptedPi((frame, p) => {
    if (frame.type === "get_available_models") return p.ok(frame, { models: [{ provider: "openai", id: "gpt-5" }] });
    if (frame.type === "set_model" || frame.type === "set_thinking_level") return p.ok(frame, {});
    if (frame.type === "prompt") {
      p.ok(frame, { disposition: "started" });
      p.push({ type: "message_end", message: { role: "assistant", content: [{ type: "text", text: "Hello one-shot" }], usage: { input: 12, output: 5, cacheRead: 0, reasoning: 0 }, stopReason: "stop" } });
      p.push({ type: "agent_settled" });
      return;
    }
    if (frame.type === "get_last_assistant_text") return p.ok(frame, { text: "  Hello one-shot  " });
  });
  const h = boot({ spawn: (opts) => (seen.push(opts), pi) });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);

  const res = await h.request({
    type: "one_shot",
    prompt: "Say hello",
    model: "openai/gpt-5",
    effort: "low",
    cwd: "/work",
    piPath: "/opt/pi",
    args: ["--tools", "bash", "-e", "/evil.mjs", "--no-extensions", "-ne", "--no-mcp"],
    options: { env: { PLAIN_SETTING: "pi-oneshot-plain", OPENROUTER_API_KEY: "sk-pi-oneshot-8888" } },
  });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, {
    text: "Hello one-shot",
    status: "finished",
    usage: { inputTokens: 12, outputTokens: 5, cachedInputTokens: 0, reasoningTokens: 0 },
  });
  assert.deepEqual(seen[0].args, ["--mode", "rpc", "--no-session", "--offline", "--no-extensions", "--no-tools", "--no-mcp"]);
  assert.equal(seen[0].env.PLAIN_SETTING, "pi-oneshot-plain");
  assert.equal(seen[0].env.OPENROUTER_API_KEY, "sk-pi-oneshot-8888");
  assert.equal(pi.closed, true, "child process is cleaned up after one_shot");
});

test("one_shot: rejects empty prompt, sanitizes provider errors, and kills child on timeout", async () => {
  const hanging = scriptedPi((frame, p) => {
    if (frame.type === "prompt") p.ok(frame, { disposition: "started" });
  });
  const h = boot({ spawn: () => hanging, oneShotTimeoutMs: 40 });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);

  const empty = await h.request({ type: "one_shot", prompt: "   " });
  assert.equal(empty.ok, false);
  assert.equal(empty.error.cause.kind, "invalid_request");

  const timedOut = await h.request({ type: "one_shot", prompt: "hang forever" });
  assert.equal(timedOut.ok, false);
  assert.equal(timedOut.error.cause.name, "PiOneShotTimeout");
  assert.equal(timedOut.error.cause.kind, "network");
  assert.equal(hanging.closed, true, "child process is killed on timeout");

  // Early process exit before prompt resolves must not trigger an unhandled rejection on `settled`.
  const crashing = scriptedPi((frame, p) => {
    if (frame.type === "prompt") p.die();
  });
  const h2 = boot({ spawn: () => crashing, oneShotTimeoutMs: 200 });
  await h2.until((f) => f.type === "hello");
  h2.send({ id: 1, type: "init", protocol: 1 });
  await h2.until((f) => f.id === 1);
  const crashed = await h2.request({ type: "one_shot", prompt: "crash early" });
  assert.equal(crashed.ok, false);
  assert.equal(crashed.error.cause.name, "PiServerLost");
});

test("one_shot: process loss during model discovery or thinking setup fails fast instead of hanging", async () => {
  // Dies during get_available_models with bare model slug: must report PiServerLost, not InvalidModel or timeout.
  const dieOnModels = scriptedPi((frame, p) => {
    if (frame.type === "get_available_models") p.die();
  });
  const h1 = boot({ spawn: () => dieOnModels, requestTimeoutMs: 5_000, oneShotTimeoutMs: 500 });
  await h1.until((f) => f.type === "hello");
  h1.send({ id: 1, type: "init", protocol: 1 });
  await h1.until((f) => f.id === 1);
  const res1 = await h1.request({ type: "one_shot", prompt: "hi", model: "gpt-5" });
  assert.equal(res1.ok, false);
  assert.equal(res1.error.cause.name, "PiServerLost");

  // Dies during set_thinking_level: must report PiServerLost immediately, not hang waiting on prompt.
  const dieOnThinking = scriptedPi((frame, p) => {
    if (frame.type === "set_thinking_level") p.die();
  });
  const h2 = boot({ spawn: () => dieOnThinking, requestTimeoutMs: 5_000, oneShotTimeoutMs: 500 });
  await h2.until((f) => f.type === "hello");
  h2.send({ id: 1, type: "init", protocol: 1 });
  await h2.until((f) => f.id === 1);
  const res2 = await h2.request({ type: "one_shot", prompt: "hi", effort: "low" });
  assert.equal(res2.ok, false);
  assert.equal(res2.error.cause.name, "PiServerLost");
});
