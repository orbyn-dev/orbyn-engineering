import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { acpLaunch, acpModelCatalog, ACP_PROTOCOL_VERSION, acpStderrExcerpt, deleteEnvKey, parseCompactCommand } from "../../src/families/acp.mjs";
import { AGENT, boot, deltas, open, replayAcp, runs, scripted, turn } from "./replayAcp.mjs";
import { handshake, settle } from "../support/harness.mjs";

const WORKSPACE = "/work";

const fixture = (name) => fileURLToPath(new URL(`../fixtures/acp/${name}.ndjson`, import.meta.url));

function scenario(name) {
  const replay = replayAcp(fixture(name), { workspace: WORKSPACE });
  const h = boot({ spawn: replay.spawn });
  return { replay, h };
}

async function ready(name, extra = {}) {
  const { replay, h } = scenario(name);
  await handshake(h);
  const opened = await open(h, extra);
  assert.equal(opened.ok, true, JSON.stringify(opened));
  assert.equal(opened.result.engineSessionId, replay.sessionId());
  return { replay, h, opened };
}

// ---------------------------------------------------------------------------------------------
// Recorded transcripts. Each test drives the host protocol and the replay harness feeds the
// recorded agent wire; the harness checks every frame the host writes.
// ---------------------------------------------------------------------------------------------

test("hello names the family, the ACP protocol version and the requests it implements", async () => {
  const { h, replay } = scenario("simple");
  const hello = await h.next((frame) => frame.type === "hello");
  assert.equal(hello.family, "acp");
  assert.equal(hello.sdk.name, "agent-client-protocol");
  assert.equal(hello.sdk.version, String(ACP_PROTOCOL_VERSION));
  assert.deepEqual(hello.capabilities, ["steer", "models", "listSessions"]);
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.next((frame) => frame.id === 1);
  await open(h);
  const initialize = replay.sent("initialize")[0];
  assert.equal(initialize.params.protocolVersion, 2);
  assert.equal(initialize.params.clientInfo.name, "Orbyn");
  // The agent keeps its own tools under the core's confinement: this host offers no filesystem
  // and no terminal, deliberately unlike T3 (clientPolicy/clientTerminals).
  assert.equal(initialize.params.clientCapabilities.fs, undefined);
  assert.equal(initialize.params.clientCapabilities.terminal, undefined);
  assert.deepEqual(initialize.params.clientCapabilities.elicitation, { form: {} });
  await settle();
  assert.deepEqual(replay.failures, []);
});

test("simple: thoughts and message chunks pass through untouched and one run completes", async () => {
  const { replay, h } = await ready("simple");
  const { sendId } = await turn(h, replay, 0);
  const accepted = h.all.find((frame) => frame.id === sendId);
  assert.equal(accepted.result.engineSessionId, replay.sessionId());
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === sendId);
  assert.equal(done.ok, true);
  assert.deepEqual(done.result, { reason: "completed", threadDisposition: "reusable" });
  const updates = deltas(h, sendId).map((frame) => frame.update);
  assert.deepEqual(
    updates.map((update) => update.sessionUpdate),
    ["agent_thought_chunk", "agent_thought_chunk", "agent_message_chunk", "agent_message_chunk"],
  );
  assert.deepEqual(updates[2], {
    sessionUpdate: "agent_message_chunk",
    content: { type: "text", text: "fixture simple " },
  });
  await settle();
  assert.equal(runs(h, sendId).length, 1);
  replay.done();
});

test("multi_turn: one process serves both prompts and each send ends exactly once", async () => {
  const { replay, h } = await ready("multi_turn");
  const first = await turn(h, replay, 0);
  const firstDone = await h.next((frame) => frame.type === "runDone" && frame.sendId === first.sendId);
  assert.equal(firstDone.result.reason, "completed");
  const second = await turn(h, replay, 1);
  const secondDone = await h.next((frame) => frame.type === "runDone" && frame.sendId === second.sendId);
  assert.equal(secondDone.result.reason, "completed");
  await settle();
  assert.equal(runs(h, first.sendId).length, 1);
  assert.equal(runs(h, second.sendId).length, 1);
  assert.equal(replay.sent("session/prompt").length, 2);
  replay.done();
});

