import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { AGENT, answer, ask, boot, incoming, notification, open, promptLine, replayAcp, reply, request, runs, scripted, sessionHead, START } from "./replayAcp.mjs";
import { handshake, settle } from "../support/harness.mjs";

const fixture = (name) => fileURLToPath(new URL(`../fixtures/acp/${name}.ndjson`, import.meta.url));
const WORKSPACE = "/work";

function synthetic(body) {
  const replay = replayAcp([START, ...body], { workspace: WORKSPACE });
  const h = boot({ spawn: replay.spawn });
  return { replay, h };
}

async function syntheticReady(body) {
  const { replay, h } = synthetic(body);
  await handshake(h);
  const opened = await open(h);
  assert.equal(opened.ok, true, JSON.stringify(opened));
  return { replay, h };
}

test("a stray fs or terminal request is refused with method-not-found and only its method is logged", async () => {
  const frames = [];
  const agent = scripted({
    onRequest(frame) {
      frames.push(frame);
      if (frame.method === "initialize") agent.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] });
      if (frame.method === "session/new") agent.respond(frame.id, { sessionId: "s1" });
      if (frame.method === "session/prompt") {
        agent.request(701, "fs/read_text_file", { sessionId: "s1", path: "/etc/passwd" });
        agent.request(702, "terminal/create", { sessionId: "s1", command: "id" });
      }
      if (frame.method === undefined && frame.id === 702) {
        agent.notify("session/update", { sessionId: "s1", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ok" } } });
        agent.respond(frames.find((item) => item.method === "session/prompt").id, { stopReason: "end_turn" });
      }
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  assert.equal((await open(h)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((frame) => frame.type === "runDone");
  const response = agent.state.written.find((frame) => frame.method === undefined && frame.id === 701);
  assert.equal(response.error.code, -32601);
  assert.equal(agent.state.written.find((frame) => frame.method === "initialize").params.clientCapabilities.fs, undefined);
  assert.equal(agent.state.written.find((frame) => frame.method === "initialize").params.clientCapabilities.terminal, undefined);
  const log = h.all.find((frame) => frame.type === "log" && frame.event.type === "unsupportedAgentRequest");
  assert.deepEqual(log.event, { type: "unsupportedAgentRequest", method: "fs/read_text_file" });
  assert.deepEqual(agent.state.closed, 0);
});

test("confinement prefixes the command, replaces the environment and merges only the agent's env", async () => {
  process.env.ORBYN_TEST_LEAK = "leak";
  const agent = replayAcp(fixture("simple"), { workspace: WORKSPACE });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  const confinement = { argvPrefix: ["/usr/bin/sandbox-exec", "-f", "/p.sb", "--"], env: { PATH: "/bin", HOME: "/h", ORBYN_WORKER_ID: "w-1" }, cwd: WORKSPACE, writeRoots: [WORKSPACE] };
  const opened = await open(h, {
    options: { agent: { command: "/opt/agent", args: ["--acp"], env: { AGENT_VAR: "1" } } },
    request: { confinement },
  });
  assert.equal(opened.ok, true, JSON.stringify(opened));
  const [spawn] = agent.spawns;
  assert.equal(spawn.command, "/usr/bin/sandbox-exec");
  assert.deepEqual(spawn.args, ["-f", "/p.sb", "--", "/opt/agent", "--acp"]);
  assert.deepEqual(spawn.env, { PATH: "/bin", HOME: "/h", ORBYN_WORKER_ID: "w-1", AGENT_VAR: "1" });
  assert.equal(spawn.cwd, WORKSPACE);
  delete process.env.ORBYN_TEST_LEAK;
  assert.deepEqual(agent.failures, []);
});

test("open refusals start nothing: no agent, bad prefix, missing resume/fork support", async () => {
  const agent = scripted({ onRequest() {} });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  const refuse = async (id, request) => {
    h.send({ id, type: "open", operation: "create", sessionId: `s${id}`, cwd: WORKSPACE, ...request });
    return h.next((frame) => frame.id === id);
  };
  const noAgent = await refuse(2, { options: {} });
  assert.equal(noAgent.error.cause.kind, "invalid_request");
  const badPrefix = await refuse(3, { options: { agent: AGENT }, confinement: { argvPrefix: ["ok", ""] } });
  assert.equal(badPrefix.error.cause.kind, "invalid_request");
  const resume = await refuse(4, { operation: "resume", options: { agent: AGENT } });
  assert.equal(resume.error.cause.kind, "invalid_request");
  assert.equal(agent.state.spawned, 0);
  agent.done();
});

test("resume uses session/load only when the agent advertises it, otherwise unsupported", async () => {
  const load = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") load.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true, promptCapabilities: {} }, authMethods: [] });
      if (frame.method === "session/load") load.respond(frame.id, { configOptions: [] });
    },
  });
  const h = boot({ spawn: load.spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "resume", engineSessionId: "old-session", sessionId: "s", cwd: WORKSPACE, options: { agent: AGENT } });
  const opened = await h.next((frame) => frame.id === 2);
  assert.deepEqual(opened.result, { engineSessionId: "old-session" });
  assert.deepEqual(load.state.written.find((frame) => frame.method === "session/load").params, {
    sessionId: "old-session",
    cwd: WORKSPACE,
    mcpServers: [],
  });
  await settle();

  const noLoad = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") noLoad.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: false }, authMethods: [] });
    },
  });
  const other = boot({ spawn: noLoad.spawn });
  await handshake(other);
  other.send({ id: 2, type: "open", operation: "resume", engineSessionId: "old-session", sessionId: "s", cwd: WORKSPACE, options: { agent: AGENT } });
  const refused = await other.next((frame) => frame.id === 2);
  assert.equal(refused.error.cause.kind, "unsupported");
  await settle();
  assert.equal(noLoad.state.closed, 1, "the unused process was stopped");
});

