import assert from "node:assert/strict";
import { PassThrough } from "node:stream";
import { createInterface } from "node:readline";
import { test } from "node:test";
import { runHost } from "../src/host.mjs";
import {
  acpAgentArgs,
  acpFamily,
  acpModelCatalog,
  parseElicitationForm,
} from "../src/families/acp.mjs";
import {
  ACP_AGENTS,
  acpAgentHooks,
  isFxToolCallCancelled,
  KIRO_ACP_ARGS,
  KIRO_COMPACT_METHOD,
  KIRO_CONFIG_IDS,
  normalizeKiroToolCall,
} from "../src/families/acpAgents.mjs";

// Per-agent units. The elicitation shapes and the model/config cases come from T3 Code's
// provider-acp-registry droidAcp/ompAcp and provider-acp runtimeModel tests (MIT, Copyright (c)
// 2026 T3 Tools Inc., commit 9168ca73d02003557725430b515b44e1551544af); the Kiro cases mirror
// packages/provider-kiro/src/server/{acpSupport,status}.ts and live Kiro 2.3x sessions. Nothing
// here is a recorded transcript; test/fixtures/kiro/ holds those.

const WORKSPACE = "/work";
const settle = (ms = 40) => new Promise((resolve) => setTimeout(resolve, ms));

// ---------------------------------------------------------------------------------------------
// Droid and OMP elicit forms.
// ---------------------------------------------------------------------------------------------

const droidField = (id, title, description, options) => ({
  type: "string",
  title,
  description,
  oneOf: options.map(([value, label]) => ({ const: value, title: label })),
});

function droidSchema({ extra = {}, required = ["question_1"] } = {}) {
  return {
    type: "object",
    properties: {
      question_1: droidField("question_1", "Fixture choice", "Which fixture choice?", [
        ["option_1", "First fixture choice"],
        ["option_2", "Second fixture choice"],
        ["other", "Other"],
      ]),
      question_1_other: { type: "string" },
      ...extra,
    },
    required,
  };
}

test("droid: a complete form asks the choices without the companion and restores it for other", () => {
  const hooks = acpAgentHooks("droid");
  const form = hooks.extractElicitationForm({ mode: "form", requestedSchema: droidSchema() });
  assert.ok(form);
  assert.deepEqual(form.questions, [
    {
      id: "question_1",
      header: "Fixture choice",
      question: "Which fixture choice?",
      options: [
        { label: "First fixture choice", description: "First fixture choice", value: "option_1" },
        { label: "Second fixture choice", description: "Second fixture choice", value: "option_2" },
      ],
    },
  ]);
  assert.deepEqual(form.respond({ question_1: "option_2" }), {
    action: "accept",
    content: { question_1: "option_2" },
  });
  // The client already offers custom answers, so the hidden *_other companion comes back with
  // the choice set to "other" (T3's extractDroidElicitationForm).
  assert.deepEqual(form.respond({ question_1: "A fixture answer" }), {
    action: "accept",
    content: { question_1: "other", question_1_other: "A fixture answer" },
  });
  assert.deepEqual(form.respond({ question_1: "   " }), { action: "cancel" });
  assert.deepEqual(form.respond({}), { action: "cancel" });
});

test("droid: an attachment suffix on a selected choice stays with the custom text", () => {
  const form = acpAgentHooks("droid").extractElicitationForm({ mode: "form", requestedSchema: droidSchema() });
  assert.ok(form);
  assert.deepEqual(
    form.respond({ question_1: 'option_1\n\nAttached image "shot.png": "file:///tmp/shot.png"' }),
    {
      action: "accept",
      content: {
        question_1: "other",
        question_1_other: 'First fixture choice\n\nAttached image "shot.png": "file:///tmp/shot.png"',
      },
    },
  );
});

test("droid: incomplete or foreign forms return undefined so the generic parser applies", () => {
  const hooks = acpAgentHooks("droid");
  const fallback = (schema) => parseElicitationForm(schema, "The agent asks a question.");
  assert.equal(
    hooks.extractElicitationForm({
      mode: "form",
      requestedSchema: droidSchema({
        extra: { question_2: droidField("question_2", "Second", "Second?", [["option_1", "One"], ["other", "Other"]]) },
        required: ["question_1", "question_2"],
      }),
    }),
    undefined,
    "a form missing question_2's companion is not a complete Droid form",
  );
  assert.ok(
    fallback(
      droidSchema({
        extra: { question_2: droidField("question_2", "Second", "Second?", [["option_1", "One"], ["other", "Other"]]) },
        required: ["question_1", "question_2"],
      }),
    ),
    "the generic parser can still show it",
  );
  assert.equal(
    hooks.extractElicitationForm({
      mode: "form",
      requestedSchema: droidSchema({ required: [] }),
    }),
    undefined,
    "Droid requires every question it asks",
  );
  assert.equal(
    hooks.extractElicitationForm({
      mode: "form",
      requestedSchema: droidSchema({ extra: { free_text: { type: "string" } } }),
    }),
    undefined,
    "an unknown property is not hidden by Droid's form parser",
  );
  assert.equal(
    hooks.extractElicitationForm({ mode: "form", requestedSchema: { properties: {}, required: [] } }),
    undefined,
  );
  assert.equal(hooks.extractElicitationForm({ mode: "url", requestedSchema: droidSchema() }), undefined);
});