test("queued_turn: the second prompt is a new send after the first run ended", async () => {
  const { replay, h } = await ready("queued_turn");
  const first = await turn(h, replay, 0);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === first.sendId);
  const second = await turn(h, replay, 1);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === second.sendId);
  await settle();
  assert.deepEqual(replay.sent("session/prompt").map((frame) => frame.params.prompt), [
    [{ type: "text", text: "Respond with exactly: first fixture turn complete" }],
    [{ type: "text", text: "Respond with exactly: second fixture turn complete" }],
  ]);
  replay.done();
});

test("message_steering: steer cancels the prompt, prompts the new text, and the run ends once", async () => {
  const { replay, h } = await ready("message_steering");
  const first = await turn(h, replay, 0);
  const partial = await h.next((frame) => frame.type === "delta" && frame.sendId === first.sendId);
  assert.equal(partial.update.content.text, "ste");
  h.send({ id: 40, type: "steer", sendId: first.sendId, messageId: "m-1", text: replay.promptTexts()[1] });
  const steered = await h.next((frame) => frame.id === 40);
  assert.deepEqual(steered.result, { outcome: "accepted", messageId: "m-1" });
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === first.sendId);
  assert.equal(done.result.reason, "completed");
  assert.equal(done.ok, true);
  await settle();
  assert.equal(runs(h, first.sendId).length, 1, "a steer never ends the run");
  assert.deepEqual(replay.methods().filter((method) => method === "session/cancel"), ["session/cancel"]);
  assert.deepEqual(replay.sent("session/prompt")[1].params.prompt, [
    { type: "text", text: "Actually, respond with exactly: steering fixture observed" },
  ]);
  replay.done();
});

test("tool_call_read_only: tool calls stream as deltas and the turn completes", async () => {
  const { replay, h } = await ready("tool_call_read_only");
  const { sendId } = await turn(h, replay, 0);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === sendId);
  const updates = deltas(h, sendId).map((frame) => frame.update);
  assert.deepEqual(updates.map((update) => update.sessionUpdate), [
    "agent_message_chunk",
    "tool_call",
    "tool_call_update",
    "tool_call_update",
    "tool_call",
    "tool_call_update",
    "agent_message_chunk",
  ]);
  assert.equal(updates[1].toolCallId, "read-package");
  assert.deepEqual(updates[1].rawInput, { path: "/tmp/claude-replay-tool_call_read_only/package.json" });
  assert.deepEqual(updates[3].rawOutput, { content: '{"name":"cursor-read-only-fixture"}' });
  replay.done();
});

test("tool_call_read_only_on_request: the ask is a permission frame and allow is allow_once", async () => {
  const { replay, h } = await ready("tool_call_read_only_on_request");
  const { sendId } = await turn(h, replay, 0);
  const ask = await h.next((frame) => frame.type === "permission" && frame.sendId === sendId);
  assert.equal(ask.tool, "Write probe file");
  assert.equal(ask.input.toolCall.toolCallId, "write-probe");
  // The request named the call by id only; the tracked tool_call supplies the input (T3:
  // withTrackedPermissionToolCall).
  assert.deepEqual(ask.input.toolCall.rawInput, {
    command: "printf 'codex app-server approval fixture' > .codex-probe-write-action.txt",
  });
  assert.deepEqual(ask.options.map((option) => option.kind), ["allow_once", "allow_always", "reject_once"]);
  assert.deepEqual(ask.options.map((option) => option.optionId), ["allow-once", "allow-always", "reject-once"]);
  h.send({ id: 30, type: "respond", requestId: ask.requestId, decision: { behavior: "allow" } });
  assert.deepEqual((await h.next((frame) => frame.id === 30)).result, null);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === sendId);
  assert.equal(done.result.reason, "completed");
  await settle();
  assert.equal(runs(h, sendId).length, 1);
  assert.deepEqual(replay.outboundResponses, [
    { method: "session/request_permission", result: { outcome: { outcome: "selected", optionId: "allow-once" } } },
  ]);
  replay.done();
});

