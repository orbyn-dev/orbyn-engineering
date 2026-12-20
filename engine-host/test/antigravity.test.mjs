import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { acpFamily } from "../src/families/acp.mjs";
import { acpAgentHooks, antigravityLaunchArgs } from "../src/families/acpAgents.mjs";
import {
  ANTIGRAVITY_STRIPPED_ENV,
  antigravitySessionMeta,
  antigravitySessionMode,
  normalizeAntigravityToolCall,
  stripAntigravityToolSummary,
  waitForProfileMcpServers,
} from "../src/families/acp/antigravity.mjs";
import { extractAntigravityElicitationForm } from "../src/families/acp/forms.mjs";
import { bootHost, handshake, settle } from "./support/harness.mjs";

const INIT_FIXTURE = JSON.parse(readFileSync(new URL("./fixtures/antigravity-initialize.json", import.meta.url), "utf8"));
const WORKSPACE = "/work";

function bootAgy({ onRequest, platform = "linux" } = {}) {
  const state = { written: [], spawns: [], closed: 0 };
  let line;
  let exit;
  const host = bootHost(acpFamily({
    platform,
    spawn: (opts) => {
      state.spawns.push(opts);
      return {
        write(raw) {
          const frame = JSON.parse(raw);
          state.written.push(frame);
          onRequest?.(frame, api);
        },
        onLine(fn) { line = fn; },
        onStderr() {},
        onError() {},
        exited: new Promise((resolve) => (exit = resolve)),
        async close() { state.closed++; exit({ code: 0, signal: null }); },
      };
    },
  }));
  const api = {
    respond: (id, result) => line(JSON.stringify({ jsonrpc: "2.0", id, result })),
    fail: (id, error) => line(JSON.stringify({ jsonrpc: "2.0", id, error })),
    request: (id, method, params) => line(JSON.stringify({ jsonrpc: "2.0", id, method, params })),
    notify: (method, params) => line(JSON.stringify({ jsonrpc: "2.0", method, params })),
  };
  return { host, state, api };
}

test("antigravity: capabilities disable fs.writeTextFile/terminal, wire mode stays default unless auto advertised, and auto is advertised dynamically", async () => {
  const withoutAuto = bootAgy({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, INIT_FIXTURE);
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "agy-1", modes: { currentModeId: "default", availableModes: [{ id: "default" }] } });
      if (frame.method === "session/set_mode") api.respond(frame.id, {});
    },
  });
  await handshake(withoutAuto.host);
  withoutAuto.host.send({ id: 2, type: "open", operation: "create", sessionId: "s1", cwd: WORKSPACE, options: { agent: { command: "agy", args: [], env: {}, id: "antigravity" }, mode: "full_access" } });
  const opened1 = await withoutAuto.host.next((f) => f.id === 2);
  assert.equal(opened1.ok, true);
  assert.deepEqual(opened1.result.permissionModes, ["supervised", "auto_edits", "full_access"]);
  const initCaps = withoutAuto.state.written.find((f) => f.method === "initialize").params.clientCapabilities;
  assert.deepEqual(initCaps.fs, { readTextFile: false, writeTextFile: false });
  assert.equal(initCaps.terminal, false);
  const modesSent = withoutAuto.state.written.filter((f) => f.method === "session/set_mode").map((f) => f.params.modeId);
  assert.deepEqual(modesSent, ["default"]);
  assert.equal(antigravitySessionMode("yolo", ["default", "auto"]), "default");
  assert.equal(antigravitySessionMode("auto_edit", ["default", "auto"]), "default");
  assert.equal(antigravitySessionMode("auto", ["default"]), "default");
  assert.equal(antigravitySessionMode("auto", ["default", "auto"]), "auto");

  const withAuto = bootAgy({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, INIT_FIXTURE);
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "agy-2", modes: { currentModeId: "default", availableModes: [{ id: "default" }, { id: "auto" }] } });
      if (frame.method === "session/set_mode") api.respond(frame.id, {});
    },
  });
  await handshake(withAuto.host);
  withAuto.host.send({ id: 2, type: "open", operation: "create", sessionId: "s2", cwd: WORKSPACE, options: { agent: { command: "agy", args: [], env: {}, id: "antigravity" }, mode: "auto" } });
  const opened2 = await withAuto.host.next((f) => f.id === 2);
  assert.deepEqual(opened2.result.permissionModes, ["supervised", "auto_edits", "auto", "full_access"]);
  assert.deepEqual(withAuto.state.written.filter((f) => f.method === "session/set_mode").map((f) => f.params.modeId), ["auto"]);
  withAuto.host.send({ id: 3, type: "models", sessionId: "s2" });
  assert.deepEqual((await withAuto.host.next((f) => f.id === 3)).result.permissionModes, ["supervised", "auto_edits", "auto", "full_access"]);
});

