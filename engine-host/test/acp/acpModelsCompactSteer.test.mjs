import assert from "node:assert/strict";
import { test } from "node:test";
import { AGENT, boot, deltas, open, runs, scripted } from "./replayAcp.mjs";
import { handshake, settle } from "../support/harness.mjs";

const WORKSPACE = "/work";

test("models starts and stops a throwaway agent when no session is open", async () => {
  const agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") {
        agent.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] });
      }
      if (frame.method === "session/new") {
        agent.respond(frame.id, {
          sessionId: "catalog-session",
          configOptions: [{ id: "model", name: "Model", category: "model", type: "select", currentValue: "glm", options: [{ value: "glm", name: "GLM" }, { value: "kimi", name: "Kimi" }] }],
        });
      }
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({ id: 2, type: "models", agent: AGENT, cwd: WORKSPACE });
  const catalog = await h.next((frame) => frame.id === 2);
  assert.equal(catalog.ok, true, JSON.stringify(catalog));
  assert.deepEqual(catalog.result.models.map((model) => [model.id, model.isDefault]), [["glm", true], ["kimi", false]]);
  await settle();
  assert.equal(agent.state.closed, 1);
});

test("models includes additive agentVersion, authMethods, and sessionManagement when initialize advertises them", async () => {
  const v1Agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") {
        v1Agent.respond(frame.id, {
          protocolVersion: 1,
          agentInfo: { name: "probe-v1", version: "2.4.0" },
          agentCapabilities: {
            loadSession: true,
            sessionCapabilities: { list: {}, fork: {}, close: {} },
          },
          authMethods: [{ id: "oauth", name: "OAuth" }],
        });
      }
      if (frame.method === "session/new") {
        v1Agent.respond(frame.id, {
          sessionId: "s1",
          models: { currentModelId: "m1", availableModels: [{ modelId: "m1", name: "Model 1" }] },
        });
      }
    },
  });
  const h1 = boot({ spawn: v1Agent.spawn });
  await handshake(h1);
  assert.equal((await open(h1)).ok, true);
  h1.send({ id: 3, type: "models", sessionId: "s" });
  const openCatalog = await h1.next((frame) => frame.id === 3);
  assert.equal(openCatalog.ok, true, JSON.stringify(openCatalog));
  assert.equal(openCatalog.result.agentVersion, "2.4.0");
  assert.deepEqual(openCatalog.result.authMethods, [{ id: "oauth", name: "OAuth" }]);
  assert.deepEqual(openCatalog.result.sessionManagement, {
    loadSession: true,
    list: true,
    resume: false,
    fork: true,
    close: true,
    delete: false,
  });
  assert.deepEqual(openCatalog.result.models.map((model) => [model.id, model.name, model.isDefault]), [["m1", "Model 1", true]]);

  const v2Agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") {
        v2Agent.respond(frame.id, {
          protocolVersion: 2,
          info: { name: "probe-v2", version: "3.0.1" },
          capabilities: { session: { delete: {}, fork: {} } },
          authMethods: [{ methodId: "cli", name: "CLI" }],
        });
      }
      if (frame.method === "session/new") {
        v2Agent.respond(frame.id, {
          sessionId: "s2",
          configOptions: [{ configId: "model", category: "model", type: "select", currentValue: "m2", options: [{ value: "m2", name: "Model 2" }] }],
        });
      }
      if (frame.method === "session/close") v2Agent.respond(frame.id, {});
    },
  });
  const h2 = boot({ spawn: v2Agent.spawn });
  await handshake(h2);
  h2.send({ id: 2, type: "models", agent: AGENT, cwd: WORKSPACE });
  const throwawayCatalog = await h2.next((frame) => frame.id === 2);
  assert.equal(throwawayCatalog.ok, true, JSON.stringify(throwawayCatalog));
  assert.equal(throwawayCatalog.result.agentVersion, "3.0.1");
  assert.deepEqual(throwawayCatalog.result.authMethods, [{ methodId: "cli", id: "cli", name: "CLI" }]);
  assert.deepEqual(throwawayCatalog.result.sessionManagement, {
    loadSession: true,
    list: true,
    resume: true,
    fork: true,
    close: true,
    delete: true,
  });
  assert.deepEqual(throwawayCatalog.result.models.map((model) => [model.id, model.isDefault]), [["m2", true]]);

  const bareAgent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") {
        bareAgent.respond(frame.id, { protocolVersion: 1, agentCapabilities: {} });
      }
      if (frame.method === "session/new") {
        bareAgent.respond(frame.id, { sessionId: "s3", models: { currentModelId: "m3", availableModels: [{ modelId: "m3", name: "M3" }] } });
      }
    },
  });
  const h3 = boot({ spawn: bareAgent.spawn });
  await handshake(h3);
  h3.send({ id: 2, type: "models", agent: AGENT, cwd: WORKSPACE });
  const bareCatalog = await h3.next((frame) => frame.id === 2);
  assert.equal(bareCatalog.ok, true);
  assert.equal("agentVersion" in bareCatalog.result, false);
  assert.equal("authMethods" in bareCatalog.result, false);
  assert.equal("sessionManagement" in bareCatalog.result, false);
});

