import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PassThrough } from "node:stream";
import { test } from "node:test";
import { codexLaunch, codexLimits, codexModels, mapCodexError } from "../../src/families/codex.mjs";
import { replayCodex } from "./replayCodex.mjs";
import { handshake, settle } from "../support/harness.mjs";
import { basicEngine, boot, engine, fakeServer, fixture, open, ready, runs, send } from "./codexHelpers.mjs";

// A stand-in's folder is only removable once the OS has released it. On Windows the host kills
// the `codex.cmd` wrapper, not the `node.exe` grandchild it started; that grandchild keeps the
// folder as its working directory until it reads EOF on the stdin the host closed, a few
// milliseconds later. rmSync's own retries do not cover it: Node's rimraf retries only
// ENOTEMPTY/EEXIST/EPERM, and a busy folder answers EBUSY, which it throws at once
// (Node 22 internal/fs/rimraf.js _rmdirSync). Retry the removal, bounded, and rethrow.
const releasable = new Set(["EBUSY", "EPERM", "ENOTEMPTY"]);

async function removeReleased(dir, budgetMs = 5_000) {
  const deadline = Date.now() + budgetMs;
  for (let wait = 10; ; wait = Math.min(wait * 2, 250)) {
    try {
      rmSync(dir, { recursive: true, force: true });
      return;
    } catch (cause) {
      if (!releasable.has(cause.code) || Date.now() >= deadline) throw cause;
      await new Promise((resolve) => setTimeout(resolve, wait));
    }
  }
}


test("Windows launcher: PATH and PATHEXT resolve codex, a .cmd runs under cmd.exe, other platforms are unchanged", () => {
  const env = { Path: "C:\\bin;C:\\npm", PathExt: ".EXE;.CMD", comspec: "C:\\Windows\\System32\\cmd.exe" };
  const only = (hit) => ({ platform: "win32", exists: (path) => path === hit });
  assert.deepEqual(codexLaunch("codex", env, only("C:\\npm\\codex.CMD")), { command: "C:\\Windows\\System32\\cmd.exe", args: ["/d", "/c", "C:\\npm\\codex.CMD"] });
  assert.deepEqual(codexLaunch("codex", env, only("C:\\bin\\codex.EXE")), { command: "C:\\bin\\codex.EXE", args: [] });
  assert.deepEqual(codexLaunch("C:\\Program Files\\OpenAI\\codex.cmd", env, only("C:\\Program Files\\OpenAI\\codex.cmd")).args, ["/d", "/c", "@", "C:\\Program Files\\OpenAI\\codex.cmd"]);
  assert.deepEqual(codexLaunch("codex", env, only("nothing")), { command: "codex", args: [] }, "unresolved: let spawn report it");
  assert.deepEqual(codexLaunch("codex", env, { platform: "darwin" }), { command: "codex", args: [] });
});

test("confinement: argvPrefix prefixes the app-server command and env is the whole environment", async () => {
  const replay = replayCodex(fixture("simple"));
  const h = boot({ spawn: replay.spawn });
  await handshake(h);
  const confinement = { argvPrefix: ["/usr/bin/sandbox-exec", "-f", "/p.sb", "--"], env: { PATH: "/bin", HOME: "/h", ORBYN_WORKER_ID: "w-1" }, cwd: "/work", writeRoots: ["/work"] };
  const opened = await open(h, { options: { model: replay.model(), codexPath: "/opt/codex", env: { ORBYN_TEST_ADDED: "orbyn-added-secret" } }, confinement });
  assert.equal(opened.ok, true);
  const [spawn] = replay.spawns;
  assert.equal(spawn.command, "/usr/bin/sandbox-exec");
  assert.deepEqual(spawn.args, ["-f", "/p.sb", "--", "/opt/codex", "app-server", "-c", "thread_unload_delay_secs=0"]);
  assert.deepEqual(spawn.env, { PATH: "/bin", HOME: "/h", ORBYN_WORKER_ID: "w-1", ORBYN_TEST_ADDED: "orbyn-added-secret" });
  assert.equal(spawn.cwd, "/work");
  const added = h.all.find((frame) => frame.type === "log" && frame.event.type === "envAdded");
  assert.deepEqual(added.event.keys, ["ORBYN_TEST_ADDED"]);
  const logged = JSON.stringify(h.all);
  assert.ok(!logged.includes("w-1"), "no confinement environment values are logged");
  assert.ok(!logged.includes("orbyn-added-secret"), "no options.env values are logged");
});