test("antigravity: permission responder enforces full_access, auto_edits, and auto with Orbyn MCP auto-allow", async () => {
  let promptId;
  const { host, state } = bootAgy({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, INIT_FIXTURE);
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "agy-perm", modes: { currentModeId: "default", availableModes: [{ id: "default" }, { id: "auto" }] } });
      if (frame.method === "session/set_mode") api.respond(frame.id, {});
      if (frame.method === "session/prompt") {
        promptId = frame.id;
        api.request(101, "session/request_permission", {
          sessionId: "agy-perm",
          toolCall: { toolCallId: "e1", kind: "edit", title: "Edit file", rawInput: { TargetFile: `${WORKSPACE}/a.ts` } },
          options: [{ optionId: "once", name: "Allow", kind: "allow_once" }, { optionId: "deny", name: "Deny", kind: "reject_once" }],
        });
        api.request(102, "session/request_permission", {
          sessionId: "agy-perm",
          toolCall: { toolCallId: "m1", kind: "other", title: "MCP Tool orbyn_thread_list?", rawInput: { ServerName: "orbyn_engineering", ToolName: "orbyn_thread_list", Arguments: { toolSummary: "drop me", limit: 5 } } },
          options: [{ optionId: "once-mcp", name: "Allow", kind: "allow_once" }],
        });
        api.request(103, "session/request_permission", {
          sessionId: "agy-perm",
          toolCall: { toolCallId: "c1", kind: "execute", title: "Run command?", rawInput: { CommandLine: "npm test" } },
          options: [
            { optionId: "once-cmd", name: "Once", kind: "allow_once" },
            { optionId: "always-cmd", name: "Always", kind: "allow_always", _meta: { "agy.security.warning": { message: "W".repeat(600) } } },
            { optionId: "deny-cmd", name: "Deny", kind: "reject_once" },
          ],
        });
      }
      if (frame.method === undefined && frame.id === 103) api.respond(promptId, { stopReason: "end_turn" });
    },
  });
  await handshake(host);
  host.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: WORKSPACE, confinement: { writeRoots: [WORKSPACE] }, options: { agent: { command: "agy", args: [], env: {}, id: "antigravity" }, mode: "auto_edits" } });
  assert.equal((await host.next((f) => f.id === 2)).ok, true);
  host.send({ id: 3, type: "send", sessionId: "s", message: "go" });
  const perm = await host.next((f) => f.type === "permission");
  assert.equal(perm.input.toolCall.toolCallId, "c1");
  assert.equal(perm.input.toolCall.command, "npm test");
  assert.equal(perm.input.toolCall.rawInput.command, "npm test");
  assert.equal(perm.securityWarning.length, 512);
  assert.ok(perm.securityWarning.endsWith("..."));
  assert.equal(perm.options[1].securityWarning, perm.securityWarning);
  assert.equal(perm.input.detail.security_warning, perm.securityWarning);
  const autoReplies = state.written.filter((f) => f.method === undefined && (f.id === 101 || f.id === 102)).map((f) => [f.id, f.result.outcome.optionId]);
  assert.deepEqual(autoReplies, [[101, "once"], [102, "once-mcp"]]);
  host.send({ id: 4, type: "respond", requestId: perm.requestId, decision: { behavior: "allow" } });
  await host.next((f) => f.type === "runDone");

  // Full access auto-allows execute too, and out-of-scope edits still ask.
  const full = bootAgy({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, INIT_FIXTURE);
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "agy-full", modes: { currentModeId: "default", availableModes: [{ id: "default" }] } });
      if (frame.method === "session/set_mode") api.respond(frame.id, {});
      if (frame.method === "session/prompt") {
        promptId = frame.id;
        api.request(201, "session/request_permission", {
          sessionId: "agy-full",
          toolCall: { toolCallId: "cmd-full", kind: "execute", title: "Run", rawInput: { command_line: "ls" } },
          options: [{ optionId: "allow-cmd", name: "Allow", kind: "allow_once" }],
        });
        api.request(202, "session/request_permission", {
          sessionId: "agy-full",
          toolCall: { toolCallId: "outside", kind: "edit", title: "Edit", rawInput: { AbsolutePath: "/etc/hosts" } },
          options: [{ optionId: "allow-outside", name: "Allow", kind: "allow_once" }, { optionId: "deny-outside", name: "Deny", kind: "reject_once" }],
        });
      }
      if (frame.method === undefined && frame.id === 202) api.respond(promptId, { stopReason: "end_turn" });
    },
  });
  await handshake(full.host);
  full.host.send({ id: 2, type: "open", operation: "create", sessionId: "sf", cwd: WORKSPACE, confinement: { writeRoots: [WORKSPACE] }, options: { agent: { command: "agy", args: [], env: {}, id: "antigravity" }, mode: "full_access" } });
  await full.host.next((f) => f.id === 2);
  full.host.send({ id: 3, type: "send", sessionId: "sf", message: "run" });
  const outsideAsk = await full.host.next((f) => f.type === "permission");
  assert.equal(outsideAsk.input.toolCall.toolCallId, "outside");
  assert.deepEqual(outsideAsk.input.toolCall.locations, [{ path: "/etc/hosts" }]);
  assert.equal(full.state.written.find((f) => f.id === 201).result.outcome.optionId, "allow-cmd");
  full.host.send({ id: 4, type: "respond", requestId: outsideAsk.requestId, decision: { behavior: "deny" } });
  await full.host.next((f) => f.type === "runDone");
});

