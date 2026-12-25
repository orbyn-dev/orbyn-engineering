import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";
import { test } from "node:test";
import { AGENT, scripted } from "../acp/replayAcp.mjs";
import { acpFamily } from "../../src/families/acp.mjs";
import { codexFamily } from "../../src/families/codex.mjs";
import { museFamily } from "../../src/families/muse.mjs";
import { opencodeFamily } from "../../src/families/opencode.mjs";
import { AsyncQueue } from "../../src/asyncQueue.mjs";
import { bootHost, handshake } from "../support/harness.mjs";

test("opencode models: separates serverPassword/options keys and rejects dead sessions with OpenCodeServerLost", async () => {
  let modelLists = 0;
  const server = {
    server: { info: async () => ({ version: "2.3.1" }) },
    session: { create: async () => ({ id: "ses-1" }) },
    model: {
      list: async () => (++modelLists, { data: [{ id: "m1", providerID: "p", name: "M1", capabilities: {}, variants: [], limit: {} }] }),
      default: async () => ({ data: { id: "m1", providerID: "p" } }),
    },
    event: { subscribe: () => { const q = new AsyncQueue(); q.push({ type: "server.connected", data: {} }); return q; } },
  };
  let rejectStop;
  const h = bootHost(opencodeFamily({
    loadSdk: async () => ({ OpenCode: { make: () => server } }),
    launch: async () => ({ url: "http://127.0.0.1:4112", exited: new Promise((r) => (rejectStop = r)), stop() {} }),
    fetchImpl: async (_url, init) => {
      const auth = init?.headers?.Authorization;
      if (auth === `Basic ${Buffer.from("opencode:good-pass").toString("base64")}`) {
        return { ok: true, status: 200, headers: new Headers({ "content-type": "application/json" }), text: async () => JSON.stringify({ version: "2.3.1", pid: 1 }) };
      }
      return { ok: false, status: 401, headers: new Headers(), text: async () => "unauthorized" };
    },
  }));
  await handshake(h);
  const good = await h.call("models", { serverUrl: "http://127.0.0.1:9999", serverPassword: "good-pass", cwd: "/w" });
  assert.equal(good.response.ok, true);
  assert.equal((await h.call("models", { serverUrl: "http://127.0.0.1:9999", serverPassword: "good-pass", cwd: "/w" })).response.ok, true);
  assert.equal(modelLists, 1, "matching external serverPassword hits cache");
  const bad = await h.call("models", { serverUrl: "http://127.0.0.1:9999", serverPassword: "wrong-pass", cwd: "/w" });
  assert.equal(bad.response.ok, false);
  assert.equal(bad.response.error.cause.kind, "auth");
  const badEnv = await h.call("models", { serverUrl: "http://127.0.0.1:9999", serverPassword: "good-pass", cwd: "/w", options: { env: { BAD: 123 } } });
  assert.equal(badEnv.response.error.cause.name, "InvalidEnv");
  const badConfinement = await h.call("models", { serverUrl: "http://127.0.0.1:9999", serverPassword: "good-pass", cwd: "/w", confinement: { argvPrefix: ["sandbox"] } });
  assert.equal(badConfinement.response.error.cause.name, "UnsupportedServer");

  assert.equal((await h.call("open", { operation: "create", sessionId: "s", cwd: "/w", options: {} })).response.ok, true);
  rejectStop();
  await new Promise((r) => setImmediate(r));
  const dead = await h.call("models", { sessionId: "s", cwd: "/w" });
  assert.equal(dead.response.ok, false);
  assert.equal(dead.response.error.cause.name, "OpenCodeServerLost");
  await h.call("close");
});

test("acp models: spawnSession throw does not wedge subsequent requests, and close clears cache", async () => {
  const agent = scripted({
    onRequest(frame) {
      if (frame.method === "initialize") agent.respond(frame.id, { protocolVersion: 1, agentCapabilities: {} });
      if (frame.method === "session/new") agent.respond(frame.id, { sessionId: "s-1", models: { currentModelId: "m1", availableModels: [{ modelId: "m1", name: "M1" }] } });
    },
  });
  const h = bootHost(acpFamily({ spawn: agent.spawn }));
  await handshake(h);
  const bad = await h.call("models", { agent: AGENT, cwd: "/w", confinement: { argvPrefix: [] } });
  assert.equal(bad.response.ok, false);
  assert.equal((await h.call("models", { agent: AGENT, cwd: "/w", confinement: { argvPrefix: [] } })).response.ok, false);
  const ok1 = await h.call("models", { agent: AGENT, cwd: "/w" });
  const ok2 = await h.call("models", { agent: AGENT, cwd: "/w" });
  assert.equal(ok1.response.ok, true);
  assert.equal(ok2.response.ok, true);
  assert.equal(agent.state.spawned, 1, "valid request succeeds after invalid confinement and caches");
  await h.call("close");
});