test("without confinement the host environment is used; options.env additions are logged", async () => {
  process.env.ORBYN_CODEX_TEST = "host";
  const replay = replayCodex(fixture("simple"));
  const h = boot({ spawn: replay.spawn });
  await handshake(h);
  await open(h, { options: { model: replay.model(), env: { ORBYN_TEST_ADDED: "1" } } });
  const [spawn] = replay.spawns;
  assert.equal(spawn.command, "codex");
  assert.equal(spawn.env.ORBYN_CODEX_TEST, "host");
  assert.equal(spawn.env.ORBYN_TEST_ADDED, "1");
  delete process.env.ORBYN_CODEX_TEST;
});

test("open refusals start nothing: bad prefix, bad operation, resume/fork without an engine session", async () => {
  const replay = replayCodex(fixture("simple"));
  const h = boot({ spawn: replay.spawn });
  await handshake(h);
  const refuse = async (id, request, options = {}) => {
    h.send({ id, type: "open", operation: "create", sessionId: `s${id}`, cwd: "/work", options, ...request });
    return h.next((frame) => frame.id === id);
  };
  const badPrefix = await refuse(2, { confinement: { argvPrefix: ["ok", ""] } });
  assert.equal(badPrefix.error.cause.kind, "invalid_request");
  const badMode = await refuse(3, {}, { mode: "full-access" });
  assert.equal(badMode.error.cause.kind, "invalid_request");
  const noResume = await refuse(4, { operation: "resume" });
  assert.equal(noResume.error.cause.kind, "invalid_request");
  const noFork = await refuse(5, { operation: "fork" });
  assert.equal(noFork.error.cause.kind, "invalid_request");
  const unknown = await refuse(6, { operation: "branch" });
  assert.equal(unknown.error.cause.kind, "unsupported");
  const never = await refuse(7, {}, { approvalPolicy: "never" });
  assert.equal(never.error.cause.kind, "invalid_request");
  assert.equal(replay.spawns.length, 0);
});

test("a late respond is ignored and logged, never sent to the engine", async () => {
  const { replay, h } = await ready("simple");
  await send(h, replay, 0);
  h.send({ id: 4, type: "respond", requestId: "p-99", decision: { behavior: "allow" } });
  assert.equal((await h.next((frame) => frame.id === 4)).ok, true);
  assert.ok(h.all.some((frame) => frame.type === "log" && frame.event.type === "lateRespond"));
  assert.ok(!replay.outbound.some((frame) => frame.method === undefined));
});

test("cancel refuses a pending approval and ends the run cancelled", async () => {
  let turn = 0;
  const decisions = [];
  const fake = fakeServer((message, reply, state) => {
    if (message.method === "initialize") return reply({ id: message.id, result: { userAgent: "codex_cli/app-server/0.156.1" } });
    if (message.method === "thread/start") return reply({ id: message.id, result: { thread: { id: "thread-1" } } });
    if (message.method === "turn/start") {
      const turnId = `turn-${turn++}`;
      reply({ id: message.id, result: { turn: { id: turnId } } });
      queueMicrotask(() => reply({ method: "item/commandExecution/requestApproval", id: 0, params: { threadId: "thread-1", turnId, itemId: "item-1", command: "touch x", availableDecisions: ["accept", "decline", "cancel"] } }));
      return;
    }
    if (message.method === "turn/interrupt") {
      reply({ id: message.id, result: {} });
      queueMicrotask(() => reply({ method: "turn/completed", params: { threadId: "thread-1", turn: { id: "turn-0", status: "interrupted", error: null } } }));
      return;
    }
    if (message.method === undefined) {
      decisions.push(message.result?.decision);
      return;
    }
    return reply({ id: message.id, result: {} });
  });
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna" } });
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  assert.equal((await h.next((frame) => frame.id === 3)).ok, true);
  await h.next((frame) => frame.type === "permission");
  h.send({ id: 4, type: "cancel", sendId: 3 });
  assert.deepEqual((await h.next((frame) => frame.id === 4)).result, { cancelled: true });
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.equal(done.result.reason, "cancelled");
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.deepEqual(decisions, ["cancel"]);
});