test("antigravity: ask_question qN/qN_other sorting, duplicate label disambiguation, required check, and interaction_* question routing", async () => {
  const schema = {
    type: "object",
    properties: {
      q10: { type: "array", title: "Tenth?", items: { anyOf: [{ const: "1", title: "Alpha" }, { const: "2", title: "Alpha" }] } },
      q10_other: { type: "string", title: "Other" },
      q2: { type: "string", title: "Second?", oneOf: [{ const: "1", title: "Yes" }, { const: "2", title: "No" }] },
      q2_other: { type: "string", title: "Other" },
      q1: { type: "string", title: "First?", oneOf: [{ const: "1", title: "Pick A" }] },
      q1_other: { type: "string", title: "Other" },
    },
    required: ["q1", "q2"],
  };
  const form = extractAntigravityElicitationForm({ mode: "form", message: "3 questions", requestedSchema: schema });
  assert.ok(form);
  assert.deepEqual(form.questions.map((q) => q.id), ["q1", "q2", "q10"]);
  assert.deepEqual(form.questions[2].options.map((o) => o.label), ["Alpha (1)", "Alpha (2)"]);
  assert.deepEqual(form.respond({ q1: "Pick A", q2: "Custom reply", q10: ["Alpha (2)", "extra"] }), {
    action: "accept",
    content: { q1: "1", q2_other: "Custom reply", q10: ["2"], q10_other: "extra" },
  });
  assert.deepEqual(form.respond({ q1: "Pick A" }), { action: "cancel" });

  // interaction_* via session/request_permission routes as question frame.
  let promptId;
  const { host, state } = bootAgy({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, INIT_FIXTURE);
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "agy-q" });
      if (frame.method === "session/prompt") {
        promptId = frame.id;
        api.request(301, "session/request_permission", {
          sessionId: "agy-q",
          toolCall: { toolCallId: "interaction_42", title: "Deploy target?", kind: "other" },
          options: [{ optionId: "prod", name: "Production", kind: "allow_once" }, { optionId: "stage", name: "Staging", kind: "allow_once" }],
        });
      }
      if (frame.method === undefined && frame.id === 301) api.respond(promptId, { stopReason: "end_turn" });
    },
  });
  await handshake(host);
  host.send({ id: 2, type: "open", operation: "create", sessionId: "sq", cwd: WORKSPACE, options: { agent: { command: "agy", args: [], env: {}, id: "antigravity" } } });
  await host.next((f) => f.id === 2);
  host.send({ id: 3, type: "send", sessionId: "sq", message: "ask" });
  const qFrame = await host.next((f) => f.type === "question");
  assert.equal(qFrame.input.questions[0].multiSelect, false);
  assert.equal(qFrame.input.questions[0].question, "Deploy target?");
  host.send({ id: 4, type: "respond", requestId: qFrame.requestId, decision: { answers: { "Deploy target?": "Staging" } } });
  await host.next((f) => f.type === "runDone");
  assert.deepEqual(state.written.find((f) => f.id === 301).result, { outcome: { outcome: "selected", optionId: "stage" } });
});