test("sentinel Default model skips session/set_config_option and modeMap works with session/set_mode", async () => {
  const agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") agent.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] });
      if (frame.method === "session/new") {
        agent.respond(frame.id, {
          sessionId: "s1",
          configOptions: [{ id: "model", category: "model", type: "select", currentValue: "m1", options: [{ value: "m1", name: "M1" }] }],
          modes: { currentModeId: "default", availableModes: [{ id: "default" }, { id: "yolo" }] },
        });
      }
      if (frame.method === "session/set_mode") agent.respond(frame.id, {});
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s",
    cwd: WORKSPACE,
    options: { agent: { command: "antigravity", args: [], env: {}, id: "antigravity" }, model: "Default", mode: "full_access" },
  });
  assert.equal((await h.next((frame) => frame.id === 2)).ok, true);
  assert.deepEqual(
    agent.state.written.filter((frame) => frame.method === "session/set_config_option"),
    [],
  );
  assert.deepEqual(
    agent.state.written.filter((frame) => frame.method === "session/set_mode").map((frame) => frame.params),
    [{ sessionId: "s1", modeId: "yolo" }],
  );
});

test("closeSession ends an open run cancelled, closes the agent and removes the session", async () => {
  let promptId;
  const agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") agent.respond(frame.id, { protocolVersion: 1, agentCapabilities: { loadSession: true, sessionCapabilities: { close: {} } }, authMethods: [] });
      if (frame.method === "session/new") agent.respond(frame.id, { sessionId: "s1" });
      if (frame.method === "session/prompt") promptId = frame.id;
      if (frame.method === "session/cancel") agent.respond(promptId, { stopReason: "cancelled" });
      if (frame.method === "session/close") agent.respond(frame.id, {});
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  assert.equal((await open(h)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((frame) => frame.id === 3);
  h.send({ id: 4, type: "closeSession", sessionId: "s" });
  assert.deepEqual((await h.next((frame) => frame.id === 4)).result, null);
  const done = await h.next((frame) => frame.type === "runDone");
  assert.equal(done.result.reason, "cancelled");
  await settle();
  assert.ok(agent.state.written.some((frame) => frame.method === "session/close"), "session/close was advertised and sent");
  assert.equal(agent.state.closed, 1);
  h.send({ id: 5, type: "send", sessionId: "s", message: "again" });
  assert.equal((await h.next((frame) => frame.id === 5)).error.cause.name, "UnknownSession");
});


test("acp: /compact waits for available_commands_update, rejects when unsupported or attached, and rejects steer during compact", async () => {
  const unsupported = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") {
        api.respond(frame.id, { sessionId: "s-no-compact" });
        setTimeout(() => api.notify("session/update", { sessionId: "s-no-compact", update: { sessionUpdate: "available_commands_update", availableCommands: [{ name: "help", description: "Help" }] } }), 10);
      }
    },
  });
  const hUnsupported = boot({ spawn: unsupported.spawn });
  await handshake(hUnsupported);
  assert.equal((await open(hUnsupported, { options: { commandsWaitMs: 500 } })).ok, true);
  hUnsupported.send({ id: 3, type: "send", sessionId: "s", message: "/compact" });
  const refused = await hUnsupported.next((f) => f.id === 3);
  assert.equal(refused.ok, false);
  assert.equal(refused.error.cause.name, "UnsupportedCompact");
  assert.equal(refused.error.cause.kind, "unsupported");

  // Timeout when agent never sends available_commands_update also refuses cleanly.
  const silent = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "s-silent" });
    },
  });
  const hSilent = boot({ spawn: silent.spawn });
  await handshake(hSilent);
  assert.equal((await open(hSilent, { options: { commandsWaitMs: 25 } })).ok, true);
  hSilent.send({ id: 3, type: "send", sessionId: "s", message: "/compact" });
  const timedOut = await hSilent.next((f) => f.id === 3);
  assert.equal(timedOut.ok, false);
  assert.equal(timedOut.error.cause.name, "UnsupportedCompact");

  // Supported agent: waits for available_commands_update, sends bare /compact prompt, rejects steer, emits fallback completed.
  let promptId;
  const supported = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") {
        api.respond(frame.id, { sessionId: "s-ok" });
        setTimeout(() => api.notify("session/update", { sessionId: "s-ok", update: { sessionUpdate: "available_commands_update", availableCommands: [{ name: "compact", description: "Compact" }] } }), 15);
      }
      if (frame.method === "session/prompt") {
        promptId = frame.id;
        api.notify("session/update", { sessionId: "s-ok", update: { sessionUpdate: "compaction_update", compactionId: "c-1", status: "in_progress" } });
        api.notify("session/update", { sessionId: "s-ok", update: { sessionUpdate: "compaction_summary_chunk", compactionId: "c-1", content: { type: "text", text: "summary" } } });
      }
    },
  });
  const h = boot({ spawn: supported.spawn });
  await handshake(h);
  assert.equal((await open(h, { options: { commandsWaitMs: 500 } })).ok, true);

  h.send({ id: 3, type: "send", sessionId: "s", message: { text: "/compact", attachments: [{ path: "/tmp/a.txt" }] } });
  const badAttach = await h.next((f) => f.id === 3);
  assert.equal(badAttach.ok, false);
  assert.equal(badAttach.error.cause.name, "InvalidAttachment");
  assert.equal(badAttach.error.cause.kind, "invalid_request");

  h.send({ id: 4, type: "send", sessionId: "s", message: "/compact keep marker" });
  const accepted = await h.next((f) => f.id === 4);
  assert.equal(accepted.ok, true, JSON.stringify(accepted));
  const promptFrame = supported.state.written.find((f) => f.method === "session/prompt");
  assert.deepEqual(promptFrame.params.prompt, [{ type: "text", text: "/compact keep marker" }]);

  h.send({ id: 5, type: "steer", sendId: 4, messageId: "m-steer", text: "interrupt" });
  const steered = await h.next((f) => f.id === 5);
  assert.deepEqual(steered.result, { outcome: "rejected", messageId: "m-steer" });

  supported.respond(promptId, { stopReason: "end_turn" });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 4);
  assert.equal(done.ok, true);
  assert.equal(done.result.reason, "completed");
  const updates = deltas(h, 4).map((f) => f.update);
  assert.ok(updates.some((u) => u.sessionUpdate === "compaction_summary_chunk" && u.content?.text === "summary"));
  assert.deepEqual(updates.at(-1), {
    sessionUpdate: "compaction_update",
    compactionId: "c-1",
    status: "completed",
    _meta: { trigger: "manual" },
  });
});