test("turn_interrupt: cancel sends session/cancel and the run ends cancelled exactly once", async () => {
  const { replay, h } = await ready("turn_interrupt");
  const { sendId } = await turn(h, replay, 0);
  h.send({ id: 50, type: "cancel", sendId });
  assert.deepEqual((await h.next((frame) => frame.id === 50)).result, { cancelled: true });
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === sendId);
  assert.deepEqual(done.result, { reason: "cancelled", threadDisposition: "reusable" });
  await settle();
  assert.equal(runs(h, sendId).length, 1);
  replay.done();
});

test("todo_list: plan updates pass through and the turn completes", async () => {
  const { replay, h } = await ready("todo_list");
  const { sendId } = await turn(h, replay, 0);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === sendId);
  const plans = deltas(h, sendId).filter((frame) => frame.update.sessionUpdate === "plan");
  assert.equal(plans.length, 2);
  assert.deepEqual(plans[0].update.entries.map((entry) => [entry.content, entry.status]), [
    ["Inspect package.json", "in_progress"],
    ["Inspect tsconfig.json", "pending"],
    ["Report completion", "pending"],
  ]);
  assert.deepEqual(plans[1].update.entries.map((entry) => entry.status), ["completed", "completed", "completed"]);
  replay.done();
});

test("acp_elicitation: a form becomes a question frame and the answer is the recorded accept", async () => {
  const { replay, h } = await ready("acp_elicitation");
  const { sendId } = await turn(h, replay, 0);
  const question = await h.next((frame) => frame.type === "question" && frame.sendId === sendId);
  assert.equal(question.tool, "AskUserQuestion");
  const asked = question.input.questions[0];
  assert.equal(asked.question, "Should this fixture prefer strict schemas or UI flexibility?");
  assert.equal(asked.header, "Fixture");
  assert.deepEqual(asked.options.map((option) => option.label), ["Strict schemas (Recommended)", "UI flexibility"]);
  h.send({ id: 60, type: "respond", requestId: question.requestId, decision: { answers: { [asked.question]: "Strict schemas (Recommended)" } } });
  assert.deepEqual((await h.next((frame) => frame.id === 60)).result, null);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === sendId);
  assert.equal(done.result.reason, "completed");
  await settle();
  replay.done();
});

test("acp_titled_multiselect: comma-joined answers map back to the recorded titles and values", async () => {
  const { replay, h } = await ready("acp_titled_multiselect");
  const { sendId } = await turn(h, replay, 0);
  const question = await h.next((frame) => frame.type === "question" && frame.sendId === sendId);
  const asked = question.input.questions[0];
  assert.equal(asked.multiSelect, true);
  assert.deepEqual(asked.options.map((option) => [option.label, option.description]), [
    ["Strict schemas", "Typed wire shapes"],
    ["UI flexibility", "UI flexibility"],
    ["Docs", "Docs"],
  ]);
  h.send({ id: 70, type: "respond", requestId: question.requestId, decision: { answers: { [asked.question]: "UI flexibility, Strict schemas" } } });
  assert.deepEqual((await h.next((frame) => frame.id === 70)).result, null);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === sendId);
  assert.equal(done.result.reason, "completed");
  await settle();
  assert.deepEqual(replay.outboundResponses, [
    { method: "elicitation/create", result: { action: "accept", content: { fixture_areas: ["ui", "schemas"] } } },
  ]);
  replay.done();
});