test("fork opens only when the agent advertises session/fork", async () => {
  const fork = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") fork.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true, sessionCapabilities: { fork: {} } }, authMethods: [] });
      if (frame.method === "session/fork") fork.respond(frame.id, { sessionId: "forked-session" });
    },
  });
  const h = boot({ spawn: fork.spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "fork", engineSessionId: "old-session", sessionId: "s", cwd: WORKSPACE, options: { agent: AGENT } });
  assert.deepEqual((await h.next((frame) => frame.id === 2)).result, { engineSessionId: "forked-session" });
  assert.deepEqual(fork.state.written.find((frame) => frame.method === "session/fork").params, {
    sessionId: "old-session",
    cwd: WORKSPACE,
    mcpServers: [],
  });

  const noFork = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") noFork.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] });
    },
  });
  const other = boot({ spawn: noFork.spawn });
  await handshake(other);
  other.send({ id: 2, type: "open", operation: "fork", engineSessionId: "old-session", sessionId: "s", cwd: WORKSPACE, options: { agent: AGENT } });
  assert.equal((await other.next((frame) => frame.id === 2)).error.cause.kind, "unsupported");
  await settle();
  assert.equal(noFork.state.closed, 1);
});

test("an agent that requires sign-in fails open as auth unless the options name a method", async () => {
  const denied = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") denied.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [{ id: "login", name: "Log in" }] });
      if (frame.method === "session/new") denied.fail(frame.id, { code: -32000, message: "Authentication required" });
    },
  });
  const h = boot({ spawn: denied.spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: WORKSPACE, options: { agent: AGENT } });
  const refused = await h.next((frame) => frame.id === 2);
  assert.equal(refused.error.cause.kind, "auth");
  await settle();
  assert.equal(denied.state.closed, 1);

  const allowed = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") allowed.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [{ id: "login", name: "Log in" }] });
      if (frame.method === "authenticate") {
        assert.deepEqual(frame.params, { methodId: "login" });
        allowed.respond(frame.id, {});
      }
      if (frame.method === "session/new") {
        if (allowed.state.authenticated !== true) allowed.fail(frame.id, { code: -32000, message: "Authentication required" });
        else allowed.respond(frame.id, { sessionId: "s1" });
      }
    },
  });
  const other = boot({ spawn: allowed.spawn });
  await handshake(other);
  other.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: WORKSPACE, options: { agent: AGENT, authMethodId: "login" } });
  // The handler above flips `authenticated` when it sees the authenticate call; patch it in.
  const opened = await other.next((frame) => frame.id === 2);
  assert.equal(opened.ok, true, JSON.stringify(opened));
  assert.ok(allowed.state.written.some((frame) => frame.method === "authenticate"));
});