const ompField = (title, description, options) => ({
  type: "string",
  title,
  ...(description === undefined ? {} : { description }),
  oneOf: options.map(([value, label, detail]) => ({
    const: value,
    title: label,
    ...(detail === undefined ? {} : { description: detail }),
  })),
});

function ompSchema({ extra = {} } = {}) {
  return {
    type: "object",
    properties: {
      q1: ompField("Which OMP fixture?", "Fixture header", [
        ["alpha", "Alpha", "The first fixture option"],
        ["beta", "Beta"],
      ]),
      q1__other: { type: "string", title: "Other (type your own)" },
      ...extra,
    },
  };
}

test("omp: a complete form uses the question title and stores custom answers under __other", () => {
  const form = acpAgentHooks("omp").extractElicitationForm({ mode: "form", requestedSchema: ompSchema() });
  assert.ok(form);
  assert.deepEqual(form.questions, [
    {
      id: "q1",
      header: "Fixture header",
      question: "Which OMP fixture?",
      options: [
        { label: "Alpha", value: "alpha", description: "The first fixture option" },
        { label: "Beta", value: "beta", description: "Beta" },
      ],
    },
  ]);
  assert.deepEqual(form.respond({ q1: "beta" }), { action: "accept", content: { q1: "beta" } });
  assert.deepEqual(form.respond({ q1: "OMP custom answer" }), {
    action: "accept",
    content: { q1__other: "OMP custom answer" },
  });
  assert.deepEqual(form.respond({ q1: "  " }), { action: "cancel" });
  assert.deepEqual(form.respond({}), { action: "cancel" });
});

test("omp: incomplete or foreign forms return undefined so the generic parser applies", () => {
  const hooks = acpAgentHooks("omp");
  const withoutCompanion = ompSchema();
  delete withoutCompanion.properties.q1__other;
  assert.equal(hooks.extractElicitationForm({ mode: "form", requestedSchema: withoutCompanion }), undefined);
  assert.ok(
    parseElicitationForm(withoutCompanion, "The agent asks a question."),
    "the generic parser handles a form OMP's parser does not recognize",
  );
  assert.equal(
    hooks.extractElicitationForm({ mode: "form", requestedSchema: ompSchema({ extra: { other: { type: "string" } } }) }),
    undefined,
    "unknown fields are not hidden",
  );
  const wrongCompanion = ompSchema();
  wrongCompanion.properties.q1__other.title = "Something else";
  assert.equal(hooks.extractElicitationForm({ mode: "form", requestedSchema: wrongCompanion }), undefined);
  assert.equal(hooks.extractElicitationForm({ mode: "form", requestedSchema: { properties: {} } }), undefined);
});

// ---------------------------------------------------------------------------------------------
// Kimi tool calls.
// ---------------------------------------------------------------------------------------------

test("kimi: streamed JSON arguments leave the bare tool name for a permission frame", () => {
  const normalize = acpAgentHooks("kimi").normalizeToolCall;
  assert.equal(typeof normalize, "function");
  const toolCall = { toolCallId: "t1", title: 'delegate_task: {"mode":"async","task":"Ru', kind: "other" };
  assert.deepEqual(normalize(toolCall), { ...toolCall, title: "delegate_task" });
  assert.deepEqual(normalize({ ...toolCall, title: 'delegate_task: {"mode":"async","task":"Ru...cho child-result-42\'"}' }), {
    ...toolCall,
    title: "delegate_task",
  });
  // Only a bare name or a JSON opening brace is a Kimi-style title; built-ins keep their prose.
  assert.equal(normalize({ ...toolCall, title: "delegate_task" }).title, "delegate_task");
  assert.equal(normalize({ ...toolCall, title: "Read File" }).title, "Read File");
  assert.equal(normalize({ ...toolCall, title: "html_render:" }).title, "html_render:");
  assert.deepEqual(normalize({ toolCallId: "t2" }), { toolCallId: "t2" });
});

// ---------------------------------------------------------------------------------------------
// Model catalogs: Mistral Vibe per-model thinking levels, GLM/Kimi bare names.
// ---------------------------------------------------------------------------------------------

const vibeModels = [
  { value: "mistral-large-4-0-3", name: "mistral-large-4-0-3" },
  { value: "mistral-medium-3.5", name: "mistral-medium-3.5" },
];

function vibeSetup(currentModel, levels, currentLevel = "high") {
  return {
    configOptions: [
      { id: "model", name: "Model", category: "model", type: "select", currentValue: currentModel, options: vibeModels },
      {
        id: "thinking",
        name: "Thinking",
        category: "thinking",
        type: "select",
        currentValue: currentLevel,
        options: levels.map((value) => ({ value, name: value })),
      },
    ],
  };
}

test("mistral-vibe: the thinking levels belong to the session's model, not every model", () => {
  const large = acpModelCatalog(vibeSetup("mistral-large-4-0-3", ["low", "medium", "high"]), "mistral-vibe");
  assert.deepEqual(
    large.models.map((model) => [model.id, model.efforts.map((effort) => effort.id), model.defaultEffort]),
    [
      ["mistral-large-4-0-3", ["low", "medium", "high"], "high"],
      ["mistral-medium-3.5", [], undefined],
    ],
  );
  const medium = acpModelCatalog(
    vibeSetup("mistral-medium-3.5", ["off", "high"], "high"),
    "mistral-vibe",
  );
  assert.deepEqual(
    medium.models.map((model) => [model.id, model.efforts.map((effort) => effort.id)]),
    [
      ["mistral-large-4-0-3", []],
      ["mistral-medium-3.5", ["off", "high"]],
    ],
  );
  // The category is still recognized for any agent (it was already generic); the quirk is the
  // per-model scope above.
  assert.deepEqual(
    acpModelCatalog(vibeSetup("mistral-large-4-0-3", ["low", "high"]), "default").models[1].efforts.map(
      (effort) => effort.id,
    ),
    ["low", "high"],
  );
});

