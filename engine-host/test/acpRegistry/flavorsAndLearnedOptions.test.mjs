import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { acpAgentHooks } from "../../src/families/acpAgents.mjs";
import {
  COPILOT_CLIENT_CAPABILITIES_META,
  DEVIN_CLIENT_CAPABILITIES_META,
  devinAnswerablePermissionOptions,
  extractAcpSubagentSessionEvent,
  extractCopilotSubagentUpdate,
  extractDevinSubagentUpdate,
  extractOpenCodeElicitationForm,
  isCopilotLostSessionError,
  makeCopilotSubagentRouting,
  makeKimiPromptOutcomeWatch,
  normalizeDevinSessionUpdate,
  normalizeDevinToolCall,
  rewriteDevinSkillMentions,
} from "../../src/families/acpRegistry/flavors.mjs";
import {
  acpRegistryCurrentModelOptions,
  acpRegistryModelsToDiscover,
  makeAcpRegistryLearnedModelOptionsStore,
  withAcpRegistryLearnedModelOptions,
} from "../../src/families/acpRegistry/learnedModelOptions.mjs";

test("copilotAcp: routing, MCP/search tool tagging, lost session detection, subagent extraction", () => {
  assert.ok(COPILOT_CLIENT_CAPABILITIES_META["github.com/copilot"].events.includes("tool.execution_start"));
  assert.equal(
    isCopilotLostSessionError({
      method: "session/prompt",
      code: -32603,
      message: "session event delivery failed: session not found: abc",
    }),
    true,
  );
  assert.equal(isCopilotLostSessionError({ method: "session/prompt", code: -32603, message: "other" }), false);

  const routing = makeCopilotSubagentRouting();
  const events = [];
  routing.handleSessionEvent(
    { sessionId: "s1", type: "subagent.started", agentId: "ag1", data: { toolCallId: "tc1" } },
    {},
  );
  routing.handleSessionEvent(
    { sessionId: "s1", type: "assistant.message_delta", agentId: "ag1", data: { deltaContent: "hello" } },
    {},
  );
  const routedChunk = routing.normalizeSessionUpdate({
    sessionId: "s1",
    update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "hello" } },
  });
  assert.equal(routedChunk.sessionId, "copilot-task:tc1");

  routing.handleSessionEvent(
    {
      sessionId: "s1",
      type: "tool.execution_start",
      data: { toolCallId: "tc-mcp", mcpServerName: "github", mcpToolName: "list_prs" },
    },
    {},
  );
  routing.handleSessionEvent(
    { sessionId: "s1", type: "tool.execution_start", data: { toolCallId: "tc-grep", toolName: "rg" } },
    {},
  );
  const mcpTagged = routing.normalizeSessionUpdate({
    sessionId: "s1",
    update: { sessionUpdate: "tool_call", toolCallId: "tc-mcp", kind: "read", status: "completed" },
  });
  assert.equal(mcpTagged.update._meta.serverId, "github");
  assert.equal(mcpTagged.update._meta.toolName, "list_prs");

  const searchTagged = routing.normalizeSessionUpdate({
    sessionId: "s1",
    update: { sessionUpdate: "tool_call", toolCallId: "tc-grep", kind: "read", status: "completed" },
  });
  assert.equal(searchTagged.update.kind, "search");

  routing.handleSessionEvent(
    { sessionId: "s1", type: "subagent.failed", agentId: "ag1", data: { toolCallId: "tc1", error: "boom" } },
    { finishSubagent: (u) => events.push(u) },
  );
  assert.deepEqual(events[0], {
    sessionId: "s1",
    childSessionId: "copilot-task:tc1",
    status: "failed",
    result: "boom",
  });

  const sub = extractCopilotSubagentUpdate({
    toolCallId: "tc9",
    status: "completed",
    rawInput: { agent_type: "explore", prompt: "find bugs", description: "Explore", mode: "background" },
    rawOutput: { content: "launched" },
  });
  assert.equal(sub.status, "running");
  assert.equal(sub.childSessionId, "copilot-task:tc9");
});