test("mcpServers convert to ACP servers, and transport the agent does not support is skipped", async () => {
  const agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") {
        agent.respond(frame.id, {
          protocolVersion: 1,
          agentCapabilities: { loadSession: true, mcpCapabilities: { http: true, sse: true } },
          authMethods: [],
        });
      }
      if (frame.method === "session/new") agent.respond(frame.id, { sessionId: "s1" });
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  const mcpServers = [
    { name: "orbyn", type: "http", url: "http://127.0.0.1:7331/mcp", headers: { Authorization: "Bearer token" } },
    { name: "echo", command: "/bin/echo", args: ["hi"], env: { A: "1" } },
    { name: "acp-only", type: "acp", serverId: "acp-only" },
  ];
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: WORKSPACE, options: { agent: AGENT, mcpServers } });
  assert.equal((await h.next((frame) => frame.id === 2)).ok, true);
  const sent = agent.state.written.find((frame) => frame.method === "session/new");
  assert.deepEqual(sent.params.mcpServers, [
    { name: "orbyn", type: "http", url: "http://127.0.0.1:7331/mcp", headers: [{ name: "Authorization", value: "Bearer token" }] },
    { name: "echo", command: "/bin/echo", args: ["hi"], env: [{ name: "A", value: "1" }] },
  ]);
  const skipped = h.all.find((frame) => frame.type === "log" && frame.event.type === "mcpServerSkipped");
  assert.deepEqual(skipped.event, { type: "mcpServerSkipped", name: "acp-only", transport: "acp", sessionId: "s" });
});

const readStart = { sessionUpdate: "tool_call", toolCallId: "a", name: "read", title: "read", kind: "read", status: "pending" };
test("OpenCode binds a path-titled permission to the matching live read only", async () => {
  const absolute = "/work/ARCHITECTURE.md";
  for (const [agent, patch, expected, path = absolute] of [
    ["opencode", {}, "read"],
    ["opencode", {}, "read", "ARCHITECTURE.md"],
    ["opencode", { locations: [{ path: "/work/other" }] }, absolute],
    ["opencode", { toolCallId: "other" }, absolute],
    ["opencode", { kind: "execute" }, absolute],
    ["opencode", { name: "edit" }, absolute],
    ["opencode", { name: undefined }, absolute],
    ["opencode", { rawInput: { path: "/work/other" } }, absolute],
    ["opencode", { rawInput: { path: absolute, command: "rm file" } }, absolute],
    ["default", {}, absolute],
  ]) {
    const { replay, h } = synthetic([
      ...sessionHead(), promptLine(),
      incoming("start", "session/update", { sessionId: "s1", update: readStart }),
      incoming("args", "session/update", { sessionId: "s1", update: {
        sessionUpdate: "tool_call_update", toolCallId: "a", locations: [{ path: absolute }], rawInput: { path },
      } }),
      ask("permission", "session/request_permission", {
        sessionId: "s1", toolCall: { toolCallId: "a", name: "read", title: path, kind: "read",
          status: "pending", locations: [{ path: absolute }], rawInput: { path }, ...patch },
        options: [{ optionId: "reject", name: "No", kind: "reject_once" }],
      }),
      answer("permission.response", "session/request_permission", { outcome: { outcome: "selected", optionId: "reject" } }),
      reply("done", "session/prompt", { stopReason: "end_turn" }),
    ]);
    await handshake(h);
    assert.equal((await open(h, { options: { agent: { ...AGENT, id: agent } } })).ok, true);
    h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
    const frame = await h.next((item) => item.type === "permission");
    assert.equal(frame.tool, expected);
    assert.equal(frame.input.toolCall.title, expected);
    if (expected === "read") assert.deepEqual(frame.input.toolCall.rawInput, { path });
    h.send({ id: 4, type: "respond", requestId: frame.requestId, decision: { behavior: "deny" } });
    await h.next((item) => item.type === "runDone");
    replay.done();
  }
});