test("acp: /compact avoids duplicate completed update and aborts commands wait on exit", async () => {
  let promptId;
  const agent = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") {
        api.respond(frame.id, { sessionId: "s-dup" });
        api.notify("session/update", { sessionId: "s-dup", update: { sessionUpdate: "available_commands_update", availableCommands: [{ name: "compact", description: "Compact" }] } });
      }
      if (frame.method === "session/prompt") {
        promptId = frame.id;
        api.notify("session/update", { sessionId: "s-dup", update: { sessionUpdate: "compaction_update", compactionId: "c-2", status: "completed" } });
      }
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  assert.equal((await open(h)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s", message: "/compact" });
  await h.next((f) => f.id === 3);
  agent.respond(promptId, { stopReason: "end_turn" });
  await h.next((f) => f.type === "runDone" && f.sendId === 3);
  const completedCount = deltas(h, 3).filter((f) => f.update.sessionUpdate === "compaction_update" && f.update.status === "completed").length;
  assert.equal(completedCount, 1);

  const dying = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "s-die" });
    },
  });
  const hDie = boot({ spawn: dying.spawn });
  await handshake(hDie);
  assert.equal((await open(hDie, { options: { commandsWaitMs: 5_000 } })).ok, true);
  const startedAt = Date.now();
  hDie.send({ id: 3, type: "send", sessionId: "s", message: "/compact" });
  setTimeout(() => dying.exit(1, null), 15);
  const lost = await hDie.next((f) => f.id === 3);
  assert.equal(lost.ok, false);
  assert.equal(lost.error.cause.kind, "session_lost");
  assert.ok(Date.now() - startedAt < 1_000, "commands wait aborted early on process exit");
});

