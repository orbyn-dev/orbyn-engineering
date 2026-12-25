import assert from "node:assert/strict";
import { test } from "node:test";
import { AsyncQueue } from "../../src/asyncQueue.mjs";
import { opencodeFamily, runOneShot } from "../../src/families/opencode.mjs";
import { bootHost, handshake, settle } from "../support/harness.mjs";

// ---- 4. MCP registration + disabledSkills + skill.list / command.list / skill.updated ----

test("MCP registration (local & remote), permission isolation, disabledSkills, and cleanup ignoring not-found", async () => {
  const events = new AsyncQueue();
  events.push({ type: "server.connected", data: {} });
  const calls = { mcpAdd: [], mcpRemove: [], sessionCreate: [] };
  const client = {
    server: { info: async () => ({ version: "2.3.1" }) },
    mcp: {
      add: async (input) => {
        calls.mcpAdd.push(input);
      },
      remove: async (input) => {
        calls.mcpRemove.push(input);
        if (input.server.endsWith("docs")) {
          throw Object.assign(new Error("MCP server not found"), { name: "McpServerNotFoundError", status: 404 });
        }
      },
    },
    session: {
      create: async (input) => {
        calls.sessionCreate.push(input);
        return { id: "ses_mcp" };
      },
    },
    event: { subscribe: () => events },
  };
  const h = bootHost(
    opencodeFamily({
      loadSdk: async () => ({ OpenCode: { make: () => client } }),
      launch: async () => ({ url: "http://127.0.0.1:4222", exited: new Promise(() => {}), stop() {} }),
    }),
  );
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "sess_1",
    cwd: "/repo/",
    options: {
      mcpServers: [
        { name: "docs", transport: { type: "stdio", command: "npx", args: ["-y", "docs-mcp"], env: { API_KEY: "k" } } },
        { name: "remote_api", type: "remote", url: "https://mcp.example.com", headers: { Authorization: "Bearer tok" } },
      ],
      disabledSkills: ["dangerous-skill", "legacy-skill"],
    },
  });
  const res = await h.next((f) => f.id === 2);
  assert.equal(res.ok, true, JSON.stringify(res));

  assert.equal(calls.mcpAdd.length, 2);
  assert.deepEqual(calls.mcpAdd[0], {
    server: "orbyn-sess_1-docs",
    location: { directory: "/repo" },
    config: { type: "local", command: ["npx", "-y", "docs-mcp"], environment: { API_KEY: "k" } },
  });
  assert.deepEqual(calls.mcpAdd[1], {
    server: "orbyn-sess_1-remote_api",
    location: { directory: "/repo" },
    config: { type: "remote", url: "https://mcp.example.com", headers: { Authorization: "Bearer tok" } },
  });

  const perms = calls.sessionCreate[0].permissions;
  const denyOthersIdx = perms.findIndex((r) => r.action === "orbyn-*" && r.effect === "deny");
  const allowDocsIdx = perms.findIndex((r) => r.action === "orbyn-sess_1-docs_*" && r.effect === "allow");
  const allowRemoteIdx = perms.findIndex((r) => r.action === "orbyn-sess_1-remote_api_*" && r.effect === "allow");
  const denySkill1Idx = perms.findIndex((r) => r.action === "skill" && r.resource === "dangerous-skill" && r.effect === "deny");
  const denySkill2Idx = perms.findIndex((r) => r.action === "skill" && r.resource === "legacy-skill" && r.effect === "deny");
  assert.ok(denyOthersIdx > 0, "orbyn-* deny rule present after base rules");
  assert.ok(allowDocsIdx > denyOthersIdx && allowRemoteIdx > allowDocsIdx, "MCP allow rules sorted by length after deny");
  assert.ok(denySkill1Idx > allowRemoteIdx && denySkill2Idx > denySkill1Idx, "disabledSkills deny rules appended after allow rules");

  // closeSession removes both MCP servers and ignores McpServerNotFoundError.
  h.send({ id: 3, type: "closeSession", sessionId: "sess_1" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);
  await settle();
  assert.equal(calls.mcpRemove.length, 2);
  assert.deepEqual(
    calls.mcpRemove.map((c) => c.server).sort(),
    ["orbyn-sess_1-docs", "orbyn-sess_1-remote_api"],
  );
  assert.equal(h.all.some((f) => f.type === "log" && f.event.type === "mcpRemoveFailed"), false, "not-found is ignored silently");
});