test("models lists model/list with efforts from a throwaway process that is closed again", async () => {
  const fake = fakeServer(engine({
    "model/list": (message, reply) => reply({ id: message.id, result: { data: [
      { model: "gpt-6-luna", displayName: "GPT-6 Luna", isDefault: true, supportedReasoningEfforts: [{ reasoningEffort: "low" }, { reasoningEffort: "high" }], defaultReasoningEffort: "high" },
      { model: "gpt-6-sol", displayName: "GPT-6 Sol", isDefault: false, supportedReasoningEfforts: [{ reasoningEffort: "medium" }], defaultReasoningEffort: "medium" },
    ], nextCursor: null } }),
    "account/read": (message, reply) => reply({ id: message.id, result: { account: { type: "chatgpt", planType: "plus", email: "a@example.test" }, requiresOpenaiAuth: true } }),
  }));
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  h.send({ id: 5, type: "models", cwd: "/work" });
  const response = await h.next((frame) => frame.id === 5);
  assert.equal(response.ok, true, JSON.stringify(response));
  assert.deepEqual(response.result.models.map((model) => [model.id, model.name, model.isDefault, model.defaultEffort]), [
    ["gpt-6-luna", "GPT-6 Luna", true, "high"],
    ["gpt-6-sol", "GPT-6 Sol", false, "medium"],
  ]);
  assert.deepEqual(response.result.models[0].efforts, [
    { id: "low", label: "Low" },
    { id: "high", label: "High", isDefault: true },
  ]);
  assert.deepEqual(response.result.account, { type: "chatgpt", planType: "plus", email: "a@example.test" });
  assert.equal(fake.state.children[0].killed, true, "the throwaway process was closed");
});

test("models: gpt-6-astra keeps the default effort its upstream model/list reports", async () => {
  const fake = fakeServer(engine({
    "model/list": (message, reply) => reply({ id: message.id, result: { data: [
      { model: "gpt-6-astra", displayName: "GPT-6 Astra", isDefault: true, supportedReasoningEfforts: [{ reasoningEffort: "low" }, { reasoningEffort: "medium" }, { reasoningEffort: "high" }], defaultReasoningEffort: "low" },
    ], nextCursor: null } }),
    "account/read": (message, reply) => reply({ id: message.id, result: { account: { type: "chatgpt", planType: "plus", email: "a@example.test" }, requiresOpenaiAuth: true } }),
  }));
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  h.send({ id: 5, type: "models", cwd: "/work" });
  const response = await h.next((frame) => frame.id === 5);
  assert.equal(response.ok, true, JSON.stringify(response));
  assert.equal(response.result.models[0].defaultEffort, "low", "the upstream model schema's default is used, not a hard-coded override");
  assert.deepEqual(response.result.models[0].efforts, [
    { id: "low", label: "Low", isDefault: true },
    { id: "medium", label: "Medium" },
    { id: "high", label: "High" },
  ]);
});