test("malformed_session_update: a malformed update is logged by method only and never kills the run", async () => {
  const { replay, h } = await ready("malformed_session_update");
  const { sendId } = await turn(h, replay, 0);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === sendId);
  assert.equal(done.result.reason, "completed");
  const updates = deltas(h, sendId).map((frame) => frame.update);
  assert.equal(updates.filter((update) => update.sessionUpdate === "usage_update").length, 1);
  assert.equal(updates.find((update) => update.sessionUpdate === "usage_update").used, 1200);
  const log = h.all.find((frame) => frame.type === "log" && frame.event.type === "malformedSessionUpdate");
  assert.ok(log, "malformed update logged");
  assert.deepEqual(log.event, { type: "malformedSessionUpdate", method: "session/update" });
  assert.ok(!JSON.stringify(log).includes("cost"), "the malformed content is never logged");
  replay.done();
});

test("stop_background_work_after_failed_turn: a prompt error ends the run failed once", async () => {
  const { replay, h } = await ready("stop_background_work_after_failed_turn");
  const { sendId } = await turn(h, replay, 0);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === sendId);
  assert.equal(done.ok, false);
  assert.equal(done.result.reason, "failed");
  assert.equal(done.result.threadDisposition, "reusable");
  assert.equal(done.error.method, "send");
  assert.equal(done.error.cause.kind, "invalid_request");
  assert.equal(done.error.cause.code, -32603);
  await settle();
  assert.equal(runs(h, sendId).length, 1);
  replay.done();
});


// ---------------------------------------------------------------------------------------------
// Pure helpers.
// ---------------------------------------------------------------------------------------------

test("acpLaunch resolves PATH and PATHEXT on Windows and leaves other platforms alone", () => {
  const env = { Path: "C:\\bin;C:\\npm", PathExt: ".EXE;.CMD", comspec: "C:\\Windows\\System32\\cmd.exe" };
  const only = (hit) => ({ platform: "win32", exists: (path) => path === hit });
  assert.deepEqual(acpLaunch("agent", env, only("C:\\npm\\agent.CMD")), { command: "C:\\Windows\\System32\\cmd.exe", args: ["/d", "/c", "C:\\npm\\agent.CMD"] });
  assert.deepEqual(acpLaunch("agent", env, only("C:\\bin\\agent.EXE")), { command: "C:\\bin\\agent.EXE", args: [] });
  assert.deepEqual(acpLaunch("C:\\Program Files\\a\\agent.cmd", env, only("C:\\Program Files\\a\\agent.cmd")).args, ["/d", "/c", "@", "C:\\Program Files\\a\\agent.cmd"]);
  assert.deepEqual(acpLaunch("agent", env, only("nothing")), { command: "agent", args: [] });
  assert.deepEqual(acpLaunch("agent", env, { platform: "darwin" }), { command: "agent", args: [] });
});