test("glm and kimi: bare model names are their ids and supportsReasoningEffort false drops efforts", () => {
  const setup = {
    configOptions: [
      {
        id: "model",
        name: "Model",
        category: "model",
        type: "select",
        currentValue: "glm-4.7",
        options: [{ value: "glm-4.7" }, { value: "kimi-k3" }],
      },
      {
        id: "effort",
        name: "Effort",
        category: "thought_level",
        type: "select",
        currentValue: "high",
        options: [{ value: "low", name: "Low" }, { value: "high", name: "High" }],
      },
    ],
    models: {
      availableModels: [
        { modelId: "glm-4.7", name: "", _meta: { supportsReasoningEffort: false } },
        { modelId: "kimi-k3", name: "" },
      ],
    },
  };
  const catalog = acpModelCatalog(setup, "glm");
  assert.deepEqual(
    catalog.models.map((model) => [model.id, model.name, model.efforts.map((effort) => effort.id)]),
    [
      ["glm-4.7", "glm-4.7", []],
      ["kimi-k3", "kimi-k3", ["low", "high"]],
    ],
  );
  assert.equal(catalog.models[0].isDefault, true);
  assert.equal(catalog.models[0].defaultEffort, undefined);
});

// ---------------------------------------------------------------------------------------------
// Kiro: launch knowledge, config ids and the autopilot never-on rule.
// ---------------------------------------------------------------------------------------------

const KIRO_AGENT = { command: "kiro-cli", args: [], env: {}, id: "kiro" };

test("kiro: empty args become the V3 launch, and explicit args win", () => {
  assert.deepEqual(KIRO_ACP_ARGS, ["acp", "--agent-engine=v3", "--auth-method=cli"]);
  assert.deepEqual(acpAgentArgs({ command: "kiro-cli", id: "kiro" }), KIRO_ACP_ARGS);
  assert.deepEqual(acpAgentArgs({ command: "kiro-cli", args: [], id: "kiro" }), KIRO_ACP_ARGS);
  assert.deepEqual(acpAgentArgs({ command: "kiro-cli", args: ["--verbose"], id: "kiro" }), ["--verbose"]);
  assert.deepEqual(acpAgentArgs({ command: "kiro-cli", args: [], id: "default" }), []);
  assert.deepEqual(KIRO_CONFIG_IDS, { model: "model", effort: "effortLevel", mode: "mode", autopilot: "autopilot" });
});

test("another agent id keeps the generic launch and the default hooks", () => {
  assert.deepEqual(acpAgentArgs({ command: "agent", args: [], id: "mystery" }), []);
  assert.equal(acpAgentHooks("mystery"), ACP_AGENTS.default);
  assert.equal(acpAgentHooks("").extractElicitationForm, undefined);
  assert.equal(acpAgentHooks(" ").normalizeToolCall, undefined);
  assert.equal(ACP_AGENTS.default.extractElicitationForm, undefined);
  assert.equal(ACP_AGENTS.default.normalizeToolCall, undefined);
});

function kiroOptions(options = {}) {
  const state = options.map((option) => ({ ...option }));
  return {
    state,
    set(configId, value) {
      const option = state.find((candidate) => candidate.id === configId);
      if (option !== undefined) option.currentValue = value;
    },
    current(id) {
      return state.find((option) => option.id === id);
    },
  };
}

function kiroAgent({ extensions = [KIRO_COMPACT_METHOD], options } = {}) {
  const config = kiroOptions(
    options ?? [
      {
        id: "mode",
        name: "Mode",
        category: "mode",
        type: "select",
        currentValue: "vibe",
        options: [
          { value: "vibe", name: "Default" },
          { value: "spec", name: "Spec" },
        ],
      },
      {
        id: "effortLevel",
        name: "Effort",
        category: "thought_level",
        type: "select",
        currentValue: "high",
        options: [
          { value: "low", name: "Low" },
          { value: "high", name: "High" },
        ],
      },
      {
        id: "autopilot",
        name: "Autopilot",
        type: "select",
        currentValue: "on",
        options: [
          { value: "on", name: "Autopilot" },
          { value: "off", name: "Supervised" },
        ],
      },
    ],
  );
  const state = { spawned: 0, closed: 0, written: [], promptId: undefined, sessionOptions: undefined };
  let line;
  let exit;
  const api = {
    send: (frame) => line(JSON.stringify(frame)),
    respond: (id, result) => api.send({ jsonrpc: "2.0", id, result }),
    notify: (method, params) => api.send({ jsonrpc: "2.0", method, params }),
    spawn: (options) => {
      state.spawned++;
      state.sessionOptions = options;
      return {
        write(text) {
          const frame = JSON.parse(text);
          state.written.push(frame);
          const { id, method, params } = frame;
          if (id === undefined) return;
          if (method === "initialize") {
            api.respond(id, {
              protocolVersion: 1,
              agentCapabilities: {
                loadSession: true,
                sessionCapabilities: { close: {}, fork: {} },
                _meta: { kiro: { extensionMethods: extensions } },
              },
              authMethods: [],
            });
            return;
          }
          if (method === "session/new") {
            api.respond(id, { sessionId: "s1", configOptions: config.state });
            return;
          }
          if (method === "session/set_config_option") {
            config.set(params.configId, params.value);
            api.respond(id, { configOptions: config.state });
            return;
          }
          if (method === "session/prompt") {
            state.promptId = id;
            return;
          }
          if (method === "_session/steer") {
            api.respond(id, { queued: true, messageId: "steer-from-kiro" });
            return;
          }
          if (method === "_kiro/session/compact") {
            api.respond(id, { success: true });
            return;
          }
          if (method === "session/close") api.respond(id, {});
        },
        onLine(handler) {
          line = handler;
        },
        onStderr() {},
        onError() {},
        exited: new Promise((resolve) => (exit = resolve)),
        async close() {
          state.closed++;
          exit({ code: 0, signal: null });
        },
      };
    },
    state,
    config,
  };
  return api;
}