test("acceptance: requested model and effort reach turn/start unchanged", async () => {
  const fake = fakeServer(engine());
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna", effort: "high" } });
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((frame) => frame.id === 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  const turn = fake.state.frames.find((frame) => frame.method === "turn/start");
  assert.equal(turn.params.model, "gpt-6-luna", "the requested model reaches turn/start unchanged");
  assert.equal(turn.params.effort, "high", "the requested effort reaches turn/start unchanged");
});

test("acceptance: no requested effort means no effort on turn/start, never an invented default", async () => {
  const fake = fakeServer(engine());
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna" } });
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((frame) => frame.id === 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  const turn = fake.state.frames.find((frame) => frame.method === "turn/start");
  assert.equal(turn.params.model, "gpt-6-luna");
  assert.equal("effort" in turn.params, false, "no effort was requested, so none is sent or defaulted");
});

test("usage maps account/rateLimits/read to windows and a plan label", async () => {
  const fake = fakeServer(engine({
    "account/rateLimits/read": (message, reply) => reply({ id: message.id, result: {
      rateLimits: { planType: "plus", primary: { usedPercent: 12.5, resetsAt: 1_800_000_000, windowDurationMins: 300 }, secondary: { usedPercent: 60, resetsAt: 1_800_600_000 } },
      rateLimitsByLimitId: null,
    } }),
  }));
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  h.send({ id: 5, type: "usage" });
  const response = await h.next((frame) => frame.id === 5);
  assert.equal(response.ok, true, JSON.stringify(response));
  assert.equal(response.result.usage, null);
  assert.ok(response.result.limits.checkedAt);
  assert.deepEqual(response.result.limits.windows.map((window) => [window.id, window.kind, window.usedPercent]), [
    ["primary", "session", 12.5],
    ["secondary", "weekly", 60],
  ]);
  assert.equal(response.result.limits.authLabel, "ChatGPT Plus Subscription");
  assert.equal(fake.state.children[0].killed, true);
});

test("error mapping covers auth, rate limits, network, invalid requests, unsupported and lost sessions", () => {
  const kind = (cause) => mapCodexError(cause).kind;
  assert.equal(kind(Object.assign(new Error("not logged in"), { name: "CodexRequestError", code: -32000 })), "auth");
  assert.equal(kind(Object.assign(new Error("429 usage limit reached"), { name: "CodexRequestError" })), "rate_limit");
  assert.equal(kind(Object.assign(new Error("fetch failed: ECONNRESET"), { name: "Error", code: "ECONNRESET" })), "network");
  assert.equal(kind(Object.assign(new Error("invalid params for turn/start"), { name: "CodexRequestError", code: -32602 })), "invalid_request");
  assert.equal(kind(Object.assign(new Error("Method not found"), { name: "CodexRequestError", code: -32601 })), "unsupported");
  assert.equal(kind(new Error("thread not found")), "session_lost");
  assert.equal(kind(Object.assign(new Error("Server overloaded; retry later."), { name: "CodexRequestError", code: -32001 })), "network");
  const managed = mapCodexError(new Error("subscription_sharing_usage_limit_exceeded"));
  assert.equal(managed.kind, "rate_limit");
  assert.match(managed.message, /usage limit/);
  assert.equal(kind(new Error("something else")), "engine");
});

test("resume of a thread the engine no longer has is session_lost", async () => {
  const fake = fakeServer(engine({
    "thread/resume": (message, reply) => reply({ id: message.id, error: { code: -32004, message: "thread not found" } }),
  }));
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "resume", sessionId: "s", engineSessionId: "gone", cwd: "/work", options: { model: "gpt-6-luna" } });
  const response = await h.next((frame) => frame.id === 2);
  assert.equal(response.ok, false);
  assert.equal(response.error.cause.kind, "session_lost");
  assert.equal(fake.state.children[0].killed, true, "the failed open stopped its process");
});

test("attachments by path travel as localImage/localAudio input", async () => {
  const fake = fakeServer(engine());
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna" } });
  h.send({ id: 3, type: "send", sessionId: "s", message: { text: "look", attachments: [{ path: "/tmp/a.png", mimeType: "image/png" }, { path: "/tmp/b.wav", mimeType: "audio/wav" }] } });
  assert.equal((await h.next((frame) => frame.id === 3)).ok, true);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  const turn = fake.state.frames.find((frame) => frame.method === "turn/start");
  assert.deepEqual(turn.params.input, [
    { type: "text", text: "look" },
    { type: "localImage", path: "/tmp/a.png" },
    { type: "localAudio", path: "/tmp/b.wav" },
  ]);
});