test("devinAcp: session update, tool call, subagent, permission filter, skill rewrite, shellCommands", () => {
  assert.equal(DEVIN_CLIENT_CAPABILITIES_META["cognition.ai/subagentSupport"], true);
  assert.equal(acpAgentHooks("devin").shellCommands, true);
  // Claude must NOT be registered in ACP registry.
  assert.equal(acpAgentHooks("claude"), acpAgentHooks("default"));

  const norm = normalizeDevinSessionUpdate({
    sessionId: "root-s",
    update: {
      sessionUpdate: "agent_message_chunk",
      content: { type: "text", text: "hi" },
      _meta: {
        "cognition.ai/subagent_context": { parentAgentId: "sub-1" },
        "cognition.ai/streamingMessageId": "msg-42",
      },
    },
  });
  assert.equal(norm.sessionId, "sub-1");
  assert.equal(norm.update.messageId, "msg-42");

  const tool = normalizeDevinToolCall({
    toolCallId: "t1",
    title: "Tool",
    _meta: { "cognition.ai/inferenceToolName": "web_search" },
  });
  assert.equal(tool.title, "web_search");

  const sub = extractDevinSubagentUpdate({
    _meta: {
      "cognition.ai/subagent_started": { agentId: "a1", task: "investigate", title: "Worker" },
      "cognition.ai/subagent_completed": { agentId: "a1", success: true, summary: "done" },
    },
  });
  assert.deepEqual(sub, {
    nativeTaskId: "a1",
    childSessionId: "a1",
    prompt: "investigate",
    title: "Worker",
    model: null,
    status: "completed",
    result: "done",
  });

  const filtered = devinAnswerablePermissionOptions({
    options: [
      { optionId: "plan_bypass", kind: "allow_once" },
      { optionId: "allow_once", kind: "allow_once" },
    ],
  });
  assert.deepEqual(filtered, [{ optionId: "allow_once", kind: "allow_once" }]);

  assert.equal(
    rewriteDevinSkillMentions("Use $review for $20k and $unknown.", new Set(["review"])),
    "Use /review for $20k and $unknown.",
  );
});

test("opencodeAcp: qN / qN_custom elicitation form and attachment suffix splitting", () => {
  const form = extractOpenCodeElicitationForm({
    mode: "form",
    requestedSchema: {
      properties: {
        q1: {
          type: "string",
          title: "Pick framework",
          oneOf: [
            { const: "vite", title: "Vite" },
            { const: "next", title: "Next.js" },
          ],
        },
        q1_custom: { type: "string", description: "Type your own answer" },
      },
    },
  });
  assert.ok(form);
  assert.equal(form.questions.length, 1);
  assert.deepEqual(form.respond({ q1: "vite" }), { action: "accept", content: { q1: "vite" } });
  assert.deepEqual(form.respond({ q1: "custom choice" }), {
    action: "accept",
    content: { q1_custom: "custom choice" },
  });
  assert.deepEqual(form.respond({ q1: 'vite\n\nAttached image "shot.png": "/tmp/shot.png"' }), {
    action: "accept",
    content: { q1: "vite", q1_custom: 'Vite\n\nAttached image "shot.png": "/tmp/shot.png"' },
  });
});

test("kimiAcp: wire.jsonl outcome watch detects rate limit and connection errors after end_turn", async () => {
  const home = fs.mkdtempSync(path.join(os.tmpdir(), "orbyn-kimi-watch-"));
  try {
    const wireDir = path.join(home, "sessions", "ws1", "sess-1", "agents", "main");
    fs.mkdirSync(wireDir, { recursive: true });
    const wireFile = path.join(wireDir, "wire.jsonl");
    fs.writeFileSync(
      wireFile,
      `${JSON.stringify({ type: "turn.ended", agentId: "main", reason: "failed", error: { code: "old" } })}\n`,
      "utf8",
    );

    const watch = makeKimiPromptOutcomeWatch({ configuredHome: home, pollIntervalMs: 10, maxPolls: 10 });
    const check = await watch("sess-1");

    // Append new failed turn asynchronously to exercise polling.
    setTimeout(() => {
      fs.appendFileSync(
        wireFile,
        `${JSON.stringify({
          type: "turn.ended",
          agentId: "main",
          reason: "failed",
          error: { code: "provider.rate_limit", message: "Slow down", retryable: true },
        })}\n`,
        "utf8",
      );
    }, 15);

    const outcome = await check({ stopReason: "end_turn" });
    assert.deepEqual(outcome, {
      message: "Slow down",
      code: "provider.rate_limit",
      class: "usage_limit",
      retryable: true,
    });
  } finally {
    fs.rmSync(home, { recursive: true, force: true });
  }
});