test("acp: steer awaits active prompt settlement before sending replacement session/prompt", async () => {
  let activePromptId = null;
  let overlappingReject = false;
  const promptOrder = [];
  const agent = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "s-steer" });
      if (frame.method === "session/prompt") {
        if (activePromptId !== null) {
          overlappingReject = true;
          api.fail(frame.id, { code: -32603, message: "Internal error: Session already has an active ACP prompt: s-steer" });
          return;
        }
        activePromptId = frame.id;
        promptOrder.push(frame.params.prompt[0]?.text);
        if (promptOrder.length === 2) {
          api.notify("session/update", {
            sessionId: "s-steer",
            update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "steered reply" } },
          });
          activePromptId = null;
          api.respond(frame.id, { stopReason: "end_turn" });
        }
      }
      if (frame.method === "session/cancel" && activePromptId !== null) {
        const toCancel = activePromptId;
        // Simulate asynchronous OpenCode cancellation taking 40ms before settling the active prompt.
        setTimeout(() => {
          activePromptId = null;
          api.respond(toCancel, { stopReason: "cancelled" });
        }, 40);
      }
    },
  });
  const h = boot({ spawn: agent.spawn });
  await handshake(h);
  assert.equal((await open(h)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s", message: "initial prompt" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);

  h.send({ id: 4, type: "steer", sendId: 3, messageId: "m-steer-1", text: "steered prompt" });
  const steered = await h.next((f) => f.id === 4);
  assert.deepEqual(steered.result, { outcome: "accepted", messageId: "m-steer-1" });

  const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.equal(done.ok, true);
  assert.equal(done.result.reason, "completed");
  assert.equal(overlappingReject, false, "replacement session/prompt must wait for prior prompt settlement");
  assert.deepEqual(promptOrder, ["initial prompt", "steered prompt"]);
  assert.equal(runs(h, 3).length, 1);
});