test("skills & commands handlers strip trailing slash and SSE skill.updated emits live skills.updated", async () => {
  const events = new AsyncQueue();
  events.push({ type: "server.connected", data: {} });
  const calls = { skillList: [], commandList: [] };
  const client = {
    server: { info: async () => ({ version: "2.3.1" }) },
    session: { create: async () => ({ id: "ses_sk" }) },
    skill: {
      list: async (input) => {
        calls.skillList.push(input);
        return { data: [{ id: "review", name: "review" }] };
      },
    },
    command: {
      list: async (input) => {
        calls.commandList.push(input);
        return { data: [{ name: "compact", description: "Compact conversation" }] };
      },
    },
    event: { subscribe: () => events },
  };
  const h = bootHost(
    opencodeFamily({
      loadSdk: async () => ({ OpenCode: { make: () => client } }),
      launch: async () => ({ url: "http://127.0.0.1:4223", exited: new Promise(() => {}), stop() {} }),
    }),
  );
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: "/work", options: {} });
  await h.next((f) => f.id === 2);

  h.send({ id: 3, type: "skills", cwd: "/work///" });
  const skillsRes = await h.next((f) => f.id === 3);
  assert.equal(skillsRes.ok, true);
  assert.deepEqual(skillsRes.result, [{ id: "review", name: "review" }]);
  assert.deepEqual(calls.skillList, [{ location: { directory: "/work" } }]);

  h.send({ id: 4, type: "commands", cwd: "/work/" });
  const cmdRes = await h.next((f) => f.id === 4);
  assert.equal(cmdRes.ok, true);
  assert.deepEqual(cmdRes.result, [{ name: "compact", description: "Compact conversation" }]);
  assert.deepEqual(calls.commandList, [{ location: { directory: "/work" } }]);

  events.push({ type: "skill.updated", data: { location: { directory: "/work" }, skills: ["review", "deploy"] } });
  const updated = await h.next((f) => f.type === "skills.updated");
  assert.deepEqual(updated.location, { directory: "/work" });
  assert.deepEqual(updated.data.skills, ["review", "deploy"]);
});

// ---- 5. oneShot / writeText ----

test("oneShot: subscribes before session.create, auto-rejects permissions, joins keyed text chunks, and always removes session", async () => {
  const events = new AsyncQueue();
  events.push({ type: "server.connected", data: {} });
  const order = [];
  const replies = [];
  const removed = [];
  const createdInputs = [];
  const client = {
    server: { info: async () => ({ version: "2.3.1" }) },
    session: {
      create: async (input) => {
        order.push("session.create");
        createdInputs.push(input);
        return { id: "ses_tmp" };
      },
      prompt: async ({ sessionID }) => {
        order.push("session.prompt");
        queueMicrotask(() => {
          events.push({ type: "permission.asked", data: { id: "perm_1", sessionID, action: "shell" } });
          events.push({ type: "session.text.ended", data: { sessionID, assistantMessageID: "a1", ordinal: 0, text: "  first draft" } });
          events.push({ type: "session.text.ended", data: { sessionID, assistantMessageID: "a1", ordinal: 0, text: "  Hello world" } });
          events.push({ type: "session.text.ended", data: { sessionID, assistantMessageID: "a1", ordinal: 1, text: "Second line  " } });
          events.push({ type: "session.execution.succeeded", data: { sessionID } });
        });
        return { id: "m1" };
      },
      remove: async ({ sessionID }) => {
        order.push("session.remove");
        removed.push(sessionID);
      },
      interrupt: async () => ({ interrupted: true }),
    },
    permission: {
      reply: async (input) => {
        replies.push(input);
      },
    },
    event: {
      subscribe: () => {
        order.push("event.subscribe");
        return events;
      },
    },
  };

  const h = bootHost(
    opencodeFamily({
      loadSdk: async () => ({ OpenCode: { make: () => client } }),
      launch: async () => ({ url: "http://127.0.0.1:4224", exited: new Promise(() => {}), stop() {} }),
    }),
  );
  await handshake(h);
  h.send({ id: 2, type: "oneShot", cwd: "/work", prompt: "Write a greeting", model: { providerID: "opencode", id: "big-pickle" } });
  const res = await h.next((f) => f.id === 2);
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, { text: "Hello world\nSecond line" });
  assert.deepEqual(createdInputs[0].permissions, [{ action: "*", resource: "*", effect: "ask" }]);
  assert.equal(order.indexOf("event.subscribe") < order.indexOf("session.create"), true, "subscribed before session.create");
  assert.deepEqual(replies, [{ sessionID: "ses_tmp", requestID: "perm_1", decision: "reject", message: "Tools are not available while generating text." }]);
  assert.deepEqual(removed, ["ses_tmp"]);
});