test("subagentSessions: extractAcpSubagentSessionEvent handles subagent_update and session_message", () => {
  const stateEvent = extractAcpSubagentSessionEvent({
    sessionId: "parent-1",
    update: {
      sessionUpdate: "subagent_update",
      sessionId: "child-1",
      title: "Research",
      state: { state: "idle", stopReason: "error", error: { message: "failed hard" } },
    },
  });
  assert.deepEqual(stateEvent, {
    type: "state",
    childSessionId: "child-1",
    parentSessionId: "parent-1",
    status: "failed",
    result: "failed hard",
    title: "Research",
  });

  const delegation = extractAcpSubagentSessionEvent({
    sessionId: "child-1",
    update: {
      sessionUpdate: "session_message",
      messageId: "m-1",
      senderSessionId: "parent-1",
      recipientSessionId: "child-1",
      content: [{ type: "text", text: "Check tests" }],
    },
  });
  assert.deepEqual(delegation, {
    type: "delegation",
    childSessionId: "child-1",
    parentSessionId: "parent-1",
    delegationId: "m-1",
    prompt: "Check tests",
  });
});

test("learnedModelOptions: persistence, live vs discovered precedence, and discovery ordering", async () => {
  const cacheDir = fs.mkdtempSync(path.join(os.tmpdir(), "orbyn-learned-opts-"));
  try {
    const settings = { source: "registry", agentId: "copilot", commandPath: "/bin/copilot" };
    const store1 = await makeAcpRegistryLearnedModelOptionsStore({ cacheDir, instanceId: "inst-1", settings });
    await store1.setVersion("1.2.3");
    await store1.learn("m1", [{ id: "effort", type: "select", role: "reasoning", values: ["low", "high"] }], "discovered");
    await store1.learn("m1", [{ id: "effort", type: "select", role: "reasoning", values: ["low", "medium", "high"] }], "live");
    // Discovered must NOT overwrite live.
    await store1.learn("m1", [{ id: "effort", type: "select", role: "reasoning", values: ["low"] }], "discovered");

    // Reload from disk with same binding & version.
    const store2 = await makeAcpRegistryLearnedModelOptionsStore({ cacheDir, instanceId: "inst-1", settings });
    await store2.setVersion("1.2.3");
    const learned = await store2.get();
    assert.deepEqual(learned.get("m1"), [
      { id: "effort", type: "select", role: "reasoning", values: ["low", "medium", "high"] },
    ]);

    const current = acpRegistryCurrentModelOptions({
      currentModelId: "m1",
      configOptions: [{ id: "effort", type: "select" }, { id: "mode", type: "select" }],
      modelOptionIds: ["effort"],
    });
    assert.deepEqual(current, { modelId: "m1", options: [{ id: "effort", type: "select" }] });

    const provider = {
      instanceId: "inst-1",
      models: [
        { slug: "m1", capabilities: {} },
        { slug: "m2", capabilities: {} },
        { slug: "m3", capabilities: {} },
        { slug: "m4", capabilities: {} },
      ],
    };
    const enriched = withAcpRegistryLearnedModelOptions(provider, learned);
    assert.equal(enriched.models[0].capabilities.optionDescriptors[0].id, "effort");

    const toDiscover = acpRegistryModelsToDiscover({
      provider: enriched,
      settings: {
        favorites: [{ provider: "inst-1", model: "m4" }],
        providerModelPreferences: { "inst-1": { hiddenModels: ["m3"], modelOrder: ["m2"] } },
      },
      learned,
    });
    assert.deepEqual(toDiscover, ["m4", "m2"]);
  } finally {
    fs.rmSync(cacheDir, { recursive: true, force: true });
  }
});