function boot({ spawn, ...familyOptions } = {}) {
  const input = new PassThrough();
  const output = new PassThrough();
  const frames = [];
  const all = [];
  const waiters = [];
  createInterface({ input: output }).on("line", (line) => {
    const frame = JSON.parse(line);
    all.push(frame);
    frames.push(frame);
    for (const waiter of [...waiters]) waiter();
  });
  runHost({ family: acpFamily({ spawn, ...familyOptions }), input, output });
  const next = (predicate) =>
    new Promise((resolve) => {
      const check = () => {
        const index = frames.findIndex(predicate);
        if (index < 0) return false;
        resolve(frames.splice(index, 1)[0]);
        const at = waiters.indexOf(check);
        if (at >= 0) waiters.splice(at, 1);
        return true;
      };
      if (!check()) waiters.push(check);
    });
  return { next, send: (frame) => input.write(`${JSON.stringify(frame)}\n`), all };
}

async function handshake(h) {
  await h.next((frame) => frame.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.next((frame) => frame.id === 1);
}

async function openKiro(h, agent = kiroAgent(), extra = {}, id = 2) {
  h.send({
    id,
    type: "open",
    operation: "create",
    sessionId: "s",
    cwd: WORKSPACE,
    options: { agent: KIRO_AGENT, ...extra },
  });
  const opened = await h.next((frame) => frame.id === id);
  assert.equal(opened.ok, true, JSON.stringify(opened));
  return opened;
}

test("kiro: the process gets the V3 args and session options use Kiro's config ids", async () => {
  const agent = kiroAgent();
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  await openKiro(h, agent, { model: "claude-opus-5.5", effort: "low", mode: "spec" });
  assert.deepEqual(agent.state.sessionOptions.args, KIRO_ACP_ARGS);
  assert.deepEqual(
    agent.state.written
      .filter((frame) => frame.method === "session/set_config_option")
      .map((frame) => [frame.params.configId, frame.params.value]),
    [
      ["mode", "spec"],
      ["model", "claude-opus-5.5"],
      ["effortLevel", "low"],
      ["autopilot", "off"],
    ],
  );
});

test("kiro: autopilot is always written off and never on, even when the request or the agent says on", async () => {
  const agent = kiroAgent();
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  await openKiro(h, agent, { model: "claude-haiku-4.5", autopilot: "on" });
  const autopilot = agent.state.written.filter(
    (frame) => frame.method === "session/set_config_option" && frame.params.configId === "autopilot",
  );
  assert.equal(autopilot.length, 1);
  assert.deepEqual(autopilot[0].params, { sessionId: "s1", configId: "autopilot", value: "off" });
  assert.ok(!agent.state.written.some((frame) => frame.params?.value === "on"), "autopilot on never reaches Kiro");

  // A later advert that says on is corrected again, still with off.
  agent.notify("session/update", {
    sessionId: "s1",
    update: {
      sessionUpdate: "config_option_update",
      configOptions: agent.config.state.map((option) =>
        option.id === "autopilot" ? { ...option, currentValue: "on" } : option,
      ),
    },
  });
  await settle();
  const writes = agent.state.written.filter(
    (frame) => frame.method === "session/set_config_option" && frame.params.configId === "autopilot",
  );
  assert.ok(writes.length >= 2, "the new advert is corrected");
  assert.ok(writes.every((frame) => frame.params.value === "off"));
  assert.ok(!agent.state.written.some((frame) => frame.params?.value === "on"));
});

test("kiro: a model Kiro has not listed is still written, so the agent can report it", async () => {
  const list = [
    {
      id: "model",
      name: "Model",
      category: "model",
      type: "select",
      currentValue: "claude-haiku-4.5",
      options: [{ value: "claude-haiku-4.5", name: "Claude Haiku 4.5" }],
    },
    {
      id: "autopilot",
      name: "Autopilot",
      type: "select",
      currentValue: "off",
      options: [
        { value: "on", name: "Autopilot" },
        { value: "off", name: "Supervised" },
      ],
    },
  ];
  const agent = kiroAgent({ options: list });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  await openKiro(h, agent, { model: "not-a-kiro-model" });
  assert.deepEqual(
    agent.state.written
      .filter((frame) => frame.method === "session/set_config_option")
      .map((frame) => [frame.params.configId, frame.params.value]),
    [["model", "not-a-kiro-model"]],
  );
});

test("kiro: /compact uses the advertised extension and ends one completed run", async () => {
  const agent = kiroAgent();
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  await openKiro(h, agent);
  h.send({ id: 3, type: "send", sessionId: "s", message: "/compact" });
  const accepted = await h.next((frame) => frame.id === 3);
  assert.equal(accepted.ok, true, JSON.stringify(accepted));
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.deepEqual(done.result, { reason: "completed", threadDisposition: "reusable" });
  assert.deepEqual(
    agent.state.written.filter((frame) => frame.method === "_kiro/session/compact").map((frame) => frame.params),
    [{ sessionId: "s1" }],
  );
  assert.ok(!agent.state.written.some((frame) => frame.method === "session/prompt"));
});

test("kiro: steer uses _session/steer and leaves the prompt running", async () => {
  const agent = kiroAgent();
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  await openKiro(h, agent);
  h.send({ id: 3, type: "send", sessionId: "s", message: "first" });
  await h.next((frame) => frame.id === 3);
  h.send({ id: 4, type: "steer", sendId: 3, messageId: "m-1", text: "steer this" });
  assert.deepEqual((await h.next((frame) => frame.id === 4)).result, { outcome: "queued", messageId: "m-1" });
  assert.deepEqual(
    agent.state.written.filter((frame) => frame.method === "_session/steer").map((frame) => frame.params),
    [{ sessionId: "s1", message: "steer this" }],
  );
  assert.ok(!agent.state.written.some((frame) => frame.method === "session/cancel"));
  agent.respond(agent.state.promptId, { stopReason: "end_turn" });
  const done = await h.next((frame) => frame.type === "runDone");
  assert.equal(done.result.reason, "completed");
});

// ---------------------------------------------------------------------------------------------
// Kiro MCP tool call normalization.
// ---------------------------------------------------------------------------------------------

test("kiro: normalizeKiroToolCall extracts <serverName>::<tool_id> and leaves ordinary calls untouched", () => {
  assert.equal(acpAgentHooks("kiro").normalizeToolCall, normalizeKiroToolCall);
  const mcpCall = {
    toolCallId: "t1",
    title: "Calling MCP tool",
    _meta: { kiro: { serverName: "github" } },
    rawInput: { tool_id: "get_issue", issue: 42 },
  };
  assert.deepEqual(normalizeKiroToolCall(mcpCall), { ...mcpCall, title: "github::get_issue" });

  // Trims surrounding whitespace on serverName/tool_id and ignores missing/blank parts.
  assert.equal(
    normalizeKiroToolCall({
      toolCallId: "t2",
      title: "Original",
      _meta: { kiro: { serverName: " docs " } },
      rawInput: { tool_id: " search " },
    }).title,
    "docs::search",
  );
  const ordinary = { toolCallId: "t3", title: "Read File", rawInput: { path: "README.md" } };
  assert.equal(normalizeKiroToolCall(ordinary), ordinary);
  const blankId = { toolCallId: "t4", title: "Tool", _meta: { kiro: { serverName: "srv" } }, rawInput: { tool_id: "   " } };
  assert.equal(normalizeKiroToolCall(blankId), blankId);
  assert.equal(normalizeKiroToolCall(null), null);
});

test("kiro: permission frame uses normalized <serverName>::<tool_id> from tracked tool_call", async () => {
  const agent = kiroAgent();
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  await openKiro(h, agent);
  h.send({ id: 3, type: "send", sessionId: "s", message: "use mcp" });
  await h.next((frame) => frame.id === 3);

  agent.notify("session/update", {
    sessionId: "s1",
    update: {
      sessionUpdate: "tool_call",
      toolCallId: "mcp-1",
      title: "Run MCP",
      kind: "other",
      _meta: { kiro: { serverName: "linear" } },
      rawInput: { tool_id: "list_issues" },
    },
  });
  agent.send({
    jsonrpc: "2.0",
    id: 901,
    method: "session/request_permission",
    params: {
      sessionId: "s1",
      toolCall: { toolCallId: "mcp-1" },
      options: [{ optionId: "allow-once", name: "Allow once", kind: "allow_once" }],
    },
  });
  const ask = await h.next((frame) => frame.type === "permission" && frame.sendId === 3);
  assert.equal(ask.tool, "linear::list_issues");
  assert.equal(ask.input.toolCall.title, "linear::list_issues");
  h.send({ id: 4, type: "respond", requestId: ask.requestId, decision: { behavior: "allow" } });
  await h.next((frame) => frame.id === 4);
  agent.respond(agent.state.promptId, { stopReason: "end_turn" });
  await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
});

// ---------------------------------------------------------------------------------------------
// FX, Antigravity, Grok hooks and protocol wiring.
// ---------------------------------------------------------------------------------------------

function scriptedAcp({ onInitialize, onSessionNew, onSetConfigOption, onSetMode } = {}) {
  const state = { spawned: 0, closed: 0, written: [], spawnOptions: undefined };
  let line;
  let exit;
  return {
    state,
    spawn: (options) => {
      state.spawned++;
      state.spawnOptions = options;
      return {
        write(text) {
          const frame = JSON.parse(text);
          state.written.push(frame);
          const { id, method, params } = frame;
          if (id === undefined) return;
          const reply = (result) => line(JSON.stringify({ jsonrpc: "2.0", id, result }));
          if (method === "initialize") {
            reply(onInitialize?.(params) ?? { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] });
          } else if (method === "session/new") {
            reply(onSessionNew?.(params) ?? { sessionId: "s1" });
          } else if (method === "session/set_config_option") {
            reply(onSetConfigOption?.(params) ?? {});
          } else if (method === "session/set_mode") {
            reply(onSetMode?.(params) ?? {});
          } else if (method === "session/close") {
            reply({});
          }
        },
        onLine(handler) {
          line = handler;
        },
        onStderr() {},
        onError() {},
        exited: new Promise((resolve) => (exit = resolve)),
        async close() {
          state.closed++;
          exit({ code: 0, signal: null });
        },
      };
    },
  };
}

