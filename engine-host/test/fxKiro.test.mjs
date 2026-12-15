import assert from "node:assert/strict";
import { test } from "node:test";
import { acpFamily } from "../src/families/acp.mjs";
import {
  FX_STEER_PROMPT_META,
  extractFxSubagentUpdate,
  fxSteersWithPrompt,
  fxSubagentOutcome,
  isFxToolCallCancelled,
  projectFxSubagentUpdate,
} from "../src/families/fxHooks.mjs";
import {
  KIRO_CANCEL_HOLD_MS,
  KIRO_CLIENT_CAPABILITIES_META,
  extractKiroSubagentUpdate,
  isKiroPromptActivity,
  normalizeKiroSessionUpdate,
  presentKiroPermission,
  selectKiroPermissionOption,
} from "../src/families/kiroHooks.mjs";
import { bootHost, handshake } from "./support/harness.mjs";

const WORKSPACE = "/work";
const flush = async () => {
  await new Promise((resolve) => setImmediate(resolve));
  await new Promise((resolve) => setImmediate(resolve));
};

function scriptedAgent({
  onInitialize,
  onSessionNew,
  onSetConfigOption,
  onPrompt,
  onCancel,
} = {}) {
  const state = { written: [], requests: [], notifications: [] };
  let line;
  let exit;
  const emit = (frame) => line(JSON.stringify(frame));
  return {
    state,
    notify: (method, params) => emit({ jsonrpc: "2.0", method, params }),
    request: (id, method, params) => emit({ jsonrpc: "2.0", id, method, params }),
    reply: (id, result) => emit({ jsonrpc: "2.0", id, result }),
    replyError: (id, code, message) => emit({ jsonrpc: "2.0", id, error: { code, message } }),
    spawn: () => ({
      write(text) {
        const frame = JSON.parse(text);
        state.written.push(frame);
        const { id, method, params } = frame;
        if (id === undefined && method !== undefined) {
          state.notifications.push(frame);
          if (method === "session/cancel") onCancel?.(params);
          return;
        }
        if (method === undefined) return;
        state.requests.push(frame);
        const reply = (result) => emit({ jsonrpc: "2.0", id, result });
        const replyError = (code, message) => emit({ jsonrpc: "2.0", id, error: { code, message } });
        if (method === "initialize") {
          const out = onInitialize?.(params, { reply, replyError });
          if (out !== undefined) reply(out);
          else if (onInitialize === undefined) {
            reply({ protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] });
          }
        } else if (method === "session/new") {
          reply(onSessionNew?.(params) ?? { sessionId: "s1", configOptions: [] });
        } else if (method === "session/set_config_option") {
          const out = onSetConfigOption?.(params, { reply, replyError });
          if (out !== undefined) reply(out);
          else if (onSetConfigOption === undefined) reply({});
        } else if (method === "session/prompt") {
          const out = onPrompt?.(params, { id, reply, replyError });
          if (out !== undefined) reply(out);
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
        exit({ code: 0, signal: null });
      },
    }),
  };
}

async function openSession(h, agentId, options = {}) {
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s1",
    cwd: WORKSPACE,
    options: {
      agent: { command: agentId, args: [], env: {}, id: agentId },
      ...options,
    },
  });
  return h.next((frame) => frame.id === 2);
}

// ---------------------------------------------------------------------------------------------
// Track 5B: fx hooks unit tests
// ---------------------------------------------------------------------------------------------

