import assert from "node:assert/strict";
import { PassThrough } from "node:stream";
import { createInterface } from "node:readline";
import { test } from "node:test";
import { runHost } from "../src/host.mjs";
import { acpAgentArgs, acpFamily, acpModelCatalog } from "../src/families/acp.mjs";
import {
  ACP_AGENTS,
  acpAgentHooks,
  DEEPSEEK_ACP_ARGS,
  DEEPSEEK_CONFIG_IDS,
  DEEPSEEK_EFFORT_CONFIG_ID,
  DEEPSEEK_MODEL_CONFIG_ID,
} from "../src/families/acpAgents.mjs";

const WORKSPACE = "/work";
const settle = (ms = 40) => new Promise((resolve) => setTimeout(resolve, ms));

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
  const next = (predicate, timeoutMs = 15_000) =>
    new Promise((resolve, reject) => {
      let deadline = null;
      function stop() {
        if (deadline !== null) {
          clearTimeout(deadline);
          deadline = null;
        }
        const indexOfCheck = waiters.indexOf(check);
        if (indexOfCheck >= 0) waiters.splice(indexOfCheck, 1);
      }
      function check() {
        const index = frames.findIndex(predicate);
        if (index < 0) return false;
        stop();
        resolve(frames.splice(index, 1)[0]);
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
  const send = (frame) => input.write(`${JSON.stringify(frame)}\n`);
  return { next, send, all, input };
}

async function handshake(h) {
  await h.next((frame) => frame.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.next((frame) => frame.id === 1);
}

function scripted({ onRequest } = {}) {
  const state = { spawned: 0, closed: 0, written: [], options: undefined, spawns: [] };
  let line;
  let exit;
  const api = {
    send: (frame) => line(JSON.stringify(frame)),
    respond: (id, result) => api.send({ jsonrpc: "2.0", id, result }),
    fail: (id, error) => api.send({ jsonrpc: "2.0", id, error }),
    notify: (method, params) => api.send({ jsonrpc: "2.0", method, params }),
    spawn: (options) => {
      state.spawned++;
      state.options = options;
      state.spawns.push(options);
      return {
        write(text) {
          const frame = JSON.parse(text);
          state.written.push(frame);
          onRequest?.(frame, api);
        },
        onLine(handler) {
          line = handler;
        },
        onStderr(handler) {
          state.stderrHandler = handler;
        },
        onError() {},
        exited: new Promise((resolve) => (exit = resolve)),
        async close() {
          state.closed++;
          exit({ code: 0, signal: null });
        },
      };
    },
    state,
  };
  return api;
}

test("deepseek: launchArgs default to --profile acp, DSH_PERMISSION_MODE passes through, and DEEPSEEK_API_KEY is untouched", async () => {
  assert.deepEqual(DEEPSEEK_ACP_ARGS, ["--profile", "acp"]);
  assert.equal(DEEPSEEK_MODEL_CONFIG_ID, "model");
  assert.equal(DEEPSEEK_EFFORT_CONFIG_ID, "reasoning_effort");
  assert.deepEqual(DEEPSEEK_CONFIG_IDS, { model: "model", effort: "reasoning_effort" });
  assert.equal(ACP_AGENTS.deepseek.defaultModelSentinel, "default");
  assert.equal(acpAgentHooks("deepseek").stripAmbientEnv, undefined);
  assert.deepEqual(acpAgentArgs({ id: "deepseek", command: "dsh", args: [] }), ["--profile", "acp"]);
  assert.deepEqual(acpAgentArgs({ id: "deepseek", command: "dsh", args: ["--profile", "acp", "--custom"] }), ["--profile", "acp", "--custom"]);

  for (const modeValue of ["workspace-write", "danger-full-access"]) {
    const agent = scripted({
      onRequest(frame, api) {
        if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
        if (frame.method === "session/new") api.respond(frame.id, { sessionId: `dsh-${modeValue}` });
      },
    });
    const h = boot({ spawn: agent.spawn });
    await handshake(h);
    h.send({
      id: 2,
      type: "open",
      operation: "create",
      sessionId: `s-${modeValue}`,
      cwd: WORKSPACE,
      confinement: {
        env: {
          PATH: "/usr/bin",
          DSH_PERMISSION_MODE: "danger-full-access",
          DEEPSEEK_API_KEY: "ds-live-secret-preserved",
        },
      },
      options: {
        agent: {
          id: "deepseek",
          command: "dsh",
          args: [],
          env: { DSH_PERMISSION_MODE: modeValue },
        },
      },
    });
    const opened = await h.next((frame) => frame.id === 2);
    assert.equal(opened.ok, true, JSON.stringify(opened));
    assert.equal(agent.state.options.command, "dsh");
    assert.deepEqual(agent.state.options.args, ["--profile", "acp"]);
    assert.equal(agent.state.options.env.DSH_PERMISSION_MODE, modeValue);
    assert.equal(agent.state.options.env.DEEPSEEK_API_KEY, "ds-live-secret-preserved");
  }
});

test("deepseek: initialize accepts direct v1 reply and falls back to plain v1 when v2 offer returns JSON-RPC error", async () => {
  const direct = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        api.respond(frame.id, {
          protocolVersion: 1,
          agentInfo: { name: "dsh", version: "0.9.0" },
          agentCapabilities: { loadSession: false, sessionCapabilities: { list: {}, resume: {}, close: {} } },
          authMethods: [],
        });
      }
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "dsh-direct" });
    },
  });
  const h1 = boot({ spawn: direct.spawn });
  await handshake(h1);
  h1.send({ id: 2, type: "open", operation: "create", sessionId: "s1", cwd: WORKSPACE, options: { agent: { id: "deepseek", command: "dsh", args: [], env: {} } } });
  const ok1 = await h1.next((frame) => frame.id === 2);
  assert.equal(ok1.ok, true);
  assert.equal(direct.state.written.filter((f) => f.method === "initialize").length, 1);

  const strictV1 = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        if (frame.params.protocolVersion !== 1 || frame.params.info !== undefined) {
          api.fail(frame.id, { code: -32602, message: "unsupported protocol version 2" });
          return;
        }
        api.respond(frame.id, {
          protocolVersion: 1,
          agentInfo: { name: "dsh", version: "0.9.0" },
          agentCapabilities: { loadSession: false, sessionCapabilities: { list: {}, resume: {}, close: {} } },
          authMethods: [],
        });
      }
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "dsh-v1" });
    },
  });
  const h2 = boot({ spawn: strictV1.spawn });
  await handshake(h2);
  h2.send({ id: 2, type: "open", operation: "create", sessionId: "s2", cwd: WORKSPACE, options: { agent: { id: "deepseek", command: "dsh", args: [], env: {} } } });
  const ok2 = await h2.next((frame) => frame.id === 2);
  assert.equal(ok2.ok, true, JSON.stringify(ok2));
  const inits = strictV1.state.written.filter((f) => f.method === "initialize");
  assert.equal(inits.length, 2);
  assert.equal(inits[0].params.protocolVersion, 2);
  assert.deepEqual(inits[1].params, { protocolVersion: 1, clientInfo: { name: "Orbyn", version: "1" }, clientCapabilities: {} });
});