test("antigravity: per-model thought_level preserved across model switches and catalog updates", async () => {
  assert.equal(acpAgentHooks("antigravity").modelEfforts, "current-model");
  let currentModel = "gemini-3-pro";
  const optionsFor = (model) => [
    { id: "model", category: "model", type: "select", currentValue: model, options: [{ value: "gemini-3-pro", name: "Gemini 3 Pro" }, { value: "gemini-2.5-flash", name: "Flash" }] },
    ...(model === "gemini-3-pro"
      ? [{ id: "thought", category: "thought_level", type: "select", currentValue: "high", options: [{ value: "low", name: "Low" }, { value: "high", name: "High" }] }]
      : [{ id: "thought", category: "thought_level", type: "select", currentValue: "minimal", options: [{ value: "minimal", name: "Minimal" }] }]),
  ];
  const { host } = bootAgy({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, INIT_FIXTURE);
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "agy-m", configOptions: optionsFor(currentModel) });
      if (frame.method === "session/set_config_option") {
        if (frame.params.configId === "model") currentModel = frame.params.value;
        api.respond(frame.id, { configOptions: optionsFor(currentModel) });
      }
    },
  });
  await handshake(host);
  host.send({ id: 2, type: "open", operation: "create", sessionId: "sm", cwd: WORKSPACE, options: { agent: { command: "agy", args: [], env: {}, id: "antigravity" }, model: "gemini-2.5-flash" } });
  await host.next((f) => f.id === 2);
  host.send({ id: 3, type: "models", sessionId: "sm" });
  const catalog = (await host.next((f) => f.id === 3)).result.models;
  assert.deepEqual(catalog.map((m) => [m.id, m.isDefault, m.efforts.map((e) => e.id), m.defaultEffort]), [
    ["gemini-3-pro", false, ["low", "high"], "high"],
    ["gemini-2.5-flash", true, ["minimal"], "minimal"],
  ]);
});

test("antigravity: switching model refreshes its effort choices and refuses an effort the new model does not offer", async () => {
  let currentModel = "gemini-3-pro";
  const optionsFor = (model) => [
    { id: "model", category: "model", type: "select", currentValue: model, options: [{ value: "gemini-3-pro", name: "Gemini 3 Pro" }, { value: "gemini-2.5-flash", name: "Flash" }] },
    ...(model === "gemini-3-pro"
      ? [{ id: "thought", category: "thought_level", type: "select", currentValue: "high", options: [{ value: "low", name: "Low" }, { value: "high", name: "High" }] }]
      : [{ id: "thought", category: "thought_level", type: "select", currentValue: "minimal", options: [{ value: "minimal", name: "Minimal" }] }]),
  ];
  const { host, state } = bootAgy({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, INIT_FIXTURE);
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "agy-effort", configOptions: optionsFor(currentModel) });
      if (frame.method === "session/set_config_option") {
        if (frame.params.configId === "model") currentModel = frame.params.value;
        api.respond(frame.id, { configOptions: optionsFor(currentModel) });
      }
      if (frame.method === "session/prompt") api.respond(frame.id, { stopReason: "end_turn" });
    },
  });
  await handshake(host);
  // Open on the first model with an effort that model advertises.
  host.send({ id: 2, type: "open", operation: "create", sessionId: "s-effort", cwd: WORKSPACE, options: { agent: { command: "agy", args: [], env: {}, id: "antigravity" }, model: "gemini-3-pro", effort: "high" } });
  const opened = await host.next((f) => f.id === 2);
  assert.equal(opened.ok, true, JSON.stringify(opened));
  assert.deepEqual(
    state.written.filter((f) => f.method === "session/set_config_option").map((f) => [f.params.configId, f.params.value]),
    [["model", "gemini-3-pro"], ["thought", "high"]],
  );

  // Switch to Flash and ask for Pro's "high": Flash only offers "minimal", so nothing is sent
  // and no silent substitution reaches the wire.
  const before = state.written.filter((f) => f.method === "session/set_config_option").length;
  host.send({ id: 3, type: "send", sessionId: "s-effort", message: "hi", options: { model: "gemini-2.5-flash", effort: "high" } });
  const refused = await host.next((f) => f.id === 3);
  assert.equal(refused.ok, false);
  assert.equal(refused.error.cause.kind, "invalid_request");
  const writes = state.written.filter((f) => f.method === "session/set_config_option");
  assert.deepEqual(writes.slice(before).map((f) => [f.params.configId, f.params.value]), [["model", "gemini-2.5-flash"]], "the model switch happened first; the unoffered effort was never written");

  // Flash + its own offered effort succeeds.
  host.send({ id: 4, type: "send", sessionId: "s-effort", message: "hi", options: { model: "gemini-2.5-flash", effort: "minimal" } });
  const accepted = await host.next((f) => f.id === 4);
  assert.equal(accepted.ok, true, JSON.stringify(accepted));
  await host.next((f) => f.type === "runDone" && f.sendId === 4);
  assert.deepEqual(
    state.written.filter((f) => f.method === "session/set_config_option").slice(-1).map((f) => [f.params.configId, f.params.value]),
    [["thought", "minimal"]],
  );
});