test("fx: fxSteersWithPrompt and isFxToolCallCancelled cover text, JSON error, and indeterminate command_result", () => {
  assert.equal(fxSteersWithPrompt({ agentCapabilities: { _meta: { fx: { steering: true } } } }), true);
  assert.equal(fxSteersWithPrompt({ agentCapabilities: { _meta: { fx: { steering: false } } } }), false);
  assert.equal(fxSteersWithPrompt({ agentCapabilities: {} }), false);
  assert.deepEqual(FX_STEER_PROMPT_META, { fx: { steer: true } });

  assert.equal(isFxToolCallCancelled({ sessionUpdate: "tool_call_update", status: "failed", content: [{ content: { text: "Cancelled." } }] }), true);
  assert.equal(isFxToolCallCancelled({ sessionUpdate: "tool_call_update", status: "failed", content: [{ content: { text: "Cancelled" } }] }), true);
  assert.equal(
    isFxToolCallCancelled({ sessionUpdate: "tool_call_update", status: "failed", content: [{ content: { text: JSON.stringify({ error: { details: { error: "Cancelled" } } }) } }] }),
    true,
  );
  assert.equal(
    isFxToolCallCancelled({ sessionUpdate: "tool_call_update", status: "failed", content: [{ content: { text: JSON.stringify({ error: { code: "Cancelled" } }) } }] }),
    true,
  );
  const indeterminate = { exit_code: null, signal: null, timed_out: false, termination_indeterminate: true };
  assert.equal(
    isFxToolCallCancelled({ sessionUpdate: "tool_call_update", status: "failed", command_result: indeterminate, content: [{ content: { text: "partial stdout" } }] }),
    true,
  );
  assert.equal(
    isFxToolCallCancelled({ sessionUpdate: "tool_call_update", status: "failed", command_result: indeterminate, content: [{ content: { text: '{"error":{"message":"clipped error' } }] }),
    false,
  );
});

test("fx: fxSubagentOutcome parses whole JSON and recovers 199-byte clipped JSON with incomplete \\u escape", () => {
  assert.deepEqual(fxSubagentOutcome('{"ok":true,"result":"All checks passed"}'), {
    ok: true,
    result: "All checks passed",
  });
  assert.deepEqual(fxSubagentOutcome('{"ok":false,"result":null}'), { ok: false, result: null });

  const clipped = '{"ok":true,"result":"Found 3 files:\\n- a.ts\\n- b.ts';
  assert.deepEqual(fxSubagentOutcome(clipped), {
    ok: true,
    result: "Found 3 files:\n- a.ts\n- b.ts…",
  });

  const clippedUnicode = '{"ok":false,"result":"Failed at arrow \\u21';
  assert.deepEqual(fxSubagentOutcome(clippedUnicode), {
    ok: false,
    result: "Failed at arrow …",
  });

  assert.equal(fxSubagentOutcome("not json"), undefined);
});

test("fx: extractFxSubagentUpdate & projectFxSubagentUpdate handle wrapped/flat inputs and ok:false -> failed", () => {
  const wrapped = {
    toolCallId: "tc-1",
    title: "subagent",
    status: "completed",
    rawInput: { request: { action: "message", agent: "reviewer", message: "Check diff", model: "gpt-5" } },
    content: [{ type: "content", content: { type: "text", text: '{"ok":false,"result":"Lint failed' } }],
  };
  const extracted = extractFxSubagentUpdate(wrapped);
  assert.deepEqual(extracted, {
    nativeTaskId: "tc-1",
    childSessionId: null,
    action: "message",
    prompt: "Check diff",
    title: "reviewer",
    model: "gpt-5",
    status: "failed",
    result: "Lint failed…",
  });

  const projected = projectFxSubagentUpdate(wrapped, {
    sessionUpdate: "tool_call_update",
    toolCallId: "tc-1",
    status: "completed",
    rawInput: wrapped.rawInput,
    content: wrapped.content,
  });
  assert.equal(projected.kind, "subagent");
  assert.equal(projected.status, "failed");
  assert.equal(projected._meta.agentName, "reviewer");
  assert.equal(projected._meta.model, "gpt-5");
  assert.equal(projected._meta.fxSubagent.status, "failed");
  assert.deepEqual(projected.content, [{ type: "content", content: { type: "text", text: "Lint failed…" } }]);
  assert.equal(projected.rawInput.action, "message");
  assert.equal(projected.rawInput.agent, "reviewer");

  const flat = {
    toolCallId: "tc-2",
    title: "subagent",
    status: "in_progress",
    rawInput: { action: "run", task: "Search tests" },
  };
  assert.equal(extractFxSubagentUpdate(flat)?.status, "running");
  assert.equal(extractFxSubagentUpdate(flat)?.prompt, "Search tests");
});

