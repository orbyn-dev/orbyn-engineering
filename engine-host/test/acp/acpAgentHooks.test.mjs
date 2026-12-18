import assert from "node:assert/strict";
import { test } from "node:test";
import { acpAgentArgs } from "../../src/families/acp.mjs";
import {
  acpAgentHooks,
  isFxToolCallCancelled,
  KIRO_ACP_ARGS,
  KIRO_COMPACT_METHOD,
} from "../../src/families/acpAgents.mjs";
import { boot } from "./replayAcp.mjs";
import { kiroAgent, openKiro } from "./replayKiro.mjs";
import { handshake, settle } from "../support/harness.mjs";

const WORKSPACE = "/work";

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

test("antigravity: agy launches with ['acp'], strips 18 ambient env vars case-insensitively, sets auto-update off, skips sentinel model, and keeps wire mode default", async () => {
  const hooks = acpAgentHooks("antigravity");
  assert.deepEqual(hooks.launchArgsFor("agy"), ["acp"]);
  assert.deepEqual(hooks.launchArgsFor("/usr/local/bin/agy"), ["acp"]);
  assert.deepEqual(hooks.launchArgsFor("C:\\Tools\\AGY.EXE"), ["acp"]);
  assert.deepEqual(hooks.launchArgsFor("agy.cmd"), ["acp"]);
  assert.deepEqual(hooks.launchArgsFor("antigravity"), ["acp"]);
  assert.deepEqual(hooks.launchArgsFor("agy_acp_server"), []);
  assert.deepEqual(hooks.launchArgsFor(""), []);
  assert.deepEqual(acpAgentArgs({ command: "/opt/agy", args: [], id: "antigravity" }), ["acp"]);
  assert.deepEqual(acpAgentArgs({ command: "/opt/agy", args: ["--flag"], id: "antigravity" }), ["--flag"]);
  assert.deepEqual(acpAgentArgs({ command: "antigravity", args: [], id: "antigravity" }), ["acp"]);
  assert.deepEqual(acpAgentArgs({ command: "agy_acp_server", args: [], id: "antigravity" }), []);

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
        google_api_key: "ambient-google",
        GEMINI_API_KEY: "ambient-gemini",
        GOOGLE_APPLICATION_CREDENTIALS: "/ambient/creds.json",
        AGY_CLI_DISABLE_AUTO_UPDATE: "false",
        browser: "firefox",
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
    AGY_CLI_DISABLE_AUTO_UPDATE: "true",
    GEMINI_API_KEY: "explicit-gemini",
  });
  assert.deepEqual(
    agent.state.written.filter((frame) => frame.method === "session/set_config_option").map((frame) => [frame.params.configId, frame.params.value]),
    [["mode", "default"]],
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