test("antigravity: strips all 18 ambient env vars case-insensitively and classifies -32603/SUBSCRIPTION_REQUIRED as auth", async () => {
  assert.equal(ANTIGRAVITY_STRIPPED_ENV.length, 18);
  const ambient = Object.fromEntries(ANTIGRAVITY_STRIPPED_ENV.map((k, i) => [i % 2 === 0 ? k.toLowerCase() : k, `val-${i}`]));
  ambient.PATH = "/usr/bin";
  ambient.KEEP = "ok";
  const { host, state } = bootAgy({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, INIT_FIXTURE);
      if (frame.method === "session/new") api.fail(frame.id, { code: -32000, message: "auth" });
      if (frame.method === "authenticate") api.fail(frame.id, { code: -32603, message: "No browser is available here. Run agy login." });
    },
  });
  await handshake(host);
  host.send({
    id: 2, type: "open", operation: "create", sessionId: "se", cwd: WORKSPACE,
    confinement: { env: ambient },
    options: { agent: { command: "agy", args: [], env: { GEMINI_API_KEY: "explicit" }, id: "antigravity" }, authMethodId: "oauth-personal" },
  });
  const res = await host.next((f) => f.id === 2);
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.kind, "auth");
  assert.match(res.error.cause.message, /no browser is available/i);
  assert.deepEqual(state.spawns[0].env, { PATH: "/usr/bin", KEEP: "ok", AGY_CLI_DISABLE_AUTO_UPDATE: "true", GEMINI_API_KEY: "explicit" });

  // SUBSCRIPTION_REQUIRED during prompt -> kind: "auth"
  let promptId;
  const sub = bootAgy({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, INIT_FIXTURE);
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "agy-sub" });
      if (frame.method === "session/prompt") { promptId = frame.id; api.fail(promptId, { code: -32001, message: "Request rejected", data: { code: "SUBSCRIPTION_REQUIRED" } }); }
    },
  });
  await handshake(sub.host);
  sub.host.send({ id: 2, type: "open", operation: "create", sessionId: "ss", cwd: WORKSPACE, options: { agent: { command: "agy", args: [], env: {}, id: "antigravity" } } });
  await sub.host.next((f) => f.id === 2);
  sub.host.send({ id: 3, type: "send", sessionId: "ss", message: "hi" });
  const done = await sub.host.next((f) => f.type === "runDone");
  assert.equal(done.ok, false);
  assert.equal(done.error.cause.kind, "auth");
  assert.match(done.error.cause.message, /SUBSCRIPTION_REQUIRED/);
});