test("acp: steer rejects cleanly when active prompt fails to settle within timeout", async () => {
  let activePromptId = null;
  let promptCount = 0;
  const agent = scripted({
    onRequest(frame, api) {
      if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") api.respond(frame.id, { sessionId: "s-timeout" });
      if (frame.method === "session/prompt") {
        promptCount += 1;
        activePromptId = frame.id;
      }
    },
  });
  const h = boot({ spawn: agent.spawn, steerCancelTimeoutMs: 40 });
  await handshake(h);
  assert.equal((await open(h)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s", message: "slow prompt" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);

  // Agent ignores session/cancel; steer must time out and reject without sending a second prompt.
  h.send({ id: 4, type: "steer", sendId: 3, messageId: "m-timeout", text: "never overlaps" });
  const steered = await h.next((f) => f.id === 4);
  assert.deepEqual(steered.result, { outcome: "rejected", messageId: "m-timeout" });
  assert.equal(promptCount, 1, "must not send overlapping session/prompt after cancel timeout");

  // Restored generation lets the original prompt still finish the run cleanly.
  agent.respond(activePromptId, { stopReason: "end_turn" });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.equal(done.ok, true);
  assert.equal(done.result.reason, "completed");
});

test("acp: refusal preserves provider detail from result or prior update and falls back to actionable message", async () => {
  const scenarios = [
    {
      name: "result-error-detail",
      onPrompt(frame, api) {
        api.respond(frame.id, {
          stopReason: "refusal",
          error: { code: "content_filter", message: "Output blocked by safety policy" },
        });
      },
      expectMatch: /Output blocked by safety policy.*content_filter/,
    },
    {
      name: "prior-update-detail",
      onPrompt(frame, api) {
        api.notify("session/update", {
          sessionId: "s-refusal",
          update: { sessionUpdate: "error", error: { message: "Safety classifier tripped", code: "policy_refusal" } },
        });
        api.respond(frame.id, { stopReason: "refusal" });
      },
      expectMatch: /Safety classifier tripped.*policy_refusal/,
    },
    {
      name: "actionable-fallback",
      onPrompt(frame, api) {
        api.respond(frame.id, { stopReason: "refusal" });
      },
      expectMatch: /content filter or policy refusal.*modifying your prompt or compacting/i,
    },
  ];

  for (const scenario of scenarios) {
    const agent = scripted({
      onRequest(frame, api) {
        if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
        if (frame.method === "session/new") api.respond(frame.id, { sessionId: "s-refusal" });
        if (frame.method === "session/prompt") scenario.onPrompt(frame, api);
      },
    });
    const h = boot({ spawn: agent.spawn });
    await handshake(h);
    assert.equal((await open(h)).ok, true);
    h.send({ id: 3, type: "send", sessionId: "s", message: scenario.name });
    assert.equal((await h.next((f) => f.id === 3)).ok, true);
    const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
    assert.equal(done.ok, false, scenario.name);
    assert.equal(done.result.reason, "refused", scenario.name);
    assert.match(done.error.cause.message, scenario.expectMatch, scenario.name);
  }
});

test("acp: classifies ENOTFOUND, ETIMEDOUT, ECONNREFUSED, and provider.transport as retryable network errors", async () => {
  for (const msg of [
    "Internal error: fetch failed: ECONNREFUSED 127.0.0.1:443",
    "getaddrinfo ENOTFOUND api.openai.com",
    "connect ETIMEDOUT 198.51.100.1:443",
    "provider.transport: upstream socket closed",
  ]) {
    const agent = scripted({
      onRequest(frame, api) {
        if (frame.method === "initialize") api.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
        if (frame.method === "session/new") api.respond(frame.id, { sessionId: "s-net" });
        if (frame.method === "session/prompt") api.fail(frame.id, { code: -32603, message: msg });
      },
    });
    const h = boot({ spawn: agent.spawn });
    await handshake(h);
    assert.equal((await open(h)).ok, true);
    h.send({ id: 3, type: "send", sessionId: "s", message: "hello" });
    assert.equal((await h.next((f) => f.id === 3)).ok, true);
    const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
    assert.equal(done.ok, false, msg);
    assert.equal(done.error.cause.kind, "network", msg);
    assert.deepEqual(done.result.retry, { why: "network" }, msg);
  }
});

test("gemini: stripAmbientEnv removes Google/Gemini keys case-insensitively on win32, exact-case on POSIX, and preserves explicit agent.env", async () => {
  const winAgent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") winAgent.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") winAgent.respond(frame.id, { sessionId: "s-gemini-win" });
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
          google_application_credentials: "C:\\ambient\\creds.json",
          KEEP_ME: "yes",
        },
      },
    },
    options: {
      agent: { command: "gemini", args: ["--acp"], env: { GOOGLE_API_KEY: "explicit-google" }, id: "gemini" },
    },
  });
  assert.equal(openedWin.ok, true);
  assert.deepEqual(winAgent.state.options.env, {
    PATH: "C:\\Windows\\System32",
    KEEP_ME: "yes",
    GOOGLE_API_KEY: "explicit-google",
  });

  const posixAgent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") posixAgent.respond(frame.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      if (frame.method === "session/new") posixAgent.respond(frame.id, { sessionId: "s-gemini-posix" });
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
          GEMINI_API_KEY: "ambient-gemini",
          GOOGLE_APPLICATION_CREDENTIALS: "/ambient/creds.json",
          GEMINI_HOME: "/home/user/.gemini",
        },
      },
    },
    options: {
      agent: { command: "gemini", args: ["--acp"], env: { GEMINI_API_KEY: "explicit-gemini" }, id: "gemini" },
    },
  });
  assert.equal(openedPosix.ok, true);
  assert.deepEqual(posixAgent.state.options.env, {
    PATH: "/usr/bin",
    google_api_key: "ambient-lower",
    GEMINI_HOME: "/home/user/.gemini",
    GEMINI_API_KEY: "explicit-gemini",
  });
});