test("deepseek: models catalog reads configOptions with and without thought_level category and closes throwaway session", async () => {
  const withoutCategory = acpModelCatalog(
    {
      configOptions: [
        {
          id: "model",
          name: "Model",
          type: "select",
          currentValue: "deepseek-chat",
          options: [
            { value: "deepseek-chat", name: "DeepSeek Chat" },
            { value: "deepseek-reasoner", name: "DeepSeek Reasoner" },
          ],
        },
        {
          id: "reasoning_effort",
          name: "Reasoning Effort",
          type: "select",
          currentValue: "medium",
          options: [
            { value: "off", name: "Off" },
            { value: "low", name: "Low" },
            { value: "medium", name: "Medium" },
            { value: "high", name: "High" },
            { value: "max", name: "Max" },
          ],
        },
      ],
    },
    "deepseek",
  );
  assert.deepEqual(
    withoutCategory.models.map((m) => [m.id, m.name, m.isDefault, m.defaultEffort]),
    [
      ["deepseek-chat", "DeepSeek Chat", true, "medium"],
      ["deepseek-reasoner", "DeepSeek Reasoner", false, "medium"],
    ],
  );
  assert.deepEqual(
    withoutCategory.models[0].efforts.map((e) => e.id),
    ["off", "low", "medium", "high", "max"],
  );

  const agent = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        api.respond(frame.id, {
          protocolVersion: 1,
          agentInfo: { name: "dsh", version: "0.9.1" },
          agentCapabilities: { loadSession: false, sessionCapabilities: { list: {}, resume: {}, close: {} } },
          authMethods: [],
        });
      }
      if (frame.method === "session/new") {
        api.respond(frame.id, {
          sessionId: "dsh-catalog",
          configOptions: [
            {
              id: "model",
              category: "model",
              type: "select",
              currentValue: "deepseek-reasoner",
              options: [
                { value: "deepseek-chat", name: "DeepSeek Chat" },
                { value: "deepseek-reasoner", name: "DeepSeek Reasoner" },
              ],
            },
            {
              id: "reasoning_effort",
              category: "thought_level",
              type: "select",
              currentValue: "high",
              options: [
                { value: "off", name: "Off" },
                { value: "high", name: "High" },
                { value: "max", name: "Max" },
              ],
            },
          ],
        });
      }
      if (frame.method === "session/close") api.respond(frame.id, {});
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({
    id: 2,
    type: "models",
    agent: { id: "deepseek", command: "dsh", args: [], env: {} },
    cwd: WORKSPACE,
  });
  const res = await h.next((frame) => frame.id === 2);
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.equal(res.result.agentVersion, "0.9.1");
  assert.equal(res.result.models[1].isDefault, true);
  assert.equal(res.result.models[1].defaultEffort, "high");
  await settle();
  assert.ok(agent.state.written.some((f) => f.method === "session/close" && f.params.sessionId === "dsh-catalog"));
  assert.equal(agent.state.closed, 1);
});