test("readHistory returns the engine's thread turns untouched", async () => {
  const fake = fakeServer(engine({
    "thread/read": (message, reply) => reply({ id: message.id, result: { thread: { id: message.params.threadId, turns: [{ id: "turn-1", status: "completed" }] } } }),
  }));
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna" } });
  h.send({ id: 3, type: "readHistory", sessionId: "s" });
  const response = await h.next((frame) => frame.id === 3);
  assert.equal(response.ok, true, JSON.stringify(response));
  assert.deepEqual(response.result, { turns: [{ id: "turn-1", status: "completed" }] });
});

test("the fork request sends thread/fork with lastTurnId and returns the new thread id", async () => {
  const fake = fakeServer(engine());
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna" } });
  h.send({ id: 3, type: "fork", sessionId: "s", atTurn: "turn-0" });
  const response = await h.next((frame) => frame.id === 3);
  assert.equal(response.ok, true, JSON.stringify(response));
  assert.deepEqual(response.result, { engineSessionId: "thread-fork" });
  const fork = fake.state.frames.find((frame) => frame.method === "thread/fork");
  assert.equal(fork.params.threadId, "thread-1");
  assert.equal(fork.params.lastTurnId, "turn-0");
});

test("a process exit mid-run fails the run once, marks the thread broken and refuses the next send", async () => {
  let child;
  const fake = fakeServer((message, reply, state) => {
    child = state.children.at(-1);
    if (message.method === "turn/start") {
      reply({ id: message.id, result: { turn: { id: "turn-1" } } });
      return;
    }
    return basicEngine(message, reply, state);
  });
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna" } });
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((frame) => frame.id === 3);
  child.stdout.end();
  child.emit("exit", 1, null);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.equal(done.ok, false);
  assert.equal(done.result.threadDisposition, "broken");
  assert.equal(done.error.cause.kind, "engine");
  await settle();
  assert.equal(runs(h, 3).length, 1);
  h.send({ id: 4, type: "send", sessionId: "s", message: "again" });
  assert.equal((await h.next((frame) => frame.id === 4)).error.cause.kind, "session_lost");
});

test("codexModels and codexLimits guard their input", () => {
  assert.deepEqual(codexModels({ data: [] }).models, []);
  assert.equal(codexLimits({ rateLimits: { primary: null } }).windows.length, 0);
  assert.equal(codexLimits({ rateLimits: { limitId: "codex-other", primary: { usedPercent: 3 } } }).windows.length, 0);
});

test("a subagent still running when the parent turn completes holds the run until it ends", async () => {
  const fake = fakeServer((message, reply, state) => {
    state.turn ??= 0;
    if (message.method === "initialize") return reply({ id: message.id, result: { userAgent: "codex_cli/app-server/0.156.1" } });
    if (message.method === "thread/start") return reply({ id: message.id, result: { thread: { id: "thread-root" } } });
    if (message.method === "turn/start") {
      const turnId = `turn-${state.turn++}`;
      reply({ id: message.id, result: { turn: { id: turnId } } });
      queueMicrotask(() => {
        reply({ method: "turn/started", params: { threadId: "thread-root", turn: { id: turnId } } });
        reply({ method: "thread/status/changed", params: { threadId: "thread-child", status: { type: "active", activeFlags: [] } } });
        reply({ method: "turn/completed", params: { threadId: "thread-root", turn: { id: turnId, status: "completed", error: null } } });
      });
      setTimeout(() => reply({ method: "thread/status/changed", params: { threadId: "thread-child", status: { type: "idle" } } }), 20);
      return;
    }
    if (message.method === "turn/interrupt") return reply({ id: message.id, result: {} });
    return reply({ id: message.id, result: {} });
  });
  const h = boot({ spawn: fake.spawn, wakeGraceMs: 10 });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna" } });
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  assert.equal((await h.next((frame) => frame.id === 3)).ok, true);
  await h.next((frame) => frame.type === "background" && frame.event.type === "started");
  await settle(25);
  assert.equal(runs(h, 3).length, 0, "the run is held while the agent runs");
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.equal(done.result.reason, "completed");
  assert.ok(h.all.some((frame) => frame.type === "background" && frame.event.type === "ended"));
  await settle();
  assert.equal(runs(h, 3).length, 1);
});

