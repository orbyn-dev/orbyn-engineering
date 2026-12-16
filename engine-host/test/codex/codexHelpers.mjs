import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";
import { fileURLToPath } from "node:url";
import { codexFamily } from "../../src/families/codex.mjs";
import { replayCodex } from "./replayCodex.mjs";
import { bootHost, handshake } from "../support/harness.mjs";

export const fixture = (name) => fileURLToPath(new URL(`../fixtures/codex/${name}.ndjson`, import.meta.url));

export const boot = ({ spawn, ...familyOptions }) => bootHost(codexFamily({ spawn, ...familyOptions }));
export const runs = (h, sendId) => h.all.filter((frame) => frame.type === "runDone" && frame.sendId === sendId);

export async function open(h, { options = {}, ...extra } = {}, id = 2, sessionId = "s") {
  h.send({ id, type: "open", operation: "create", sessionId, cwd: "/work", options, ...extra });
  const response = await h.next((frame) => frame.id === id);
  assert.equal(response.ok, true, JSON.stringify(response));
  return response;
}

export async function ready(name, familyOptions = {}) {
  const replay = replayCodex(fixture(name));
  const h = boot({ spawn: replay.spawn, ...familyOptions });
  await handshake(h);
  const opened = await open(h, { options: { model: replay.model() } });
  return { replay, h, opened };
}

export async function send(h, replay, index, id = 3) {
  h.send({ id, type: "send", sessionId: "s", message: replay.promptTexts()[index] });
  const accepted = await h.next((frame) => frame.id === id);
  assert.equal(accepted.ok, true, JSON.stringify(accepted));
  return accepted;
}

export function assertAsking(replay) {
  for (const frame of replay.outbound.filter((entry) => entry.method === "turn/start")) {
    assert.equal(frame.params.approvalPolicy, "on-request", "turn/start asks");
    assert.notEqual(frame.params.sandboxPolicy?.type, "dangerFullAccess", "never full access");
    assert.ok(["readOnly", "workspaceWrite"].includes(frame.params.sandboxPolicy?.type), "sandbox is asking");
  }
  for (const frame of replay.outbound.filter((entry) => entry.method === "thread/start" || entry.method === "thread/resume" || entry.method === "thread/fork")) {
    assert.notEqual(frame.params.approvalPolicy, "never");
    assert.notEqual(frame.params.sandbox, "danger-full-access");
  }
}

// A small fake app-server for scenarios the transcripts do not hold. `handler(message, reply)` answers
// each request; `state.methods` is what the family wrote.
export function fakeServer(handler) {
  const state = { spawns: [], methods: [], frames: [], children: [] };
  const spawn = (options) => {
    state.spawns.push(options);
    const child = new EventEmitter();
    child.pid = 4242;
    child.killed = false;
    child.stdin = new PassThrough();
    child.stdout = new PassThrough();
    child.stderr = new PassThrough();
    state.children.push(child);
    const reply = (frame) => child.stdout.write(`${JSON.stringify(frame)}\n`);
    let remainder = "";
    child.stdin.setEncoding("utf8");
    child.stdin.on("data", (chunk) => {
      remainder += chunk;
      let newline;
      while ((newline = remainder.indexOf("\n")) >= 0) {
        const line = remainder.slice(0, newline).replace(/\r$/, "");
        remainder = remainder.slice(newline + 1);
        if (line.trim() === "") continue;
        const message = JSON.parse(line);
        state.methods.push(message.method ?? "reply");
        state.frames.push(message);
        handler(message, reply, state);
      }
    });
    child.kill = () => {
      if (child.killed) return true;
      child.killed = true;
      queueMicrotask(() => {
        child.stdout.end();
        child.emit("exit", 0, null);
      });
      return true;
    };
    return child;
  };
  return { spawn, state };
}

export function basicEngine(message, reply, state) {
  state.turn ??= 0;
  if (message.method === "initialize") return reply({ id: message.id, result: { userAgent: "codex_cli/app-server/0.156.1", codexHome: "/home/u/.codex", platformFamily: "unix", platformOs: "linux" } });
  if (message.method === "thread/start") return reply({ id: message.id, result: { thread: { id: "thread-1" }, approvalPolicy: "on-request", sandbox: { type: "workspaceWrite" } } });
  if (message.method === "thread/resume") return reply({ id: message.id, result: { thread: { id: message.params.threadId }, approvalPolicy: "on-request" } });
  if (message.method === "thread/fork") return reply({ id: message.id, result: { thread: { id: "thread-fork" }, approvalPolicy: "on-request" } });
  if (message.method === "turn/start") {
    const threadId = message.params.threadId;
    const turnId = `turn-${state.turn++}`;
    reply({ id: message.id, result: { turn: { id: turnId } } });
    queueMicrotask(() => {
      reply({ method: "turn/started", params: { threadId, turn: { id: turnId } } });
      reply({ method: "turn/completed", params: { threadId, turn: { id: turnId, status: "completed", error: null } } });
    });
    return;
  }
  if (message.method === "turn/interrupt") return reply({ id: message.id, result: {} });
  if (message.method === "thread/read") return reply({ id: message.id, result: { thread: { id: message.params.threadId, turns: [{ id: "turn-1" }] } } });
  return reply({ id: message.id, result: {} });
}

export const engine = (overrides = {}) => (message, reply, state) => {
  const handler = overrides[message.method];
  if (handler) return handler(message, reply, state);
  return basicEngine(message, reply, state);
};
