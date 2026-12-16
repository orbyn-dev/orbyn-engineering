import assert from "node:assert/strict";
import { test } from "node:test";
import { acpAgentArgs } from "../../src/families/acp.mjs";
import {
  ACP_AGENTS,
  acpAgentHooks,
  KIRO_ACP_ARGS,
  KIRO_COMPACT_METHOD,
  KIRO_CONFIG_IDS,
  normalizeKiroToolCall,
} from "../../src/families/acpAgents.mjs";
import { boot } from "./replayAcp.mjs";
import { kiroAgent, openKiro } from "./replayKiro.mjs";
import { handshake, settle } from "../support/harness.mjs";

const WORKSPACE = "/work";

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