test("options.mcpServers travels as mcp_servers.* thread config, and developerInstructions is passed", async () => {
  const fake = fakeServer(engine());
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna", developerInstructions: "Be brief.", mcpServers: { orbyn: { url: "http://127.0.0.1:1/mcp", tool_timeout_sec: 30 } } } });
  const start = fake.state.frames.find((frame) => frame.method === "thread/start");
  assert.equal(start.params.developerInstructions, "Be brief.");
  assert.deepEqual(start.params.config, { "mcp_servers.orbyn": { url: "http://127.0.0.1:1/mcp", tool_timeout_sec: 30 } });
});

test("a turn failure maps codexErrorInfo to a kind and reads the reset time from its text", async () => {
  const fake = fakeServer((message, reply, state) => {
    if (message.method === "initialize") return reply({ id: message.id, result: { userAgent: "codex_cli/app-server/0.156.1" } });
    if (message.method === "thread/start") return reply({ id: message.id, result: { thread: { id: "thread-1" } } });
    if (message.method === "turn/start") {
      reply({ id: message.id, result: { turn: { id: "turn-1" } } });
      queueMicrotask(() => reply({ method: "turn/completed", params: { threadId: "thread-1", turn: { id: "turn-1", status: "failed", error: { message: "Usage limit reached. Try again at 11:59 PM.", codexErrorInfo: { usageLimitExceeded: {} } } } } }));
      return;
    }
    return reply({ id: message.id, result: {} });
  });
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna" } });
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((frame) => frame.id === 3);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.equal(done.ok, false);
  assert.equal(done.result.reason, "failed");
  assert.equal(done.error.cause.kind, "rate_limit");
  assert.equal(done.result.retry.why, "rate_limit");
  assert.ok(typeof done.result.retry.resetsAt === "number");
});

test("the default spawn runs a stand-in app-server over real stdio", async () => {
  const dir = mkdtempSync(join(tmpdir(), "orbyn-codex-"));
  const script = join(dir, "fake-app-server.mjs");
  const wrapper = join(dir, process.platform === "win32" ? "codex.cmd" : "codex");
  writeFileSync(
    script,
    `import { createInterface } from "node:readline";
const out = (frame) => process.stdout.write(JSON.stringify(frame) + "\\n");
createInterface({ input: process.stdin }).on("line", (line) => {
  if (line.trim() === "") return;
  const message = JSON.parse(line);
  if (message.method === "initialize") return out({ id: message.id, result: { userAgent: "codex_cli/app-server/0.156.1", codexHome: "/home/u/.codex", platformFamily: "unix", platformOs: "linux" } });
  if (message.method === "thread/start") return out({ id: message.id, result: { thread: { id: "real-thread" } } });
  if (message.method === "turn/start") {
    out({ id: message.id, result: { turn: { id: "real-turn" } } });
    queueMicrotask(() => {
      out({ method: "turn/started", params: { threadId: "real-thread", turn: { id: "real-turn" } } });
      out({ method: "item/agentMessage/delta", params: { threadId: "real-thread", turnId: "real-turn", itemId: "item-1", delta: "hello" } });
      out({ method: "turn/completed", params: { threadId: "real-thread", turn: { id: "real-turn", status: "completed", error: null } } });
    });
    return;
  }
  if (message.id !== undefined) out({ id: message.id, result: {} });
});
`,
  );
  const quotedNode = `"${process.execPath}"`;
  const quotedScript = `"${script}"`;
  writeFileSync(wrapper, process.platform === "win32" ? `@${quotedNode} ${quotedScript} %*\r\n` : `#!/bin/sh\nexec ${quotedNode} ${quotedScript} "$@"\n`);
  if (process.platform !== "win32") chmodSync(wrapper, 0o755);
  try {
    const h = boot({});
    await handshake(h);
    await open(h, { cwd: dir, options: { codexPath: wrapper, model: "gpt-6-luna" } });
    h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
    assert.equal((await h.next((frame) => frame.id === 3)).ok, true);
    const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
    assert.equal(done.result.reason, "completed");
    assert.ok(h.all.some((frame) => frame.type === "delta" && frame.update.params?.delta === "hello"));
    h.send({ id: 4, type: "close" });
    await h.next((frame) => frame.id === 4);
  } finally {
    await removeReleased(dir);
  }
});