test("fx: hooks export expected metadata and isFxToolCallCancelled checks cancellation shapes", () => {
  const hooks = acpAgentHooks("fx");
  assert.equal(hooks.isToolCallCancelled, isFxToolCallCancelled);
  assert.deepEqual(hooks.sessionMeta, { fx: { profileMcpServers: true } });
  assert.equal(hooks.defaultEffort, "medium");
  assert.deepEqual(hooks.modeAliases, { auto: ["auto", "code"] });
  assert.equal(hooks.defaultModelSentinel, "default");
  assert.equal(hooks.backendSeparator, ":");

  assert.equal(isFxToolCallCancelled({ sessionUpdate: "tool_call_update", toolCallId: "1", status: "cancelled" }), true);
  assert.equal(isFxToolCallCancelled({ status: "cancelled" }), true);
  assert.equal(
    isFxToolCallCancelled({ sessionUpdate: "tool_call_update", toolCallId: "2", status: "failed", rawOutput: "Command interrupted by user" }),
    true,
  );
  assert.equal(
    isFxToolCallCancelled({ sessionUpdate: "tool_call_update", toolCallId: "3", status: "failed", error: { message: "Operation cancelled" } }),
    true,
  );
  assert.equal(
    isFxToolCallCancelled({ sessionUpdate: "tool_call_update", toolCallId: "4", status: "failed", error: { code: -32800 } }),
    true,
  );
  assert.equal(
    isFxToolCallCancelled({ sessionUpdate: "tool_call_update", toolCallId: "5", status: "failed", rawOutput: { error: "permission denied" } }),
    false,
  );
  assert.equal(isFxToolCallCancelled({ sessionUpdate: "tool_call_update", toolCallId: "6", status: "completed" }), false);
  assert.equal(isFxToolCallCancelled({ sessionUpdate: "agent_message_chunk", status: "cancelled" }), false);
  assert.equal(isFxToolCallCancelled(null), false);
});