test("deepseek: sets model and reasoning_effort with alias mapping, skips default sentinel, and rejects unknown effort", async () => {
  const baseOptions = [
    {
      id: "model",
      type: "select",
      currentValue: "deepseek-chat",
      options: [
        { value: "deepseek-chat", name: "DeepSeek Chat" },
        { value: "deepseek-reasoner", name: "DeepSeek Reasoner" },
      ],
    },
    {
      id: "reasoning_effort",
      type: "select",
      currentValue: "medium",
      options: [
        { value: "off", name: "Off" },
        { value: "low", name: "Low" },
        { value: "medium", name: "Medium" },
        { value: "high", name: "High" },
        { value: "max", name: "Max" },
      ],
    },
  ];
  let current = baseOptions;
  const agent = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "dsh-s1", configOptions: current });
      if (frame.method === "session/set_config_option") {
        current = current.map((o) => (o.id === frame.params.configId ? { ...o, currentValue: frame.params.value } : o));
        api.respond(frame.id, { configOptions: current });
      }
      if (frame.method === "session/prompt") api.respond(frame.id, { stopReason: "end_turn" });
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s1",
    cwd: WORKSPACE,
    options: {
      agent: { id: "deepseek", command: "dsh", args: [], env: {} },
      model: "default",
      effort: "xhigh",
    },
  });
  assert.equal((await h.next((f) => f.id === 2)).ok, true);
  assert.deepEqual(
    agent.state.written.filter((f) => f.method === "session/set_config_option").map((f) => [f.params.configId, f.params.value]),
    [["reasoning_effort", "max"]],
    "default model sentinel skipped; xhigh mapped to max",
  );

  // Explicit model + none -> off alias on send
  h.send({ id: 3, type: "send", sessionId: "s1", message: "hello", options: { model: "deepseek-reasoner", effort: "none" } });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);
  await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.deepEqual(
    agent.state.written.filter((f) => f.method === "session/set_config_option").slice(1).map((f) => [f.params.configId, f.params.value]),
    [
      ["model", "deepseek-reasoner"],
      ["reasoning_effort", "off"],
    ],
  );

  // Unlisted effort rejected with invalid_request before prompt
  h.send({ id: 4, type: "send", sessionId: "s1", message: "bad", options: { effort: "turbo-ultra" } });
  const bad = await h.next((f) => f.id === 4);
  assert.equal(bad.ok, false);
  assert.equal(bad.error.cause.kind, "invalid_request");
});