test("acpModelCatalog shapes models, efforts and defaults from config options and model state", () => {
  const base = {
    configOptions: [
      {
        id: "model",
        name: "Model",
        category: "model",
        type: "select",
        currentValue: "grok-build",
        options: [
          { value: "grok-build", name: "Grok Build" },
          { value: "grok-2", name: "", description: "Second" },
        ],
      },
      {
        id: "thinking",
        name: "Thinking",
        category: "thought_level",
        type: "select",
        currentValue: "high",
        options: [
          { groupId: "g", name: "Levels", options: [{ value: "low", name: "Low" }, { value: "high", name: "High", description: "More" }] },
        ],
      },
      { id: "mode", name: "Mode", category: "mode", type: "select", currentValue: "plan", options: [{ value: "plan", name: "Plan" }] },
    ],
    models: {
      currentModelId: "grok-build",
      availableModels: [
        { modelId: "grok-build", name: "Grok Build" },
        { modelId: "grok-2", name: "Grok 2", _meta: { supportsReasoningEffort: false } },
        { modelId: "grok-3", name: "Grok 3", _meta: { reasoningEfforts: [{ value: "minimal", label: "Minimal" }], reasoningEffort: "minimal" } },
      ],
    },
  };
  const catalog = acpModelCatalog(base);
  assert.deepEqual(catalog.models.map((model) => [model.id, model.name, model.isDefault]), [
    ["grok-build", "Grok Build", true],
    ["grok-2", "grok-2", false],
  ]);
  assert.deepEqual(catalog.models[0].efforts, [
    { id: "low", label: "Low" },
    { id: "high", label: "High", description: "More", isDefault: true },
  ]);
  assert.equal(catalog.models[0].defaultEffort, "high");
  assert.deepEqual(catalog.models[1].efforts, [], "the model says it has no reasoning levels");

  // The Mistral Vibe quirk: its level select is category "thinking", which ACP reserves but
  // never defined (T3: isAcpThoughtLevelOption).
  const quirk = acpModelCatalog({
    configOptions: [
      { id: "model", name: "Model", category: "model", type: "select", currentValue: "m", options: [{ value: "m", name: "M" }] },
      { id: "thinking", name: "Thinking", category: "thinking", type: "select", currentValue: "low", options: [{ value: "low", name: "Low" }] },
    ],
  });
  assert.deepEqual(quirk.models[0].efforts, [{ id: "low", label: "Low", isDefault: true }]);

  const bare = acpModelCatalog({
    models: { currentModelId: "glm", availableModels: [{ modelId: "glm", name: "" }, { modelId: "kimi", name: "Kimi" }] },
  });
  assert.deepEqual(bare.models.map((model) => [model.id, model.name]), [["glm", "glm"], ["kimi", "Kimi"]]);

  // A model's own advertised levels win over the session option.
  const advertised = acpModelCatalog({
    configOptions: [
      { id: "model", name: "Model", category: "model", type: "select", currentValue: "opus", options: [{ value: "opus", name: "Opus" }, { value: "haiku", name: "Haiku" }] },
      { id: "effort", name: "Effort", category: "thought_level", type: "select", currentValue: "high", options: [{ value: "high", name: "High" }] },
    ],
    models: {
      currentModelId: "opus",
      availableModels: [
        { modelId: "opus", name: "Opus" },
        { modelId: "haiku", name: "Haiku", _meta: { reasoningEfforts: [{ value: "low", label: "Low" }], reasoningEffort: "low" } },
      ],
    },
  });
  assert.deepEqual(advertised.models.map((model) => [model.id, model.efforts.map((effort) => effort.id), model.defaultEffort]), [
    ["opus", ["high"], "high"],
    ["haiku", ["low"], "low"],
  ]);
  assert.deepEqual(acpModelCatalog({}).models, []);
});

test("acpStderrExcerpt redacts home paths, bearer tokens and keys", () => {
  const excerpt = acpStderrExcerpt(
    ["Invalid config at /home/server/x.json", "Authorization: Bearer secret-token", "key=sk-abcdefghijklmnop", "Bearer another"].join("\n"),
    "/home/server",
    { HOME: "/home/server" },
  );
  assert.match(excerpt, /~\/x\.json/);
  assert.match(excerpt, /Bearer \[redacted\]/);
  assert.ok(!excerpt.includes("secret-token"));
  assert.ok(!excerpt.includes("sk-abcdefghijklmnop"));
});