test("codex usage: skips pre-init process, survives concurrent closeSession, and caches success only", async () => {
  let spawns = 0, releaseInit, releaseThread, failLimits = true, limitsGate, releaseLimits, limitsCalled;
  const initGate = new Promise((r) => (releaseInit = r));
  const threadGate = new Promise((r) => (releaseThread = r));
  const children = [];
  const spawn = () => {
    const idx = spawns++;
    const child = Object.assign(new EventEmitter(), {
      killed: false,
      stdin: { write(line) {
        const msg = JSON.parse(line);
        if (msg.id === undefined) return;
        const reply = (res) => queueMicrotask(() => child.stdout.push(`${JSON.stringify({ id: msg.id, ...res })}\n`));
        if (msg.method === "initialize") return (idx === 0 ? initGate : Promise.resolve()).then(() => reply({ result: { userAgent: "codex/1" } }));
        if (msg.method === "thread/start") return threadGate.then(() => reply({ result: { thread: { id: "thr-1" } } }));
        if (msg.method === "account/read") return reply({ result: { account: { type: "chatgpt" } } });
        if (msg.method === "model/list") return reply({ result: { data: [{ model: "gpt-6", displayName: "GPT-6", isDefault: true }], nextCursor: null } });
        if (msg.method === "account/rateLimits/read") {
          if (failLimits) return reply({ error: { code: -32001, message: "overloaded" } });
          limitsCalled?.();
          return limitsGate.then(() => reply({ result: { rateLimits: { planType: "plus", primary: { usedPercent: 10, resetsAt: 1_800_000_000 } } } }));
        }
      }, end() {} },
      stdout: new PassThrough(), stderr: new PassThrough(), kill() { child.killed = true; child.emit("exit", 0, null); },
    });
    children.push(child);
    return child;
  };
  const h = bootHost(codexFamily({ spawn }));
  await handshake(h);
  const opening = h.call("open", { operation: "create", sessionId: "s", cwd: "/w", options: { model: "gpt-6" } });
  await new Promise((r) => setImmediate(r));
  const preInitUsage = h.call("usage");
  await new Promise((r) => setImmediate(r));
  assert.equal(spawns, 2, "pre-init pooled process is skipped in favor of throwaway");
  assert.equal((await preInitUsage).response.result.limits.unavailable, "probeFailed");
  releaseInit();
  await new Promise((r) => setImmediate(r));
  const midOpenUsage = await h.call("usage");
  assert.equal(midOpenUsage.response.result.limits.unavailable, "probeFailed");
  assert.equal(children[0].killed, false, "usage during thread/start does not kill open process");
  releaseThread();
  assert.equal((await opening).response.ok, true);

  failLimits = false;
  limitsGate = new Promise((r) => (releaseLimits = r));
  const seenCall = new Promise((r) => (limitsCalled = r));
  const inflightUsage = h.call("usage");
  await seenCall;
  assert.equal((await h.call("closeSession", { sessionId: "s" })).response.ok, true);
  assert.equal(children[0].killed, false, "pooled process stays open while usage is in flight");
  releaseLimits();
  assert.equal((await inflightUsage).response.result.limits.windows[0].usedPercent, 10);
  assert.equal(children[0].killed, true, "pooled process closes once in-flight usage finishes");
  await h.call("close");
});

test("muse models: enforces cwd match and falls back to throwaway if reused session breaks mid-call", async () => {
  let spawns = 0, failFirstSessionModels = true;
  const spawn = () => {
    const idx = ++spawns;
    let onClosed;
    return {
      async initialize() {
        return {
          connection: {
            onNotification() {}, onProtocolError() {}, onServerRequest() {},
            closed: new Promise((r) => (onClosed = r)), mintCommandId: () => `cmd-${idx}`,
            request: async () => {
              if (idx === 1 && failFirstSessionModels) {
                failFirstSessionModels = false;
                onClosed();
                throw new Error("closed mid-list");
              }
              return { providerId: "meta", models: [{ modelId: `muse-${idx}`, providerId: "meta", variants: [] }] };
            },
            command: async () => ({ session: { sessionId: `cmd-${idx}` } }),
          },
          initializeResult: { schema: { version: 1 } }, exited: new Promise(() => {}), async close() {},
        };
      },
      async close() {},
    };
  };
  const h = bootHost(museFamily({ loadSdk: async () => ({ spawnMspConnection: spawn }) }));
  await handshake(h);
  assert.equal((await h.call("open", { operation: "create", sessionId: "s", cwd: "/w1", options: { model: "muse-1" } })).response.ok, true);
  const diffCwd = await h.call("models", { cwd: "/w2" });
  assert.equal(diffCwd.response.result.models[0].id, "muse-2");
  assert.equal(spawns, 2, "mismatched cwd does not reuse session");

  const fallback = await h.call("models", { cwd: "/w1" });
  assert.equal(fallback.response.result.models[0].id, "muse-3", "broken reused session falls back to throwaway");
  assert.equal(spawns, 3);
  await h.call("close");
});