test("models uses its own throwaway process even when the confinement is already open", async () => {
  const fake = fakeServer(engine({
    "model/list": (message, reply) => reply({ id: message.id, result: { data: [{ model: "gpt-6-luna", displayName: "GPT-6 Luna", supportedReasoningEfforts: [{ reasoningEffort: "high" }], defaultReasoningEffort: "high" }], nextCursor: null } }),
  }));
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna" } });
  const sessionChild = fake.state.children[0];
  h.send({ id: 5, type: "models", cwd: "/work" });
  assert.equal((await h.next((frame) => frame.id === 5)).ok, true);
  assert.equal(fake.state.children.length, 2);
  assert.equal(fake.state.children[1].killed, true, "the throwaway process is closed");
  assert.equal(sessionChild.killed, false, "the session process is not");
  h.send({ id: 6, type: "send", sessionId: "s", message: "hi" });
  assert.equal((await h.next((frame) => frame.id === 6)).ok, true);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 6);
});

test("a missing codex binary is a plain engine error", async () => {
  const spawn = () => {
    const child = new EventEmitter();
    child.stdin = new PassThrough();
    child.stdout = new PassThrough();
    child.stderr = new PassThrough();
    child.kill = () => {
      child.stdout.end();
      child.emit("exit", 1, null);
      return true;
    };
    queueMicrotask(() => child.emit("error", Object.assign(new Error("spawn codex ENOENT"), { code: "ENOENT" })));
    return child;
  };
  const h = boot({ spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: "/work", options: {} });
  const response = await h.next((frame) => frame.id === 2);
  assert.equal(response.ok, false);
  assert.equal(response.error.cause.kind, "engine");
  assert.match(response.error.cause.message, /not installed/);
});

test("workspace-write mode and the stricter asking policy reach turn/start", async () => {
  const fake = fakeServer(engine());
  const h = boot({ spawn: fake.spawn });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna", mode: "workspace-write", approvalPolicy: "untrusted" } });
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((frame) => frame.id === 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  const turn = fake.state.frames.find((frame) => frame.method === "turn/start");
  assert.equal(turn.params.approvalPolicy, "untrusted");
  assert.deepEqual(turn.params.sandboxPolicy, { type: "workspaceWrite" });
});

test("held run handles a malformed turn/completed notification without params.turn", async () => {
  const fake = fakeServer(engine({
    "turn/start": (message, reply) => {
      const threadId = message.params.threadId;
      reply({ id: message.id, result: { turn: { id: "turn-1" } } });
      queueMicrotask(() => {
        reply({ method: "turn/started", params: { threadId, turn: { id: "turn-1" } } });
        reply({ method: "thread/started", params: { thread: { id: "sub-1", parentThreadId: threadId } } });
        reply({ method: "turn/completed", params: { threadId, turn: { id: "turn-1", status: "completed", error: null } } });
        reply({ method: "thread/status/changed", params: { threadId: "sub-1", status: { type: "idle" } } });
        reply({ method: "turn/completed", params: { threadId } });
      });
    },
  }));
  const h = boot({ spawn: fake.spawn, wakeGraceMs: 5_000 });
  await handshake(h);
  await open(h, { options: { model: "gpt-6-luna" } });
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  assert.equal((await h.next((frame) => frame.id === 3)).ok, true);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.equal(done.ok, false);
  assert.equal(done.result.reason, "failed");
});