test("fx: merges sessionMeta, splits provider:model sequentially, resolves modeAliases, applies defaultEffort, and skips default sentinel", async () => {
  let configOptions = [
    {
      id: "provider",
      name: "Provider",
      type: "select",
      currentValue: "anthropic",
      options: [
        { value: "anthropic", name: "Anthropic" },
        { value: "openai", name: "OpenAI" },
      ],
    },
    {
      id: "model",
      name: "Model",
      category: "model",
      type: "select",
      currentValue: "claude-sonnet-4",
      options: [{ value: "claude-sonnet-4", name: "Claude Sonnet 4" }],
    },
    {
      id: "effort",
      name: "Effort",
      category: "thought_level",
      type: "select",
      currentValue: "high",
      options: [
        { value: "low", name: "Low" },
        { value: "medium", name: "Medium" },
        { value: "high", name: "High" },
      ],
    },
    {
      id: "mode",
      name: "Mode",
      category: "mode",
      type: "select",
      currentValue: "ask",
      options: [
        { value: "ask", name: "Ask" },
        { value: "code", name: "Code" },
      ],
    },
  ];
  const agent = scriptedAcp({
    onSessionNew: () => ({ sessionId: "fx-1", configOptions }),
    onSetConfigOption: (params) => {
      if (params.configId === "provider" && params.value === "openai") {
        configOptions = configOptions.map((opt) =>
          opt.id === "provider"
            ? { ...opt, currentValue: "openai" }
            : opt.id === "model"
              ? { ...opt, currentValue: "gpt-4.1", options: [{ value: "gpt-5", name: "GPT-5" }] }
              : opt,
        );
      } else {
        configOptions = configOptions.map((opt) => (opt.id === params.configId ? { ...opt, currentValue: params.value } : opt));
      }
      return { configOptions };
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s-fx",
    cwd: WORKSPACE,
    options: {
      agent: { command: "fx", args: [], env: {}, id: "fx" },
      _meta: { existing: "keep", fx: { customFlag: true } },
      model: "openai:gpt-5",
      mode: "auto",
    },
  });
  const opened = await h.next((frame) => frame.id === 2);
  assert.equal(opened.ok, true, JSON.stringify(opened));

  const sessionNew = agent.state.written.find((frame) => frame.method === "session/new");
  assert.deepEqual(sessionNew.params._meta, {
    existing: "keep",
    fx: { customFlag: true, profileMcpServers: true },
  });

  const configWrites = agent.state.written
    .filter((frame) => frame.method === "session/set_config_option")
    .map((frame) => [frame.params.configId, frame.params.value]);
  assert.deepEqual(configWrites, [
    ["provider", "openai"],
    ["model", "gpt-5"],
    ["effort", "medium"],
    ["mode", "code"],
  ]);

  // "default" sentinel model skips model config writes.
  const sentinelAgent = scriptedAcp({
    onSessionNew: () => ({
      sessionId: "fx-2",
      configOptions: [
        { id: "model", category: "model", type: "select", currentValue: "gpt-5", options: [{ value: "gpt-5", name: "GPT-5" }] },
      ],
    }),
  });
  const h2 = boot({ spawn: sentinelAgent.spawn });
  await handshake(h2);
  h2.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s-fx-default",
    cwd: WORKSPACE,
    options: { agent: { command: "fx", args: [], env: {}, id: "fx" }, model: "default" },
  });
  assert.equal((await h2.next((frame) => frame.id === 2)).ok, true);
  assert.deepEqual(
    sentinelAgent.state.written.filter((frame) => frame.method === "session/set_config_option"),
    [],
  );
});