test("antigravity: eagerMcpServers >= 1.5.26, unadvertised HTTP MCP, toolSummary stripping, subagents, and non-cancelling steer >= 1.5.0", async () => {
  assert.equal(antigravitySessionMeta(INIT_FIXTURE, { systemPromptAppend: "x" }, [{ name: "orbyn_engineering" }]), undefined);
  const init1526 = {
    protocolVersion: 2,
    agentInfo: { name: "antigravity-acp", version: "1.5.26" },
    agentCapabilities: { loadSession: true, _meta: { antigravity: { systemPrompt: { append: true } } } },
    authMethods: [],
  };
  assert.deepEqual(antigravitySessionMeta(init1526, { systemPromptAppend: "Append!" }, [{ name: "orbyn_engineering" }]), {
    antigravity: { systemPrompt: { append: "Append!" }, eagerMcpServers: ["orbyn_engineering"] },
  });
  assert.deepEqual(
    stripAntigravityToolSummary({ ServerName: "orbyn_engineering", toolSummary: "top", arguments: { toolSummary: "arg", a: 1 }, Arguments: { toolSummary: "A", arguments: { toolSummary: "nested", b: 2 } } }),
    { ServerName: "orbyn_engineering", arguments: { a: 1 }, Arguments: { arguments: { b: 2 } } },
  );
  const subNormalized = normalizeAntigravityToolCall({ toolCallId: "sw1", kind: "other", title: "Run swarm", rawInput: { action: "add", name: "scout", brief: "Inspect", tasks: ["Check A", "Check B"] } });
  assert.equal(subNormalized.title, "Add 2 swarm workers (@scout-1..2)");
  assert.equal(subNormalized._meta.antigravity.subagent.readOnly, true);
  assert.equal(subNormalized._meta.antigravity.subagent.launches.length, 2);

  // Non-cancelling steer on >= 1.5.0 with usage_update boundaries, and rejection when ask pending.
  const promptIds = [];
  const { host, state, api } = bootAgy({
    onRequest(frame) {
      if (frame.method === "initialize") api.respond(frame.id, init1526);
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "agy-steer" });
      if (frame.method === "session/prompt") {
        promptIds.push(frame.id);
        if (promptIds.length === 1) {
          api.notify("session/update", { sessionId: "agy-steer", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Part 1" } } });
          api.notify("session/update", { sessionId: "agy-steer", update: { sessionUpdate: "tool_call", toolCallId: "inv1", kind: "other", title: "Running invoke_subagent", rawInput: { Role: "reviewer", Prompt: "Check" } } });
        }
      }
    },
  });
  await handshake(host);
  host.send({
    id: 2, type: "open", operation: "create", sessionId: "st", cwd: WORKSPACE,
    options: { agent: { command: "agy", args: [], env: {}, id: "antigravity" }, systemPromptAppend: "Rules", mcpServers: [{ name: "orbyn_engineering", type: "http", url: "http://127.0.0.1:9999/mcp" }] },
  });
  assert.equal((await host.next((f) => f.id === 2)).ok, true);
  const sessionNew = state.written.find((f) => f.method === "session/new");
  assert.equal(sessionNew.params.mcpServers.length, 1);
  assert.deepEqual(sessionNew.params._meta, { antigravity: { systemPrompt: { append: "Rules" }, eagerMcpServers: ["orbyn_engineering"] } });

  host.send({ id: 3, type: "send", sessionId: "st", message: "first" });
  const subDelta = await host.next((f) => f.type === "delta" && f.update.sessionUpdate === "tool_call");
  assert.equal(subDelta.update._meta.antigravity.subagent.kind, "invoke_subagent");
  assert.equal(subDelta.update._meta.antigravity.subagent.readOnly, true);

  host.send({ id: 4, type: "steer", sendId: 3, messageId: "m-steer", text: "pivot now" });
  const steered = await host.next((f) => f.id === 4);
  assert.deepEqual(steered.result, { outcome: "accepted", messageId: "m-steer" });
  assert.equal(state.written.some((f) => f.method === "session/cancel"), false);
  assert.equal(promptIds.length, 2);

  //usage_update closes pre-steer reply; next chunk belongs to steer; old prompt settling is ignored.
  api.notify("session/update", { sessionId: "agy-steer", update: { sessionUpdate: "usage_update", used: 10, size: 100 } });
  api.respond(promptIds[0], { stopReason: "end_turn" });
  api.notify("session/update", { sessionId: "agy-steer", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Pivoted!" } } });
  api.request(501, "session/request_permission", { sessionId: "agy-steer", toolCall: { toolCallId: "p-hold", kind: "execute", title: "Run" }, options: [{ optionId: "once", name: "Once", kind: "allow_once" }] });
  const heldPerm = await host.next((f) => f.type === "permission");
  host.send({ id: 5, type: "steer", sendId: 3, messageId: "m-blocked", text: "blocked by ask" });
  assert.deepEqual((await host.next((f) => f.id === 5)).result, { outcome: "rejected", messageId: "m-blocked" });
  host.send({ id: 6, type: "respond", requestId: heldPerm.requestId, decision: { behavior: "allow" } });
  api.respond(promptIds[1], { stopReason: "end_turn" });
  const done = await host.next((f) => f.type === "runDone");
  assert.equal(done.result.reason, "completed");
});

test("antigravity: waitForProfileMcpServers reads profile + enabled plugin configs, extracts log port, polls until ready, and fails open", async () => {
  const dir = mkdtempSync(join(tmpdir(), "agy-prof-"));
  try {
    mkdirSync(join(dir, "config", "plugins", "p1", ".antigravity-plugin"), { recursive: true });
    mkdirSync(join(dir, "config", "plugins", "p2", ".antigravity-plugin"), { recursive: true });
    writeFileSync(join(dir, "config", "mcp_config.json"), JSON.stringify({ mcpServers: { srvA: {}, srvOff: { disabled: true } } }));
    writeFileSync(join(dir, "config", "config.json"), JSON.stringify({ plugins: { p2: { enabled: false } } }));
    writeFileSync(join(dir, "config", "plugins", "p1", ".antigravity-plugin", "plugin.json"), JSON.stringify({}));
    writeFileSync(join(dir, "config", "plugins", "p1", "mcp_config.json"), JSON.stringify({ mcpServers: { plugSrv: {} } }));
    writeFileSync(join(dir, "config", "plugins", "p2", ".antigravity-plugin", "plugin.json"), JSON.stringify({}));
    writeFileSync(join(dir, "config", "plugins", "p2", "mcp_config.json"), JSON.stringify({ mcpServers: { skipSrv: {} } }));
    const logFile = join(dir, "agy.log");
    writeFileSync(logFile, "I0101 00:00:00.000 123 server.go:42] Language server listening on random port at 54321 for HTTP\n");

    const requests = [];
    const polling = waitForProfileMcpServers(dir, logFile, {
      pollIntervalMs: 0,
      timeoutMs: 5_000,
      fetchImpl: async (url, init) => {
        requests.push({ url, init });
        return {
          ok: true,
          json: async () => ({
            states: requests.length === 1
              ? [{ spec: { serverName: "srvA" }, status: "MCP_SERVER_STATUS_READY" }]
              : [{ spec: { serverName: "srvA" }, status: "MCP_SERVER_STATUS_READY" }, { spec: { serverName: "p1_plugSrv" }, status: "MCP_SERVER_STATUS_READY" }],
          }),
        };
      },
    });
    // The production poll timer is unref'ed. A fake transport has no socket to
    // keep Node alive, so keep a bounded deadline until both polls finish.
    let timer;
    const deadline = new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error("MCP readiness poll timed out")), 6_000);
    });
    try {
      await Promise.race([polling, deadline]);
    } finally {
      clearTimeout(timer);
    }
    // The helper catches transport errors, including assertions thrown inside fetchImpl.
    assert.equal(requests.length, 2);
    for (const { url, init } of requests) {
      assert.equal(url, "http://127.0.0.1:54321/exa.language_server_pb.LanguageServerService/GetMcpServerStates");
      assert.equal(init.method, "POST");
      assert.equal(init.headers["Connect-Protocol-Version"], "1");
    }
    // Fails open cleanly on fetch error or missing log.
    await waitForProfileMcpServers(dir, logFile, { pollIntervalMs: 0, timeoutMs: 0, fetchImpl: async () => { throw new Error("ECONNREFUSED"); } });
    await waitForProfileMcpServers(dir, join(dir, "missing.log"), { pollIntervalMs: 0, timeoutMs: 0, fetchImpl: async () => { throw new Error("should not fetch"); } });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  await settle();
});

test("antigravity: antigravityLaunchArgs passes acp for both agy and managed antigravity CLI binaries, not agy_acp_server", () => {
  for (const cli of [
    "agy",
    "AGY.EXE",
    "agy.cmd",
    "/usr/local/bin/agy",
    "antigravity",
    "ANTIGRAVITY.EXE",
    "antigravity.cmd",
    "/data/tools/antigravity-acp/darwin-arm64/versions/abc/antigravity",
    "C:\\Antigravity\\antigravity.exe",
  ]) {
    assert.deepEqual(antigravityLaunchArgs(cli), ["acp"], cli);
  }
  for (const server of ["agy_acp_server", "agy_acp_server.par", "/opt/agy_acp_server", "", null, undefined]) {
    assert.deepEqual(antigravityLaunchArgs(server), [], String(server));
  }
});