test("runOneShot: fails on execution.failed, interrupted, and timeout while always removing the temporary session", async () => {
  for (const [label, terminalEvent, expectedKind] of [
    ["failed", { type: "session.execution.failed", data: { sessionID: "ses_err", error: { message: "rate limited", status: 429 } } }, "rate_limit"],
    ["interrupted", { type: "session.execution.interrupted", data: { sessionID: "ses_err" } }, "engine"],
  ]) {
    const events = new AsyncQueue();
    const removed = [];
    const client = {
      session: {
        create: async () => ({ id: "ses_err" }),
        prompt: async () => {
          queueMicrotask(() => events.push(terminalEvent));
          return { id: "m1" };
        },
        remove: async ({ sessionID }) => removed.push(sessionID),
      },
      permission: { reply: async () => {} },
      event: { subscribe: () => events },
    };
    await assert.rejects(
      runOneShot({ client, cwd: "/work", prompt: "hi" }),
      (err) => err.kind === expectedKind,
      `expected ${expectedKind} for ${label}`,
    );
    assert.deepEqual(removed, ["ses_err"], `session removed on ${label}`);
  }

  // Timeout interrupts and removes the session.
  const events = new AsyncQueue();
  const removed = [];
  const interrupted = [];
  const client = {
    session: {
      create: async () => ({ id: "ses_to" }),
      prompt: async () => ({ id: "m1" }),
      interrupt: async ({ sessionID }) => interrupted.push(sessionID),
      remove: async ({ sessionID }) => removed.push(sessionID),
    },
    permission: { reply: async () => {} },
    event: { subscribe: () => events },
  };
  await assert.rejects(
    runOneShot({ client, cwd: "/work", prompt: "slow", timeoutMs: 25 }),
    (err) => err.kind === "network" && err.name === "OpenCodeTimeout",
  );
  assert.deepEqual(interrupted, ["ses_to"]);
  assert.deepEqual(removed, ["ses_to"]);
});

test("runOneShot: early SSE rejection before session.create does not trigger unhandledRejection", async () => {
  const unhandled = [];
  const onUnhandled = (reason) => unhandled.push(reason);
  process.on("unhandledRejection", onUnhandled);
  try {
    // Case 1: SSE stream ends immediately while session.create is still pending across a turn.
    const removed = [];
    const clientEndEarly = {
      session: {
        create: async () => {
          await new Promise((resolve) => setImmediate(resolve));
          return { id: "ses_early_end" };
        },
        prompt: async () => ({ id: "m1" }),
        remove: async ({ sessionID }) => removed.push(sessionID),
      },
      permission: { reply: async () => {} },
      event: {
        subscribe: () => ({
          async *[Symbol.asyncIterator]() {
            // Stream ends immediately before session.create finishes.
          },
        }),
      },
    };
    await assert.rejects(
      runOneShot({ client: clientEndEarly, cwd: "/work", prompt: "hi" }),
      (err) => err.kind === "network" && err.name === "OpenCodeServerLost",
    );
    await new Promise((resolve) => setImmediate(resolve));
    assert.deepEqual(removed, ["ses_early_end"]);

    // Case 2: SSE stream throws before session.create itself rejects (outcome is never awaited).
    const clientBothFail = {
      session: {
        create: async () => {
          await new Promise((resolve) => setImmediate(resolve));
          throw new Error("create failed");
        },
        prompt: async () => ({ id: "m1" }),
        remove: async () => {},
      },
      permission: { reply: async () => {} },
      event: {
        subscribe: () => ({
          async *[Symbol.asyncIterator]() {
            throw new Error("sse boom");
          },
        }),
      },
    };
    await assert.rejects(
      runOneShot({ client: clientBothFail, cwd: "/work", prompt: "hi" }),
      /create failed/,
    );
    await new Promise((resolve) => setImmediate(resolve));
    assert.equal(unhandled.length, 0, `unexpected unhandledRejection(s): ${unhandled.map(String).join(", ")}`);
  } finally {
    process.off("unhandledRejection", onUnhandled);
  }
});

test("open registers options.mcpUrl as a remote MCP server and exposes supportsDisableBackgroundCompaction", async () => {
  const events = new AsyncQueue();
  events.push({ type: "server.connected", data: {} });
  const mcpAdd = [];
  const client = {
    server: { info: async () => ({ version: "2.3.1" }) },
    mcp: { add: async (input) => mcpAdd.push(input), remove: async () => {} },
    session: { create: async () => ({ id: "ses_url" }) },
    event: { subscribe: () => events },
  };
  const h = bootHost(
    opencodeFamily({
      loadSdk: async () => ({ OpenCode: { make: () => client } }),
      launch: async () => ({ url: "http://127.0.0.1:4229", exited: new Promise(() => {}), stop() {} }),
    }),
  );
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "sess_url",
    cwd: "/repo",
    options: { mcpUrl: "http://127.0.0.1:9191/mcp" },
  });
  const res = await h.next((f) => f.id === 2);
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.equal(res.result.supportsDisableBackgroundCompaction, true);
  assert.deepEqual(mcpAdd, [
    {
      server: "orbyn-sess_url-orbyn",
      location: { directory: "/repo" },
      config: { type: "remote", url: "http://127.0.0.1:9191/mcp" },
    },
  ]);
  h.close();
  await settle();
});