test("antigravity: agy launches with ['acp'], strips ambient env unless explicit, skips sentinel model, and maps modes", async () => {
  const hooks = acpAgentHooks("antigravity");
  assert.deepEqual(hooks.launchArgsFor("agy"), ["acp"]);
  assert.deepEqual(hooks.launchArgsFor("/usr/local/bin/agy"), ["acp"]);
  assert.deepEqual(hooks.launchArgsFor("C:\\Tools\\AGY.EXE"), ["acp"]);
  assert.deepEqual(hooks.launchArgsFor("agy.cmd"), ["acp"]);
  assert.deepEqual(hooks.launchArgsFor("antigravity"), []);
  assert.deepEqual(hooks.launchArgsFor(""), []);
  assert.deepEqual(acpAgentArgs({ command: "/opt/agy", args: [], id: "antigravity" }), ["acp"]);
  assert.deepEqual(acpAgentArgs({ command: "/opt/agy", args: ["--flag"], id: "antigravity" }), ["--flag"]);
  assert.deepEqual(acpAgentArgs({ command: "antigravity", args: [], id: "antigravity" }), []);

  const agent = scriptedAcp({
    onSessionNew: () => ({
      sessionId: "agy-1",
      configOptions: [
        { id: "model", category: "model", type: "select", currentValue: "gemini-pro", options: [{ value: "gemini-pro", name: "Gemini Pro" }] },
        {
          id: "mode",
          category: "mode",
          type: "select",
          currentValue: "default",
          options: [
            { value: "default", name: "Default" },
            { value: "auto_edit", name: "Auto Edit" },
            { value: "yolo", name: "YOLO" },
          ],
        },
      ],
    }),
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s-agy",
    cwd: WORKSPACE,
    confinement: {
      env: {
        PATH: "/usr/bin",
        GOOGLE_API_KEY: "ambient-google",
        GEMINI_API_KEY: "ambient-gemini",
        GOOGLE_APPLICATION_CREDENTIALS: "/ambient/creds.json",
        KEEP_ME: "yes",
      },
    },
    options: {
      agent: {
        command: "/usr/local/bin/agy",
        args: [],
        env: { GEMINI_API_KEY: "explicit-gemini" },
        id: "antigravity",
      },
      model: "antigravity-default",
      mode: "auto_edits",
    },
  });
  const opened = await h.next((frame) => frame.id === 2);
  assert.equal(opened.ok, true, JSON.stringify(opened));
  assert.deepEqual(agent.state.spawnOptions.args, ["acp"]);
  assert.deepEqual(agent.state.spawnOptions.env, {
    PATH: "/usr/bin",
    KEEP_ME: "yes",
    GEMINI_API_KEY: "explicit-gemini",
  });
  assert.deepEqual(
    agent.state.written.filter((frame) => frame.method === "session/set_config_option").map((frame) => [frame.params.configId, frame.params.value]),
    [["mode", "auto_edit"]],
  );
});

test("grok: defaultModelSentinel skips writing 'default' model", async () => {
  assert.equal(acpAgentHooks("grok").defaultModelSentinel, "default");
  const agent = scriptedAcp({
    onSessionNew: () => ({
      sessionId: "grok-1",
      models: { currentModelId: "grok-3", availableModels: [{ modelId: "grok-3", name: "Grok 3" }] },
    }),
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s-grok",
    cwd: WORKSPACE,
    options: { agent: { command: "grok", args: [], env: {}, id: "grok" }, model: "default" },
  });
  assert.equal((await h.next((frame) => frame.id === 2)).ok, true);
  assert.deepEqual(
    agent.state.written.filter((frame) => frame.method === "session/set_model" || frame.method === "session/set_config_option"),
    [],
  );
});