test("fx session normalizes cancelled failed tool_call_update to status cancelled while keeping ordinary failures", async () => {
  const agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") agent.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") agent.respond(frame.id, { sessionId: "s-fx" });
      if (frame.method === "session/prompt") {
        agent.notify("session/update", {
          sessionId: "s-fx",
          update: {
            sessionUpdate: "tool_call_update",
            toolCallId: "t1",
            status: "failed",
            rawOutput: "Command interrupted by user",
          },
        });
        agent.notify("session/update", {
          sessionId: "s-fx",
          update: {
            sessionUpdate: "tool_call_update",
            toolCallId: "t2",
            status: "failed",
            error: { code: -32800 },
          },
        });
        agent.notify("session/update", {
          sessionId: "s-fx",
          update: {
            sessionUpdate: "tool_call_update",
            toolCallId: "t3",
            status: "failed",
            rawOutput: { error: "permission denied" },
          },
        });
        agent.respond(frame.id, { stopReason: "end_turn" });
      }
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  const opened = await open(h, { options: { agent: { command: "fx-acp", args: [], env: {}, id: "fx" } } });
  assert.equal(opened.ok, true);
  h.send({ id: 3, type: "send", sessionId: "s", message: "run tools" });
  await h.next((frame) => frame.id === 3);
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  const updates = deltas(h, 3).map((frame) => [frame.update.toolCallId, frame.update.status]);
  assert.deepEqual(updates, [
    ["t1", "cancelled"],
    ["t2", "cancelled"],
    ["t3", "failed"],
  ]);
});

test("deleteEnvKey and stripAmbientEnv remove case-varied keys on win32 and keep exact-case matching on POSIX", async () => {
  const winEnv = { google_api_key: "a", Gemini_Api_Key: "b", KEEP_ME: "c" };
  deleteEnvKey(winEnv, "GOOGLE_API_KEY", { platform: "win32" });
  deleteEnvKey(winEnv, "GEMINI_API_KEY", { platform: "win32" });
  assert.deepEqual(winEnv, { KEEP_ME: "c" });

  const posixEnv = { google_api_key: "a", GOOGLE_API_KEY: "b", Gemini_Api_Key: "c" };
  deleteEnvKey(posixEnv, "GOOGLE_API_KEY", { platform: "linux" });
  deleteEnvKey(posixEnv, "GEMINI_API_KEY", { platform: "linux" });
  assert.deepEqual(posixEnv, { google_api_key: "a", Gemini_Api_Key: "c" });

  const winAgent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") winAgent.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") winAgent.respond(frame.id, { sessionId: "s-win" });
    },
  });
  const hWin = boot({ spawn: winAgent.spawn, platform: "win32" });
  await handshake(hWin);
  const openedWin = await open(hWin, {
    request: {
      confinement: {
        env: {
          PATH: "C:\\Windows\\System32",
          google_api_key: "ambient-lower",
          Gemini_Api_Key: "ambient-mixed",
          KEEP_ME: "yes",
        },
      },
    },
    options: {
      agent: { command: "antigravity", args: [], env: {}, id: "antigravity" },
    },
  });
  assert.equal(openedWin.ok, true);
  assert.deepEqual(winAgent.state.options.env, {
    PATH: "C:\\Windows\\System32",
    KEEP_ME: "yes",
  });

  const posixAgent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") posixAgent.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") posixAgent.respond(frame.id, { sessionId: "s-posix" });
    },
  });
  const hPosix = boot({ spawn: posixAgent.spawn, platform: "linux" });
  await handshake(hPosix);
  const openedPosix = await open(hPosix, {
    request: {
      confinement: {
        env: {
          PATH: "/usr/bin",
          google_api_key: "ambient-lower",
          GOOGLE_API_KEY: "ambient-exact",
          Gemini_Api_Key: "ambient-mixed",
        },
      },
    },
    options: {
      agent: { command: "antigravity", args: [], env: {}, id: "antigravity" },
    },
  });
  assert.equal(openedPosix.ok, true);
  assert.deepEqual(posixAgent.state.options.env, {
    PATH: "/usr/bin",
    google_api_key: "ambient-lower",
    Gemini_Api_Key: "ambient-mixed",
  });
});

test("acp: parseCompactCommand matches case-insensitive /compact and instructions with whitespace boundary", () => {
  assert.deepEqual(parseCompactCommand("/compact"), {});
  assert.deepEqual(parseCompactCommand("  /COMPACT  "), {});
  assert.deepEqual(parseCompactCommand("/Compact   keep marker X  "), { customInstructions: "keep marker X" });
  assert.equal(parseCompactCommand("/compacting"), null);
  assert.equal(parseCompactCommand("please /compact"), null);
});

