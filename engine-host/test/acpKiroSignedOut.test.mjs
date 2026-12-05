import assert from "node:assert/strict";
import { PassThrough } from "node:stream";
import { createInterface } from "node:readline";
import { test } from "node:test";
import { runHost } from "../src/host.mjs";
import { acpFamily } from "../src/families/acp.mjs";

// What a real kiro-cli 3.8.2 answered when launched signed out with a throwaway HOME as
// `kiro-cli acp --agent-engine=v3 --auth-method=cli` (2026-12-05, official macOS build, sha256
// 3092b6d82baceee38db0120b953f96beb62baf957f555072d86a9f45be9c7e31). Only the two answers and
// the stderr line below are real; nothing signed-in was observed. The 3.8.2 shape differs from
// the 2.32 to 2.33 recordings: protocol 1, no `_meta.kiro`, no loadSession, no http or sse MCP,
// and one sign-in method `kiro-login` that only works through `kiro-cli login`.
const REAL_INITIALIZE = {
  protocolVersion: 1,
  agentCapabilities: {
    loadSession: false,
    promptCapabilities: { image: false, audio: false, embeddedContext: false },
    mcpCapabilities: { http: false, sse: false },
    sessionCapabilities: {},
    auth: {},
  },
  authMethods: [
    {
      id: "kiro-login",
      name: "Kiro Login",
      description: "Run 'kiro-cli login' in a terminal, then reconnect to this agent. See https://kiro.dev/docs/cli/authentication/",
    },
  ],
  agentInfo: { name: "Kiro CLI Agent", title: "Kiro CLI Agent", version: "3.8.2" },
};
const REAL_SIGNED_OUT = {
  code: -32000,
  message: "Authentication required. Not logged in. Set the KIRO_API_KEY environment variable or run `kiro-cli login` first. Then reconnect to start the Kiro agent.",
};
const KIRO = { command: "kiro-cli", args: [], env: {}, id: "kiro" };

function signedOutKiro() {
  const state = { written: [], closed: 0, args: undefined };
  let line;
  let exit;
  const reply = (frame) => line(JSON.stringify({ jsonrpc: "2.0", ...frame }));
  const spawn = (options) => {
    state.args = options.args;
    return {
      write(text) {
        const frame = JSON.parse(text);
        state.written.push(frame);
        if (frame.method === "initialize") reply({ id: frame.id, result: REAL_INITIALIZE });
        else reply({ id: frame.id, error: REAL_SIGNED_OUT });
      },
      onLine(handler) {
        line = handler;
      },
      onStderr(handler) {
        queueMicrotask(() => handler("Not logged in. Set the KIRO_API_KEY environment variable or run `kiro-cli login` first.\n"));
      },
      onError() {},
      exited: new Promise((resolve) => (exit = resolve)),
      async close() {
        state.closed++;
        exit({ code: 0, signal: null });
      },
    };
  };
  return { spawn, state };
}

function boot(spawn) {
  const input = new PassThrough();
  const output = new PassThrough();
  const frames = [];
  const waiters = [];
  createInterface({ input: output }).on("line", (text) => {
    frames.push(JSON.parse(text));
    for (const waiter of [...waiters]) waiter();
  });
  runHost({ family: acpFamily({ spawn }), input, output });
  const next = (predicate) =>
    new Promise((resolve) => {
      const check = () => {
        const index = frames.findIndex(predicate);
        if (index < 0) return false;
        resolve(frames.splice(index, 1)[0]);
        waiters.splice(waiters.indexOf(check), 1);
        return true;
      };
      if (!check()) waiters.push(check);
    });
  return { next, send: (frame) => input.write(`${JSON.stringify(frame)}\n`) };
}

async function ready(spawn) {
  const h = boot(spawn);
  await h.next((frame) => frame.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.next((frame) => frame.id === 1);
  return h;
}

test("a signed-out Kiro 3.8.2 launches with the V3 flags and refuses open as auth", async () => {
  const kiro = signedOutKiro();
  const h = await ready(kiro.spawn);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: "/work", options: { agent: KIRO } });
  const refused = await h.next((frame) => frame.id === 2);
  assert.equal(refused.ok, false);
  assert.equal(refused.error.cause.kind, "auth");
  assert.deepEqual(kiro.state.args.slice(-3), ["acp", "--agent-engine=v3", "--auth-method=cli"]);
  assert.deepEqual(kiro.state.written.map((frame) => frame.method), ["initialize", "session/new"]);
});

test("Kiro's one advertised method is tried, its refusal stays an auth error with Kiro's text", async () => {
  const kiro = signedOutKiro();
  const h = await ready(kiro.spawn);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: "/work", options: { agent: KIRO, authMethodId: "kiro-login" } });
  const refused = await h.next((frame) => frame.id === 2);
  assert.equal(refused.error.cause.kind, "auth");
  assert.match(refused.error.cause.message, /kiro-cli login/);
  assert.deepEqual(kiro.state.written.map((frame) => frame.method), ["initialize", "session/new", "authenticate"]);
  assert.deepEqual(kiro.state.written[2].params, { methodId: "kiro-login" });
});

test("a sign-in method Kiro 3.8.2 did not advertise is refused before authenticate", async () => {
  const kiro = signedOutKiro();
  const h = await ready(kiro.spawn);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: "/work", options: { agent: KIRO, authMethodId: "aws-builder-id" } });
  const refused = await h.next((frame) => frame.id === 2);
  assert.equal(refused.error.cause.name, "AcpAuthMethod");
  assert.ok(!kiro.state.written.some((frame) => frame.method === "authenticate"));
});

test("the model list of a signed-out Kiro fails as auth and the process closes", async () => {
  const kiro = signedOutKiro();
  const h = await ready(kiro.spawn);
  h.send({ id: 2, type: "models", agent: KIRO, cwd: "/work" });
  const refused = await h.next((frame) => frame.id === 2);
  assert.equal(refused.error.cause.kind, "auth");
  assert.equal(kiro.state.closed, 1);
});