test("OpenCode cannot reuse the previous turn's read arguments when a tool ID repeats", async () => {
  const path = "/work/ARCHITECTURE.md";
  const args = { locations: [{ path }], rawInput: { path } };
  const { replay, h } = synthetic([
    ...sessionHead(), promptLine(),
    incoming("first", "session/update", { sessionId: "s1", update: { ...readStart, ...args } }),
    reply("first.done", "session/prompt", { stopReason: "end_turn" }),
    promptLine("again"),
    incoming("second", "session/update", { sessionId: "s1", update: readStart }),
    ask("permission", "session/request_permission", {
      sessionId: "s1", toolCall: { toolCallId: "a", name: "read", title: path, kind: "read", status: "pending", ...args },
      options: [{ optionId: "reject", name: "No", kind: "reject_once" }],
    }),
    answer("permission.response", "session/request_permission", { outcome: { outcome: "selected", optionId: "reject" } }),
    reply("second.done", "session/prompt", { stopReason: "end_turn" }),
  ]);
  await handshake(h);
  assert.equal((await open(h, { options: { agent: { ...AGENT, id: "opencode" } } })).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((item) => item.type === "runDone" && item.sendId === 3);
  h.send({ id: 4, type: "send", sessionId: "s", message: "again" });
  const frame = await h.next((item) => item.type === "permission");
  assert.equal(frame.tool, path);
  assert.equal(frame.input.toolCall.title, path);
  h.send({ id: 5, type: "respond", requestId: frame.requestId, decision: { behavior: "deny" } });
  await h.next((item) => item.type === "runDone" && item.sendId === 4);
  replay.done();
});

test("permission answers: allow is allow_once, deny is reject_once, and always-only allow is denied", async () => {
  const cases = [
    {
      name: "allow-once",
      options: [
        { optionId: "always", name: "Always", kind: "allow_always" },
        { optionId: "once", name: "Once", kind: "allow_once" },
        { optionId: "reject", name: "No", kind: "reject_once" },
      ],
      decision: { behavior: "allow" },
      expected: { outcome: { outcome: "selected", optionId: "once" } },
    },
    {
      name: "deny",
      options: [
        { optionId: "once", name: "Once", kind: "allow_once" },
        { optionId: "reject", name: "No", kind: "reject_once" },
      ],
      decision: { behavior: "deny", message: "no" },
      expected: { outcome: { outcome: "selected", optionId: "reject" } },
    },
    {
      name: "always-only",
      options: [{ optionId: "always", name: "Always", kind: "allow_always" }],
      decision: { behavior: "allow" },
      expected: { outcome: { outcome: "cancelled" } },
    },
    {
      name: "always-only with reject",
      options: [
        { optionId: "always", name: "Always", kind: "allow_always" },
        { optionId: "reject", name: "No", kind: "reject_once" },
      ],
      decision: { behavior: "allow" },
      expected: { outcome: { outcome: "selected", optionId: "reject" } },
    },
  ];
  for (const [index, entry] of cases.entries()) {
    const body = [
      ...sessionHead(),
      promptLine(),
      ask("permission", "session/request_permission", {
        sessionId: "s1",
        toolCall: { toolCallId: "t1", title: "Write file", kind: "edit", status: "pending" },
        options: entry.options,
      }),
      answer("permission.response", "session/request_permission", entry.expected),
      reply("done", "session/prompt", { stopReason: "end_turn" }),
    ];
    const { replay, h } = await syntheticReady(body);
    h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
    const frame = await h.next((item) => item.type === "permission");
    h.send({ id: 40 + index, type: "respond", requestId: frame.requestId, decision: entry.decision });
    assert.equal((await h.next((item) => item.id === 40 + index)).ok, true);
    await h.next((item) => item.type === "runDone");
    replay.done();
  }
});

test("send options apply the selection before the prompt on the same run", async () => {
  const configOptions = [
    { id: "model", name: "Model", category: "model", type: "select", currentValue: "m", options: [{ value: "m", name: "M" }] },
    { id: "thought", name: "Thinking", category: "thought_level", type: "select", currentValue: "high", options: [{ value: "low", name: "Low" }, { value: "high", name: "High" }] },
  ];
  const updated = configOptions.map((option) => (option.id === "thought" ? { ...option, currentValue: "low" } : option));
  const body = [
    ...sessionHead({ session: { configOptions } }),
    request("effort", "session/set_config_option", { sessionId: "s1", configId: "thought", value: "low" }),
    reply("effort.done", "session/set_config_option", { configOptions: updated }),
    promptLine(),
    reply("done", "session/prompt", { stopReason: "end_turn" }),
  ];
  const { replay, h } = await syntheticReady(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi", options: { effort: "low" } });
  assert.equal((await h.next((frame) => frame.id === 3)).ok, true);
  await h.next((frame) => frame.type === "runDone");
  assert.deepEqual(
    replay.outbound.filter((frame) => frame.method === "session/set_config_option" || frame.method === "session/prompt").map((frame) => frame.method),
    ["session/set_config_option", "session/prompt"],
  );
  replay.done();
});

test("a denied question answers the agent with cancel and the run carries on", async () => {
  const body = [
    ...sessionHead(),
    promptLine(),
    ask("elicitation", "elicitation/create", {
      sessionId: "s1",
      mode: "form",
      message: "Pick one.",
      requestedSchema: {
        type: "object",
        properties: { choice: { type: "string", title: "Choice", enum: ["a", "b"] } },
        required: ["choice"],
      },
    }),
    answer("elicitation.cancel", "elicitation/create", { action: "cancel" }),
    reply("done", "session/prompt", { stopReason: "end_turn" }),
  ];
  const { replay, h } = await syntheticReady(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  const question = await h.next((frame) => frame.type === "question");
  h.send({ id: 4, type: "respond", requestId: question.requestId, decision: { behavior: "deny" } });
  assert.deepEqual((await h.next((frame) => frame.id === 4)).result, null);
  const done = await h.next((frame) => frame.type === "runDone");
  assert.equal(done.result.reason, "completed");
  await settle();
  replay.done();
});

test("a late respond is ignored and logged, and never reaches the agent", async () => {
  const body = sessionHead();
  const { replay, h } = await syntheticReady(body);
  h.send({ id: 3, type: "respond", requestId: "p-99", decision: { behavior: "allow" } });
  assert.deepEqual((await h.next((frame) => frame.id === 3)).result, null);
  assert.ok(h.all.some((frame) => frame.type === "log" && frame.event.type === "lateRespond"));
  assert.equal(replay.outbound.filter((frame) => frame.method === undefined).length, 0);
  replay.done();
});

test("cancel refuses the pending ask with the cancelled outcome before session/cancel", async () => {
  const body = [
    ...sessionHead(),
    promptLine(),
    ask("permission", "session/request_permission", {
      sessionId: "s1",
      toolCall: { toolCallId: "t1", title: "Run", kind: "execute" },
      options: [{ optionId: "once", name: "Once", kind: "allow_once" }],
    }),
    answer("permission.cancelled", "session/request_permission", { outcome: { outcome: "cancelled" } }),
    notification("cancel", "session/cancel", { sessionId: "s1" }),
    reply("cancelled", "session/prompt", { stopReason: "cancelled" }),
  ];
  const { replay, h } = await syntheticReady(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((frame) => frame.type === "permission");
  h.send({ id: 4, type: "cancel", sendId: 3 });
  assert.deepEqual((await h.next((frame) => frame.id === 4)).result, { cancelled: true });
  const done = await h.next((frame) => frame.type === "runDone");
  assert.deepEqual(done.result, { reason: "cancelled", threadDisposition: "reusable" });
  await settle();
  assert.equal(runs(h, 3).length, 1);
  replay.done();
});

test("the process exit fails the run broken and stderr is only a redacted excerpt", async () => {
  const agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") agent.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] });
      if (frame.method === "session/new") agent.respond(frame.id, { sessionId: "s1" });
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  assert.equal((await open(h)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((frame) => frame.id === 3);
  agent.stderr(`prompt text that must not leak\nAuthorization: Bearer super-secret-token\nkey=sk-abcdefghijklmnop\n`);
  agent.exit(1);
  const done = await h.next((frame) => frame.type === "runDone");
  assert.equal(done.ok, false);
  assert.equal(done.result.threadDisposition, "broken");
  assert.equal(done.error.cause.kind, "engine");
  assert.match(done.error.cause.message, /Bearer \[redacted\]/);
  assert.match(done.error.cause.message, /\[redacted\]/);
  assert.ok(!JSON.stringify(h.all).includes("super-secret-token"), "no token in any frame");
  assert.ok(!JSON.stringify(h.all).includes("sk-abcdefghijklmnop"), "no key in any frame");
  h.send({ id: 4, type: "send", sessionId: "s", message: "again" });
  assert.equal((await h.next((frame) => frame.id === 4)).error.cause.kind, "session_lost");
});

test("model, effort and mode selections at open go through the session config, then the prompt", async () => {
  const configOptions = [
    { id: "model", name: "Model", category: "model", type: "select", currentValue: "grok-build", options: [{ value: "grok-build", name: "Grok Build" }, { value: "grok-2", name: "Grok 2" }] },
    { id: "thought", name: "Thinking", category: "thought_level", type: "select", currentValue: "high", options: [{ value: "low", name: "Low" }, { value: "high", name: "High" }] },
    { id: "mode", name: "Mode", category: "mode", type: "select", currentValue: "build", options: [{ value: "build", name: "Build" }, { value: "plan", name: "Plan" }] },
  ];
  let current = configOptions;
  const agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") agent.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] });
      if (frame.method === "session/new") agent.respond(frame.id, { sessionId: "s1", configOptions: current });
      if (frame.method === "session/set_config_option") {
        current = current.map((item) => (item.id === frame.params.configId ? { ...item, currentValue: frame.params.value } : item));
        agent.respond(frame.id, { configOptions: current });
      }
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: WORKSPACE, options: { agent: AGENT, model: "grok-2", effort: "low", mode: "plan" } });
  assert.equal((await h.next((frame) => frame.id === 2)).ok, true);
  assert.deepEqual(
    agent.state.written.filter((frame) => frame.method === "session/set_config_option").map((frame) => [frame.params.configId, frame.params.value]),
    [["model", "grok-2"], ["thought", "low"], ["mode", "plan"]],
  );
  h.send({ id: 3, type: "models", sessionId: "s" });
  const catalog = await h.next((frame) => frame.id === 3);
  assert.equal(catalog.ok, true, JSON.stringify(catalog));
  assert.deepEqual(catalog.result.models.map((model) => [model.id, model.name, model.isDefault]), [
    ["grok-build", "Grok Build", false],
    ["grok-2", "Grok 2", true],
  ]);
  assert.deepEqual(catalog.result.models[0].efforts.map((effort) => effort.id), ["low", "high"]);
  assert.equal(catalog.result.models[0].defaultEffort, "low");
});

test("an ACP v2 setup shapes configId options and subject permission requests", async () => {
  const body = [
    request("initialize", "initialize", { protocolVersion: 2, clientInfo: "<any>", clientCapabilities: "<any>" }),
    reply("initialized", "initialize", {
      protocolVersion: 2,
      info: { name: "v2-agent", version: "1" },
      capabilities: { session: { prompt: {}, mcp: {} } },
      authMethods: [],
    }),
    request("session.new", "session/new", { cwd: "<workspace>", mcpServers: "<any>" }),
    reply("session.created", "session/new", {
      sessionId: "s1",
      configOptions: [
        { configId: "model", name: "Model", category: "model", type: "select", currentValue: "m", options: [{ value: "m", name: "M" }] },
      ],
    }),
    promptLine(),
    ask("permission", "session/request_permission", {
      sessionId: "s1",
      title: "Run it",
      subject: { type: "command", toolCallId: "c1" },
      options: [{ optionId: "once", name: "Once", kind: "allow_once" }, { optionId: "reject", name: "No", kind: "reject_once" }],
    }),
    answer("permission.response", "session/request_permission", { outcome: { outcome: "selected", optionId: "once" } }),
    reply("done", "session/prompt", { stopReason: "end_turn" }),
  ];
  const { replay, h } = await syntheticReady(body);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  const askFrame = await h.next((frame) => frame.type === "permission");
  assert.equal(askFrame.tool, "Run it");
  assert.equal(askFrame.input.toolCall.toolCallId, "c1");
  assert.equal(askFrame.input.toolCall.kind, "execute");
  h.send({ id: 4, type: "respond", requestId: askFrame.requestId, decision: { behavior: "allow" } });
  await h.next((frame) => frame.type === "runDone");
  h.send({ id: 5, type: "models", sessionId: "s" });
  const catalog = await h.next((frame) => frame.id === 5);
  assert.deepEqual(catalog.result.models.map((model) => [model.id, model.isDefault]), [["m", true]]);
  await settle();
  replay.done();
});

test("model selection uses session/set_model when the session advertises a model state", async () => {
  const agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") agent.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] });
      if (frame.method === "session/new") agent.respond(frame.id, { sessionId: "s1", models: { currentModelId: "glm", availableModels: [{ modelId: "glm", name: "GLM" }, { modelId: "kimi", name: "Kimi" }] } });
      if (frame.method === "session/set_model") agent.respond(frame.id, {});
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: WORKSPACE, options: { agent: AGENT, model: "kimi" } });
  assert.equal((await h.next((frame) => frame.id === 2)).ok, true);
  assert.deepEqual(agent.state.written.find((frame) => frame.method === "session/set_model").params, {
    sessionId: "s1",
    modelId: "kimi",
  });
  h.send({ id: 3, type: "models", sessionId: "s" });
  assert.deepEqual((await h.next((frame) => frame.id === 3)).result.models.map((model) => [model.id, model.name, model.isDefault]), [
    ["glm", "GLM", false],
    ["kimi", "Kimi", true],
  ]);
});

test("child error during prompt runs onExit before failAll so runDone reports broken disposition", async () => {
  let onLine;
  let onError;
  let resolveExit;
  const spawn = () => ({
    write(text) {
      const frame = JSON.parse(text);
      if (frame.method === "initialize") onLine(JSON.stringify({ jsonrpc: "2.0", id: frame.id, result: { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] } }));
      if (frame.method === "session/new") onLine(JSON.stringify({ jsonrpc: "2.0", id: frame.id, result: { sessionId: "s1" } }));
      if (frame.method === "session/prompt") {
        queueMicrotask(() => {
          onError(Object.assign(new Error("spawn EIO"), { code: "EIO" }));
          resolveExit({ code: null, signal: null });
        });
      }
    },
    onLine(handler) { onLine = handler; },
    onStderr() {},
    onError(handler) { onError = handler; },
    exited: new Promise((resolve) => { resolveExit = resolve; }),
    async close() { resolveExit?.({ code: 0, signal: null }); },
  });
  const h = boot({ spawn });
  await handshake(h);
  assert.equal((await open(h)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  assert.equal((await h.next((frame) => frame.id === 3)).ok, true);
  const done = await h.next((frame) => frame.type === "runDone" && frame.sendId === 3);
  assert.equal(done.ok, false);
  assert.equal(done.result.threadDisposition, "broken");
});