test("deepseek: listSessions calls session/list on open session and throwaway agent, and refuses when unsupported", async () => {
  const openAgent = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        api.respond(frame.id, {
          protocolVersion: 1,
          agentCapabilities: { sessionCapabilities: { list: {}, close: {} } },
          authMethods: [],
        });
      }
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "dsh-open" });
      if (frame.method === "session/list") {
        api.respond(frame.id, {
          sessions: [{ sessionId: "saved-1", cwd: WORKSPACE, title: "First" }],
          nextCursor: "cur-2",
        });
      }
    },
  });
  const h1 = boot({ spawn: openAgent.spawn });
  await handshake(h1);
  h1.send({ id: 2, type: "open", operation: "create", sessionId: "s1", cwd: WORKSPACE, options: { agent: { id: "deepseek", command: "dsh", args: [], env: {} } } });
  assert.equal((await h1.next((f) => f.id === 2)).ok, true);
  h1.send({ id: 3, type: "listSessions", sessionId: "s1", cwd: "/other", cursor: "cur-1" });
  const page1 = await h1.next((f) => f.id === 3);
  assert.equal(page1.ok, true, JSON.stringify(page1));
  assert.deepEqual(page1.result, {
    sessions: [{ sessionId: "saved-1", cwd: WORKSPACE, title: "First" }],
    nextCursor: "cur-2",
  });
  assert.deepEqual(openAgent.state.written.find((f) => f.method === "session/list").params, {
    cwd: "/other",
    cursor: "cur-1",
  });

  // Throwaway agent
  const throwaway = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        api.respond(frame.id, {
          protocolVersion: 1,
          agentCapabilities: { sessionCapabilities: { list: {} } },
          authMethods: [],
        });
      }
      if (frame.method === "session/list") {
        api.respond(frame.id, { sessions: [{ sessionId: "saved-2", cwd: WORKSPACE }] });
      }
    },
  });
  const h2 = boot({ spawn: throwaway.spawn });
  await handshake(h2);
  h2.send({ id: 2, type: "listSessions", agent: { id: "deepseek", command: "dsh", args: [], env: {} }, cwd: WORKSPACE });
  const page2 = await h2.next((f) => f.id === 2);
  assert.equal(page2.ok, true);
  assert.deepEqual(page2.result, { sessions: [{ sessionId: "saved-2", cwd: WORKSPACE }] });
  await settle();
  assert.equal(throwaway.state.closed, 1);

  // Unsupported when sessionCapabilities.list is absent
  const noList = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        api.respond(frame.id, { protocolVersion: 1, agentCapabilities: { sessionCapabilities: {} }, authMethods: [] });
      }
    },
  });
  const h3 = boot({ spawn: noList.spawn });
  await handshake(h3);
  h3.send({ id: 2, type: "listSessions", agent: { id: "deepseek", command: "dsh", args: [], env: {} }, cwd: WORKSPACE });
  const unsupported = await h3.next((f) => f.id === 2);
  assert.equal(unsupported.ok, false);
  assert.equal(unsupported.error.cause.kind, "unsupported");
  await settle();
  assert.equal(noList.state.closed, 1);
});