// ---------------------------------------------------------------------------------------------
// Track 5B: fx live ACP family integration tests
// ---------------------------------------------------------------------------------------------

test("fx: native fx.steer sends session/prompt with _meta.fx.steer without cancel and survives old end_turn", async () => {
  const prompts = [];
  const agent = scriptedAgent({
    onInitialize: () => ({
      protocolVersion: 1,
      agentCapabilities: { loadSession: true, _meta: { fx: { steering: true } } },
      authMethods: [],
    }),
    onPrompt: (params, ctx) => {
      prompts.push({ params, ctx });
    },
  });
  const h = bootHost(acpFamily({ spawn: agent.spawn }));
  const opened = await openSession(h, "fx");
  assert.equal(opened.ok, true);

  h.send({ id: 3, type: "send", sessionId: "s1", message: "first task" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);
  assert.equal(prompts.length, 1);

  h.send({ id: 4, type: "steer", sendId: 3, text: "pivot now", messageId: "m-steer" });
  const steered = await h.next((f) => f.id === 4);
  assert.equal(steered.ok, true);
  assert.deepEqual(steered.result, { outcome: "accepted", messageId: "m-steer" });

  assert.equal(agent.state.notifications.filter((n) => n.method === "session/cancel").length, 0);
  assert.equal(prompts.length, 2);
  assert.deepEqual(prompts[1].params._meta, { fx: { steer: true } });

  // Original prompt completes with end_turn; run stays open until steered prompt finishes.
  prompts[0].ctx.reply({ stopReason: "end_turn" });
  await flush();
  assert.equal(h.all.filter((f) => f.type === "runDone" && f.sendId === 3).length, 0);

  prompts[1].ctx.reply({ stopReason: "end_turn" });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.equal(done.result.reason, "completed");
});

test("fx: native fx.steer falls back to plain session/prompt on -32600", async () => {
  const prompts = [];
  const agent = scriptedAgent({
    onInitialize: () => ({
      protocolVersion: 1,
      agentCapabilities: { loadSession: true, _meta: { fx: { steering: true } } },
      authMethods: [],
    }),
    onPrompt: (params, ctx) => {
      prompts.push({ params, ctx });
      if (params._meta?.fx?.steer === true) {
        ctx.replyError(-32600, "No active turn to steer");
      }
    },
  });
  const h = bootHost(acpFamily({ spawn: agent.spawn }));
  assert.equal((await openSession(h, "fx")).ok, true);

  h.send({ id: 3, type: "send", sessionId: "s1", message: "initial" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);

  h.send({ id: 4, type: "steer", sendId: 3, text: "follow up", messageId: "m-fallback" });
  assert.equal((await h.next((f) => f.id === 4)).result.outcome, "accepted");
  await flush();

  assert.equal(prompts.length, 3);
  assert.deepEqual(prompts[1].params._meta, { fx: { steer: true } });
  assert.equal(prompts[2].params._meta, undefined);

  prompts[2].ctx.reply({ stopReason: "end_turn" });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.equal(done.result.reason, "completed");
});

test("fx: older fx without steering capability uses cancel-and-reprompt steer", async () => {
  const prompts = [];
  const agent = scriptedAgent({
    onInitialize: () => ({ protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] }),
    onPrompt: (params, ctx) => {
      prompts.push({ params, ctx });
    },
    onCancel: () => {
      prompts[0]?.ctx.reply({ stopReason: "cancelled" });
    },
  });
  const h = bootHost(acpFamily({ spawn: agent.spawn }));
  assert.equal((await openSession(h, "fx")).ok, true);

  h.send({ id: 3, type: "send", sessionId: "s1", message: "initial" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);

  h.send({ id: 4, type: "steer", sendId: 3, text: "older steer", messageId: "m-old" });
  const steered = await h.next((f) => f.id === 4);
  assert.deepEqual(steered.result, { outcome: "accepted", messageId: "m-old" });
  assert.equal(agent.state.notifications.filter((n) => n.method === "session/cancel").length, 1);
  assert.equal(prompts.length, 2);
  assert.equal(prompts[1].params._meta, undefined);

  prompts[1].ctx.reply({ stopReason: "end_turn" });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.equal(done.result.reason, "completed");
});

test("fx: setModel rolls back provider and model on failed model write, supports allowUnlistedModel and defaultEffortFallback", async () => {
  let configOptions = [
    { id: "provider", name: "Provider", category: "model", type: "select", currentValue: "anthropic", options: [{ value: "anthropic", name: "Anthropic" }, { value: "openai", name: "OpenAI" }] },
    { id: "model", name: "Model", category: "model", type: "select", currentValue: "claude-sonnet-4", options: [{ value: "claude-sonnet-4", name: "Claude Sonnet 4" }] },
    { id: "effort", name: "Effort", category: "thought_level", type: "select", currentValue: "low", options: [{ value: "auto", name: "Auto" }, { value: "low", name: "Low" }] },
  ];
  const writes = [];
  const agent = scriptedAgent({
    onSessionNew: () => ({ sessionId: "fx-1", configOptions }),
    onSetConfigOption: (params, { reply, replyError }) => {
      writes.push([params.configId, params.value]);
      if (params.configId === "model" && params.value === "bad-model") {
        replyError(-32602, "Unknown model bad-model");
        return undefined;
      }
      if (params.configId === "provider") {
        const nextModel = params.value === "openai"
          ? { currentValue: "gpt-4.1", options: [{ value: "gpt-4.1", name: "GPT-4.1" }] }
          : { currentValue: "claude-haiku-4", options: [{ value: "claude-sonnet-4", name: "Claude Sonnet 4" }] };
        configOptions = configOptions.map((opt) =>
          opt.id === "provider" ? { ...opt, currentValue: params.value } : opt.id === "model" ? { ...opt, ...nextModel } : opt,
        );
      } else {
        configOptions = configOptions.map((opt) => (opt.id === params.configId ? { ...opt, currentValue: params.value } : opt));
      }
      reply({ configOptions });
      return undefined;
    },
  });
  const h = bootHost(acpFamily({ spawn: agent.spawn }));
  // Open succeeds and applies defaultEffortFallback "auto" since "medium" is absent.
  assert.equal((await openSession(h, "fx")).ok, true);
  assert.deepEqual(writes, [["effort", "auto"]]);

  // Attempt failing provider:model switch -> provider + original model rolled back.
  writes.length = 0;
  h.send({ id: 5, type: "send", sessionId: "s1", message: "hi", options: { model: "openai:bad-model" } });
  const failed = await h.next((f) => f.id === 5);
  assert.equal(failed.ok, false);
  assert.deepEqual(writes, [
    ["provider", "openai"],
    ["model", "bad-model"],
    ["provider", "anthropic"],
    ["model", "claude-sonnet-4"],
  ]);
});

// ---------------------------------------------------------------------------------------------
// Track 5C: Kiro hooks unit & live ACP family tests
// ---------------------------------------------------------------------------------------------

test("kiro: initialize advertises clientCapabilities._meta.kiro.hooks (enabled + v2)", async () => {
  const initParams = [];
  const agent = scriptedAgent({
    onInitialize: (params) => {
      initParams.push(params);
      return { protocolVersion: 1, agentCapabilities: { loadSession: true }, authMethods: [] };
    },
  });
  const h = bootHost(acpFamily({ spawn: agent.spawn }));
  assert.equal((await openSession(h, "kiro")).ok, true);
  assert.deepEqual(initParams[0].clientCapabilities._meta, KIRO_CLIENT_CAPABILITIES_META);
  assert.deepEqual(initParams[0].clientCapabilities._meta, { kiro: { hooks: { enabled: true, v2: true } } });
});

test("kiro: subagent normalization preserves agentSubtaskId and sets kind=subagent", async () => {
  const raw = {
    sessionUpdate: "tool_call",
    toolCallId: "k-sub-1",
    title: "invoke_sub_agent",
    status: "in_progress",
    rawInput: { name: "explorer", prompt: "Inspect repo" },
    _meta: { kiro: { kind: "agent-subtask", agentSubtaskId: "subtask-42" } },
  };
  const normalized = normalizeKiroSessionUpdate(raw);
  assert.equal(normalized.kind, "subagent");
  assert.equal(normalized._meta.kiro.agentSubtaskId, "subtask-42");

  const extracted = extractKiroSubagentUpdate(normalized);
  assert.deepEqual(extracted, {
    nativeTaskId: "k-sub-1",
    childSessionId: "subtask-42",
    prompt: "Inspect repo",
    title: "explorer",
    model: null,
    status: "running",
    result: null,
  });

  // Child event with agentSubtaskId but without kind="agent-subtask" stays untouched.
  const childChunk = {
    sessionUpdate: "agent_message_chunk",
    content: { type: "text", text: "child output" },
    _meta: { kiro: { agentSubtaskId: "subtask-42" } },
  };
  assert.deepEqual(normalizeKiroSessionUpdate(childChunk), childChunk);

  // Verify live delta through acpFamily preserves agentSubtaskId and sets kind="subagent".
  const prompts = [];
  const agent = scriptedAgent({
    onPrompt: (params, ctx) => {
      prompts.push({ params, ctx });
    },
  });
  const h = bootHost(acpFamily({ spawn: agent.spawn }));
  assert.equal((await openSession(h, "kiro")).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s1", message: "run subagent" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);

  agent.notify("session/update", { sessionId: "s1", update: raw });
  const delta = await h.next((f) => f.type === "delta" && f.update?.toolCallId === "k-sub-1");
  assert.equal(delta.update.kind, "subagent");
  assert.equal(delta.update._meta.kiro.agentSubtaskId, "subtask-42");

  prompts[0].ctx.reply({ stopReason: "end_turn" });
  await h.next((f) => f.type === "runDone" && f.sendId === 3);
});

test("kiro: early-cancel hold waits for prompt activity or 2s timeout via mock timers", async (t) => {
  assert.equal(isKiroPromptActivity({ sessionUpdate: "session_info_update", _meta: { kiro: { kind: "turn_start" } } }), true);
  assert.equal(isKiroPromptActivity({ sessionUpdate: "session_info_update", _meta: { kiro: { kind: "other" } } }), false);
  assert.equal(isKiroPromptActivity({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: "hi" } }), true);

  // Case 1: turn_start releases hold immediately.
  const prompts1 = [];
  const agent1 = scriptedAgent({
    onPrompt: (params, ctx) => {
      prompts1.push({ params, ctx });
    },
    onCancel: () => prompts1[0]?.ctx.reply({ stopReason: "cancelled" }),
  });
  const h1 = bootHost(acpFamily({ spawn: agent1.spawn }));
  assert.equal((await openSession(h1, "kiro")).ok, true);
  h1.send({ id: 3, type: "send", sessionId: "s1", message: "work" });
  assert.equal((await h1.next((f) => f.id === 3)).ok, true);

  h1.send({ id: 4, type: "cancel", sendId: 3 });
  await flush();
  assert.equal(agent1.state.notifications.filter((n) => n.method === "session/cancel").length, 0);

  agent1.notify("session/update", {
    sessionId: "s1",
    update: { sessionUpdate: "session_info_update", _meta: { kiro: { kind: "turn_start" } } },
  });
  const cancelled1 = await h1.next((f) => f.id === 4);
  assert.deepEqual(cancelled1.result, { cancelled: true });
  assert.equal(agent1.state.notifications.filter((n) => n.method === "session/cancel").length, 1);

  // Case 2: no activity -> mock timer advances 2000ms and releases session/cancel.
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const prompts2 = [];
  const agent2 = scriptedAgent({
    onPrompt: (params, ctx) => {
      prompts2.push({ params, ctx });
    },
    onCancel: () => prompts2[0]?.ctx.reply({ stopReason: "cancelled" }),
  });
  const h2 = bootHost(acpFamily({ spawn: agent2.spawn }));
  assert.equal((await openSession(h2, "kiro")).ok, true);
  h2.send({ id: 3, type: "send", sessionId: "s1", message: "slow start" });
  assert.equal((await h2.next((f) => f.id === 3)).ok, true);

  h2.send({ id: 4, type: "cancel", sendId: 3 });
  await flush();
  assert.equal(agent2.state.notifications.filter((n) => n.method === "session/cancel").length, 0);

  t.mock.timers.tick(KIRO_CANCEL_HOLD_MS - 1);
  await flush();
  assert.equal(agent2.state.notifications.filter((n) => n.method === "session/cancel").length, 0);

  t.mock.timers.tick(1);
  const cancelled2 = await h2.next((f) => f.id === 4);
  assert.deepEqual(cancelled2.result, { cancelled: true });
  assert.equal(agent2.state.notifications.filter((n) => n.method === "session/cancel").length, 1);
  t.mock.timers.reset();
});

test("kiro: permission presentation handles turn_approval and consent.resource, and guard never selects allow_always", async () => {
  const turnApproval = presentKiroPermission(
    {
      _meta: {
        kiro: {
          type: "turn_approval",
          files: ["file:///work/a.ts", "/work/a.ts", { path: "/work/b.ts" }],
        },
      },
    },
    { toolCallId: "t1", title: "Review changes", kind: "other" },
  );
  assert.equal(turnApproval.requestKind, "file-change");
  assert.deepEqual(turnApproval.files, ["/work/a.ts", "/work/b.ts"]);
  assert.deepEqual(turnApproval.toolCall.locations, [{ path: "/work/a.ts" }, { path: "/work/b.ts" }]);
  assert.equal(turnApproval.toolCall.kind, "edit");

  const fsWrite = presentKiroPermission(
    { _meta: { kiro: { consent: { capability: "fs_write", resource: "/work/out.txt" } } } },
    { toolCallId: "t2", kind: "other" },
  );
  assert.equal(fsWrite.requestKind, "file-change");
  assert.equal(fsWrite.toolCall.kind, "edit");
  assert.equal(fsWrite.prompt, "/work/out.txt");

  const fsRead = presentKiroPermission(
    { _meta: { kiro: { consent: { capability: "fs_read", resource: "/etc/hosts" } } } },
    { toolCallId: "t3", kind: "other" },
  );
  assert.equal(fsRead.requestKind, "file-read");
  assert.equal(fsRead.toolCall.kind, "read");
  assert.equal(fsRead.prompt, "Read /etc/hosts");

  // Strict allow_once-only guard unit check.
  const alwaysOnly = [
    { kind: "allow_always", optionId: "opt-always" },
    { kind: "reject_once", optionId: "opt-deny" },
  ];
  assert.equal(selectKiroPermissionOption(alwaysOnly, "allow"), undefined);
  assert.equal(selectKiroPermissionOption(alwaysOnly, "deny")?.optionId, "opt-deny");

  // Live Kiro permission flow: allow_always-only fails closed to cancelled.
  const prompts = [];
  const agent = scriptedAgent({
    onPrompt: (params, ctx) => {
      prompts.push({ params, ctx });
    },
  });
  const h = bootHost(acpFamily({ spawn: agent.spawn }));
  assert.equal((await openSession(h, "kiro")).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s1", message: "edit file" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);

  agent.request(99, "session/request_permission", {
    sessionId: "s1",
    toolCall: { toolCallId: "p1", title: "Review changes", kind: "other" },
    _meta: { kiro: { type: "turn_approval", files: ["/work/a.ts"] } },
    options: alwaysOnly,
  });
  const perm = await h.next((f) => f.type === "permission");
  assert.equal(perm.input.requestKind, "file-change");
  assert.equal(perm.input.toolCall.kind, "edit");

  h.send({ id: 4, type: "respond", requestId: perm.requestId, decision: { behavior: "allow" } });
  assert.equal((await h.next((f) => f.id === 4)).ok, true);
  const reply = agent.state.written.find((f) => f.id === 99);
  assert.deepEqual(reply.result, { outcome: { outcome: "cancelled" } });

  prompts[0].ctx.reply({ stopReason: "end_turn" });
  await h.next((f) => f.type === "runDone" && f.sendId === 3);
});
