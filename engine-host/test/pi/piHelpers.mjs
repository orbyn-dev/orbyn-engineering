import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { AsyncQueue } from "../../src/asyncQueue.mjs";
import { piFamily } from "../../src/families/pi.mjs";
import { extraArgs, replayPi } from "./replayPi.mjs";
import { bootHost, handshake } from "../support/harness.mjs";

export const fixture = (n) => fileURLToPath(new URL(`../fixtures/pi/${n}.ndjson`, import.meta.url));
export const MODEL = "openrouter/deepseek/deepseek-v4-flash";

/** A real extension file in a fresh folder, with the sha-256 the core would pass beside it. */
export function makeExtension(text = "export default function (pi) {}\n") {
  const dir = mkdtempSync(join(tmpdir(), "pi-ext-"));
  const path = join(dir, "orbyn.mjs");
  writeFileSync(path, text);
  return { dir, path, sha256: createHash("sha256").update(text).digest("hex") };
}

export const boot = ({ spawn, ...familyOptions }) => bootHost(piFamily({ spawn, ...familyOptions }));

export async function ready(source, familyOptions = {}) {
  const replay = typeof source === "string" ? replayPi(fixture(source)) : source;
  const h = boot({ spawn: replay.spawn, ...familyOptions });
  await handshake(h);
  return { replay, h, name: typeof source === "string" ? source : undefined };
}

/** Opens a session the way the core would: the model and thinking level asked for, the recording's other launch arguments. */
export async function open(ctx, { sessionId = "s", operation = "create", engineSessionId, processIndex = 1 } = {}) {
  const res = await ctx.h.request({
    type: "open",
    operation,
    sessionId,
    ...(engineSessionId === undefined ? {} : { engineSessionId }),
    cwd: "/work",
    options: { model: MODEL, effort: "high", args: extraArgs(fixture(ctx.name), processIndex) },
  });
  assert.equal(res.ok, true, JSON.stringify(res));
  return res.result.engineSessionId;
}

/** Sends one message and waits for its run to end; returns what the run produced. */
export async function run(ctx, text, sessionId = "s") {
  const id = ctx.h.nextId();
  ctx.h.send({ id, type: "send", sessionId, message: { text } });
  const accepted = await ctx.h.until((f) => f.type === "response" && f.id === id);
  assert.equal(accepted.ok, true, JSON.stringify(accepted));
  const done = await ctx.h.until((f) => f.type === "runDone" && f.sendId === id);
  return summary(ctx.h, id, accepted, done);
}

export function summary(h, sendId, accepted, done) {
  const frames = h.all.filter((f) => f.sendId === sendId);
  const deltas = frames.filter((f) => f.type === "delta").map((f) => f.update);
  const text = (kind) =>
    deltas
      .filter((u) => u.type === "message_update" && u.assistantMessageEvent?.type === kind)
      .map((u) => u.assistantMessageEvent.delta)
      .join("");
  return {
    sendId,
    accepted,
    done,
    deltas,
    frames,
    text: text("text_delta"),
    thinking: text("thinking_delta"),
    turnId: frames.find((f) => f.type === "session")?.turnId,
    runDones: h.all.filter((f) => f.type === "runDone" && f.sendId === sendId),
  };
}

export function expectClean(replay) {
  assert.deepEqual(replay.failures, [], "every command matches its recording");
  assert.deepEqual(replay.unmatched, [], "no command the recording never made");
  assert.deepEqual(replay.remaining(), [], "every recorded prompt, abort, compact and fork was written");
}

/** A scripted Pi: `script(frame, pi)` answers each command; `pi.push(record)` writes a line, `pi.ok(frame, data)` answers one. */
export function scriptedPi(script) {
  const incoming = new AsyncQueue();
  let exitOk;
  const exited = new Promise((r) => (exitOk = r));
  const writes = [];
  const pi = {
    stdout: incoming,
    exited,
    writes,
    closed: false,
    push: (record) => incoming.push(`${typeof record === "string" ? record : JSON.stringify(record)}\n`),
    ok: (frame, data) => pi.push({ type: "response", id: frame.id, command: frame.type, success: true, ...(data === undefined ? {} : { data }) }),
    fail: (frame, error) => pi.push({ type: "response", id: frame.id, command: frame.type, success: false, error }),
    // Real Pi 0.73.1 answers a command it does not know without an id: `{type, command, success: false, error}`.
    failUnknown: (frame) => pi.push({ type: "response", command: frame.type, success: false, error: `Unknown command: ${frame.type}` }),
    write(text) {
      for (const line of text.split("\n")) {
        if (!line.trim()) continue;
        const frame = JSON.parse(line);
        writes.push(frame);
        script(frame, pi);
      }
      return true;
    },
    async kill() {
      pi.closed = true;
      incoming.close();
      exitOk({ code: 0, signal: null });
      return exited;
    },
    die: () => {
      incoming.close();
      exitOk({ code: 1, signal: null });
    },
  };
  return pi;
}

export const MODEL_STATE = { provider: "openrouter", id: "deepseek/deepseek-v4-flash" };
export const idleState = (extra = {}) => ({ model: MODEL_STATE, thinkingLevel: "high", isStreaming: false, isCompacting: false, sessionFile: "/s/1.jsonl", pendingMessageCount: 0, ...extra });

/** The commands every session starts with, answered; the rest goes to `rest`. */
export const piFor = (rest, { state = idleState(), entries = { entries: [], leafId: "e0" } } = {}) =>
  scriptedPi((frame, pi) => {
    if (frame.type === "get_state") return pi.ok(frame, typeof state === "function" ? state() : state);
    if (frame.type === "get_entries" && entries !== null) return pi.ok(frame, entries);
    return rest(frame, pi);
  });

export async function synth(rest, options = {}, openOptions = {}, familyOptions = {}) {
  const pi = piFor(rest, options);
  const h = boot({ spawn: () => pi, ...familyOptions });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/work", options: openOptions });
  return { pi, h, res };
}

export const user = (id, parentId) => ({ type: "message", id, parentId, message: { role: "user", content: [{ type: "text", text: id }] } });
export const startRun = (frame, pi) => {
  pi.ok(frame, { disposition: "started" });
  pi.push({ type: "agent_start" });
};
export const endRun = (pi, message = { role: "assistant", content: [], usage: { input: 10, output: 2, cacheRead: 1, reasoning: 0 }, stopReason: "stop" }) => {
  pi.push({ type: "message_end", message });
  pi.push({ type: "agent_end", messages: [message] });
  pi.push({ type: "agent_settled" });
};

/** The `get_available_models` reply Pi 1.0.0 recorded (T3 Code's `simple` transcript): data for a throwaway Pi. */
export const recordedInventory = () => {
  const entry = readFileSync(fixture("simple"), "utf8")
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line))
    .find((e) => e.type === "emit_inbound" && e.frame.command === "get_available_models");
  return entry.frame.data;
};