test("deepseek: resume uses session/resume when loadSession is false, adopts configOptions, maps -32002, and closes with session/close", async () => {
  const resumed = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        api.respond(frame.id, {
          protocolVersion: 1,
          agentCapabilities: {
            loadSession: false,
            mcpCapabilities: { http: true },
            sessionCapabilities: { resume: {}, close: {} },
          },
          authMethods: [],
        });
      }
      if (frame.method === "session/resume") {
        api.respond(frame.id, {
          sessionId: "dsh-saved-1",
          configOptions: [
            {
              id: "model",
              type: "select",
              currentValue: "deepseek-reasoner",
              options: [{ value: "deepseek-reasoner", name: "DeepSeek Reasoner" }],
            },
            {
              id: "reasoning_effort",
              type: "select",
              currentValue: "high",
              options: [{ value: "low", name: "Low" }, { value: "high", name: "High" }],
            },
          ],
        });
      }
      if (frame.method === "session/close") api.respond(frame.id, {});
    },
  });
  const h = boot({ spawn: resumed.spawn });
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "resume",
    sessionId: "s-res",
    engineSessionId: "dsh-saved-1",
    cwd: WORKSPACE,
    options: {
      agent: { id: "deepseek", command: "dsh", args: [], env: {} },
      mcpServers: [{ name: "orbyn_engineering", type: "http", url: "http://127.0.0.1:7331/mcp" }],
    },
  });
  const opened = await h.next((f) => f.id === 2);
  assert.equal(opened.ok, true, JSON.stringify(opened));
  assert.deepEqual(opened.result, { engineSessionId: "dsh-saved-1" });
  const resumeCall = resumed.state.written.find((f) => f.method === "session/resume");
  assert.deepEqual(resumeCall.params, {
    sessionId: "dsh-saved-1",
    cwd: WORKSPACE,
    mcpServers: [{ name: "orbyn_engineering", type: "http", url: "http://127.0.0.1:7331/mcp", headers: [] }],
  });

  h.send({ id: 3, type: "models", sessionId: "s-res" });
  const catalog = await h.next((f) => f.id === 3);
  assert.equal(catalog.result.models[0].id, "deepseek-reasoner");
  assert.equal(catalog.result.models[0].defaultEffort, "high");

  h.send({ id: 4, type: "closeSession", sessionId: "s-res" });
  assert.equal((await h.next((f) => f.id === 4)).ok, true);
  await settle();
  assert.ok(resumed.state.written.some((f) => f.method === "session/close" && f.params.sessionId === "dsh-saved-1"));

  // -32002 maps to session_lost
  const missing = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        api.respond(frame.id, {
          protocolVersion: 1,
          agentCapabilities: { loadSession: false, sessionCapabilities: { resume: {} } },
          authMethods: [],
        });
      }
      if (frame.method === "session/resume") {
        api.fail(frame.id, { code: -32002, message: "Session not found" });
      }
    },
  });
  const hMissing = boot({ spawn: missing.spawn });
  await handshake(hMissing);
  hMissing.send({
    id: 2,
    type: "open",
    operation: "resume",
    sessionId: "s-missing",
    engineSessionId: "gone-1",
    cwd: WORKSPACE,
    options: { agent: { id: "deepseek", command: "dsh", args: [], env: {} } },
  });
  const lost = await hMissing.next((f) => f.id === 2);
  assert.equal(lost.ok, false);
  assert.equal(lost.error.cause.kind, "session_lost");
});

test("deepseek: mcpServers attaches stdio bridge and http with headers array while skipping unsupported transports", async () => {
  const agent = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") {
        api.respond(frame.id, {
          protocolVersion: 1,
          agentCapabilities: { mcpCapabilities: { http: true } },
          authMethods: [],
        });
      }
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "dsh-mcp" });
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s-mcp",
    cwd: WORKSPACE,
    options: {
      agent: { id: "deepseek", command: "dsh", args: [], env: {} },
      mcpServers: [
        {
          name: "orbyn_engineering",
          command: "/opt/orbyn/bin/orbyn",
          args: ["acp-mcp-bridge"],
          env: { ORBYN_ACP_MCP_ENDPOINT_FILE: "/run/acp-mcp-endpoint" },
        },
        {
          name: "orbyn_http",
          type: "http",
          url: "http://127.0.0.1:7331/mcp/tok",
        },
        {
          name: "acp_only",
          type: "acp",
          serverId: "srv-1",
        },
      ],
    },
  });
  assert.equal((await h.next((f) => f.id === 2)).ok, true);
  const sent = agent.state.written.find((f) => f.method === "session/new");
  assert.deepEqual(sent.params.mcpServers, [
    {
      name: "orbyn_engineering",
      command: "/opt/orbyn/bin/orbyn",
      args: ["acp-mcp-bridge"],
      env: [{ name: "ORBYN_ACP_MCP_ENDPOINT_FILE", value: "/run/acp-mcp-endpoint" }],
    },
    {
      name: "orbyn_http",
      type: "http",
      url: "http://127.0.0.1:7331/mcp/tok",
      headers: [],
    },
  ]);
  const skipped = h.all.find((f) => f.type === "log" && f.event.type === "mcpServerSkipped");
  assert.deepEqual(skipped.event, { type: "mcpServerSkipped", name: "acp_only", transport: "acp", sessionId: "s-mcp" });
});