test("fx: /compact is refused with UnsupportedCompact", async () => {
  const agent = scriptedAcp({
    onSessionNew: () => ({ sessionId: "fx-compact", configOptions: [] }),
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s-fx",
    cwd: WORKSPACE,
    options: { agent: { command: "fx", args: [], env: {}, id: "fx" } },
  });
  assert.equal((await h.next((f) => f.id === 2)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s-fx", message: "/compact" });
  const refused = await h.next((f) => f.id === 3);
  assert.equal(refused.ok, false);
  assert.equal(refused.error.cause.name, "UnsupportedCompact");
  assert.equal(refused.error.cause.kind, "unsupported");
});

test("kiro: /compact without advertised extension is UnsupportedCompact; with extension emits compaction lifecycle and rejects steer", async () => {
  const olderKiro = kiroAgent({ extensions: [] });
  const hOld = boot({ spawn: olderKiro.spawn });
  await handshake(hOld);
  await openKiro(hOld, olderKiro);
  hOld.send({ id: 3, type: "send", sessionId: "s", message: "/compact" });
  const refused = await hOld.next((f) => f.id === 3);
  assert.equal(refused.ok, false);
  assert.equal(refused.error.cause.name, "UnsupportedCompact");
  assert.equal(refused.error.cause.kind, "unsupported");

  // Delayed Kiro compact that emits session_info_update summarization_completed suppresses fallback completed delta.
  let compactId;
  let line;
  const kiroWithSummary = {
    state: { written: [], closed: 0 },
    spawn() {
      return {
        write(text) {
          const frame = JSON.parse(text);
          kiroWithSummary.state.written.push(frame);
          if (frame.method === "initialize") {
            line(JSON.stringify({ jsonrpc: "2.0", id: frame.id, result: { protocolVersion: 1, agentCapabilities: { _meta: { kiro: { extensionMethods: [KIRO_COMPACT_METHOD] } } }, authMethods: [] } }));
          } else if (frame.method === "session/new") {
            line(JSON.stringify({ jsonrpc: "2.0", id: frame.id, result: { sessionId: "k-sum", configOptions: [] } }));
          } else if (frame.method === KIRO_COMPACT_METHOD) {
            compactId = frame.id;
          }
        },
        onLine: (fn) => { line = fn; },
        onStderr() {},
        onError() {},
        exited: new Promise(() => {}),
        close: async () => { kiroWithSummary.state.closed++; },
      };
    },
  };
  const h = boot({ spawn: kiroWithSummary.spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: WORKSPACE, options: { agent: { command: "kiro-cli", args: [], env: {}, id: "kiro" } } });
  assert.equal((await h.next((f) => f.id === 2)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s", message: "/compact" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);

  h.send({ id: 4, type: "steer", sendId: 3, messageId: "m-1", text: "steer during compact" });
  assert.deepEqual((await h.next((f) => f.id === 4)).result, { outcome: "rejected", messageId: "m-1" });

  line(JSON.stringify({
    jsonrpc: "2.0",
    method: "session/update",
    params: {
      sessionId: "k-sum",
      update: { sessionUpdate: "session_info_update", _meta: { kiro: { kind: "summarization_completed", conversationSummary: "kept" } } },
    },
  }));
  line(JSON.stringify({ jsonrpc: "2.0", id: compactId, result: { success: true } }));
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.deepEqual(done.result, { reason: "completed", threadDisposition: "reusable" });
  const updates = h.all.filter((f) => f.type === "delta" && f.sendId === 3).map((f) => f.update);
  assert.equal(updates[0].sessionUpdate, "compaction_update");
  assert.equal(updates[0].status, "in_progress");
  assert.equal(updates.filter((u) => u.sessionUpdate === "compaction_update" && u.status === "completed").length, 0);
  assert.ok(updates.some((u) => u.sessionUpdate === "session_info_update" && u._meta?.kiro?.kind === "summarization_completed"));
});

test("gemini: strips ambient Google/Gemini env unless explicit, skips 'default' sentinel, and maps modes", async () => {
  const hooks = acpAgentHooks("gemini");
  assert.equal(hooks.defaultModelSentinel, "default");
  assert.deepEqual(hooks.stripAmbientEnv, ["GOOGLE_API_KEY", "GEMINI_API_KEY", "GOOGLE_APPLICATION_CREDENTIALS"]);
  assert.deepEqual(hooks.modeMap, { supervised: "default", auto_edits: "auto_edit", full_access: "yolo" });

  const agent = scriptedAcp({
    onSessionNew: () => ({
      sessionId: "gemini-1",
      configOptions: [
        { id: "model", category: "model", type: "select", currentValue: "gemini-2.5-pro", options: [{ value: "gemini-2.5-pro", name: "Gemini 2.5 Pro" }] },
        {
          id: "mode",
          category: "mode",
          type: "select",
          currentValue: "default",
          options: [
            { value: "default", name: "Default" },
            { value: "auto_edit", name: "Auto Edit" },
            { value: "yolo", name: "YOLO" },
          ],
        },
      ],
    }),
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s-gemini",
    cwd: WORKSPACE,
    confinement: {
      env: {
        PATH: "/usr/bin",
        GEMINI_HOME: "/home/user/.gemini",
        GOOGLE_API_KEY: "ambient-google",
        GEMINI_API_KEY: "ambient-gemini",
        GOOGLE_APPLICATION_CREDENTIALS: "/ambient/creds.json",
        KEEP_ME: "yes",
      },
    },
    options: {
      agent: {
        command: "gemini",
        args: ["--acp"],
        env: { GEMINI_API_KEY: "explicit-gemini" },
        id: "gemini",
      },
      model: "default",
      mode: "auto_edits",
    },
  });
  const opened = await h.next((frame) => frame.id === 2);
  assert.equal(opened.ok, true, JSON.stringify(opened));
  assert.deepEqual(agent.state.spawnOptions.args, ["--acp"]);
  assert.deepEqual(agent.state.spawnOptions.env, {
    PATH: "/usr/bin",
    GEMINI_HOME: "/home/user/.gemini",
    KEEP_ME: "yes",
    GEMINI_API_KEY: "explicit-gemini",
  });
  assert.deepEqual(
    agent.state.written.filter((frame) => frame.method === "session/set_config_option").map((frame) => [frame.params.configId, frame.params.value]),
    [["mode", "auto_edit"]],
  );
});
