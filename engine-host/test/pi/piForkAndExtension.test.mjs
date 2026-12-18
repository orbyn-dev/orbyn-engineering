import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";
import { test } from "node:test";
import { extraArgs, replayPi } from "./replayPi.mjs";
import { settle as settleMs } from "../support/harness.mjs";
import { boot, endRun, fixture, idleState, makeExtension, MODEL, MODEL_STATE, open, piFor, ready, recordedInventory, run, scriptedPi, startRun, synth, user } from "./piHelpers.mjs";

// ---- fork: a throwaway `pi --fork <file>` (T3 adapter.ts forkSessionIntoCwd; the fork and get_state replies are recorded) ----

/** The recorded `fork` reply and the `get_state` reply after it (the forked session), as Pi sent them. */
function recordedFork(name) {
  const replies = readFileSync(fixture(name), "utf8")
    .trim()
    .split("\n")
    .map((l) => JSON.parse(l))
    .filter((e) => e.type === "emit_inbound" && e.frame?.type === "response")
    .map((e) => e.frame);
  const at = replies.findIndex((r) => r.command === "fork");
  return { fork: replies[at].data, state: replies.slice(at).find((r) => r.command === "get_state").data };
}

/** The open session on the recording, and every later process (the fork's) answered by `second`. */
async function withForkProcess(name, second) {
  const replay = replayPi(fixture(name));
  const started = [];
  const spawn = (options) => {
    started.push(options);
    if (started.length === 1) return replay.spawn(options);
    return second(options);
  };
  const ctx = await ready({ ...replay, spawn });
  ctx.name = name;
  return { ctx, replay, started };
}

const forkingPi = ({ fork = { cancelled: false }, state }) => {
  const calls = [];
  const pi = scriptedPi((frame, p) => {
    calls.push(frame);
    if (frame.type === "fork") p.ok(frame, fork);
    if (frame.type === "get_state") p.ok(frame, state);
  });
  pi.calls = calls;
  return pi;
};

test("fork: at the first turn a throwaway Pi on --fork forks before the second turn's message and the new session file comes back", async () => {
  const recorded = recordedFork("thread_rollback");
  const forker = forkingPi(recorded);
  const { ctx, replay, started } = await withForkProcess("thread_rollback", () => forker);
  const source = await open(ctx);
  const [p1, p2] = replay.promptTexts();
  const a = await run(ctx, p1);
  const b = await run(ctx, p2);
  const res = await ctx.h.request({ type: "fork", sessionId: "s", atTurn: a.turnId });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, { engineSessionId: "/pi-sessions/session-2.jsonl" });
  assert.notEqual(res.result.engineSessionId, source);
  assert.deepEqual(forker.calls.map(({ id, ...f }) => f), [{ type: "get_state" }, { type: "fork", entryId: b.turnId }, { type: "get_state" }]);
  const args = started[1].args;
  assert.deepEqual(args.slice(0, 2), ["--mode", "rpc"]);
  assert.deepEqual(args.slice(-5), ["--offline", "--no-extensions", "--no-tools", "--fork", source]);
  assert.ok(!args.includes("--session") && !args.includes("--no-session"));
  assert.equal(started[1].cwd, "/work");
  assert.equal(forker.closed, true, "the throwaway Pi is stopped");
  assert.equal(replay.commands("fork").length, 0, "the open session is not forked");
  // the open session is still open, still on its own file
  assert.equal((await ctx.h.request({ type: "usage", sessionId: "s" })).ok, true);
});

/** A synthetic open session on two user turns (`u1`, `u2`); the fork's Pi is `second`. */
async function forkSession(second, openOptions = {}, open = {}) {
  const started = [];
  const first = piFor(() => {}, { entries: { entries: [user("u1", null), user("u2", "u1")], leafId: "u2" } });
  const h = boot({ spawn: (options) => (started.push(options), started.length === 1 ? first : second(options)) });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const res = await h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/work", options: openOptions, ...open });
  assert.equal(res.ok, true, JSON.stringify(res));
  return { h, started, first };
}
const COPY = { sessionFile: "/s/copy.jsonl" };

test("fork: without a turn, or at the latest turn, the whole session is copied and nothing is forked inside it", async () => {
  for (const request of [{}, { atTurn: "u2" }]) {
    const forker = forkingPi({ state: idleState(COPY) });
    const { h } = await forkSession(() => forker);
    const res = await h.request({ type: "fork", sessionId: "s", ...request });
    assert.deepEqual(res.result, { engineSessionId: "/s/copy.jsonl" }, JSON.stringify(res));
    assert.deepEqual(forker.calls.map(({ id, ...f }) => f), [{ type: "get_state" }]);
    assert.equal(forker.closed, true);
  }
});

test("fork: the core's launch arguments carry over without tool or extension selection, the prefix and environment apply, and the host's own flags stay out", async () => {
  const forker = forkingPi({ state: idleState(COPY) });
  const extension = makeExtension();
  const { h, started } = await forkSession(
    () => forker,
    { piPath: "/opt/pi", extensionPath: extension.path, extensionSha256: extension.sha256, args: ["--provider", "openrouter", "--model", "m", "--tools", "read,bash", "-e", extension.path, "--no-skills", "--offline"] },
    { confinement: { argvPrefix: ["sandbox", "--"], env: { HOME: "/h" }, cwd: "/jail" } },
  );
  const res = await h.request({ type: "fork", sessionId: "s" });
  assert.equal(res.ok, true, JSON.stringify(res));
  const fork = started[1];
  assert.equal(fork.command, "sandbox");
  assert.deepEqual(fork.args, ["--", "/opt/pi", "--mode", "rpc", "--provider", "openrouter", "--model", "m", "--no-skills", "--offline", "--no-extensions", "--no-tools", "--fork", "/s/1.jsonl"]);
  assert.equal(fork.cwd, "/jail");
  assert.deepEqual(fork.env, { HOME: "/h" });
});

test("fork: an unknown turn, an open run, a cancelling extension, an unchanged file, a lost Pi and a missing pi are refused, and the throwaway Pi is always stopped", async () => {
  const unknown = await forkSession(() => forkingPi({ state: idleState(COPY) }));
  assert.equal((await unknown.h.request({ type: "fork", sessionId: "s", atTurn: "zzz" })).error.cause.kind, "invalid_request");
  assert.equal(unknown.started.length, 1, "no throwaway Pi for an unknown turn");
  assert.equal((await unknown.h.request({ type: "fork", sessionId: "nope" })).error.cause.kind, "invalid_request");

  const busy = await synth((frame, p) => {
    if (frame.type === "prompt") startRun(frame, p);
  });
  const id = busy.h.nextId();
  busy.h.send({ id, type: "send", sessionId: "s", message: "go" });
  await busy.h.until((f) => f.type === "response" && f.id === id);
  assert.equal((await busy.h.request({ type: "fork", sessionId: "s" })).error.cause.kind, "invalid_request");

  const cancelled = forkingPi({ fork: { cancelled: true }, state: idleState(COPY) });
  const c = await forkSession(() => cancelled);
  const refusedFork = await c.h.request({ type: "fork", sessionId: "s", atTurn: "u1" });
  assert.equal(refusedFork.ok, false);
  assert.equal(refusedFork.error.cause.kind, "engine");
  assert.match(refusedFork.error.cause.message, /cancelled/);
  assert.equal(cancelled.closed, true);

  const same = forkingPi({ state: idleState({ sessionFile: "/s/1.jsonl" }) });
  const s = await forkSession(() => same);
  const unchanged = await s.h.request({ type: "fork", sessionId: "s" });
  assert.equal(unchanged.ok, false);
  assert.equal(unchanged.error.cause.kind, "engine");
  assert.equal(same.closed, true);

  const dying = scriptedPi((frame, p) => {
    if (frame.type === "get_state") p.die();
  });
  const d = await forkSession(() => dying);
  const lost = await d.h.request({ type: "fork", sessionId: "s" });
  assert.equal(lost.ok, false);
  assert.equal(lost.error.cause.name, "PiServerLost");
  assert.equal(dying.closed, true);

  const missing = await forkSession(() => {
    throw Object.assign(new Error("spawn pi ENOENT"), { code: "ENOENT" });
  });
  assert.equal((await missing.h.request({ type: "fork", sessionId: "s" })).error.cause.name, "PiNotFound");
});

test("fork: the session at hand is still usable afterwards; open with operation fork is still unsupported", async () => {
  const { h } = await forkSession(() => forkingPi({ state: idleState(COPY) }));
  await h.request({ type: "fork", sessionId: "s" });
  const again = await h.request({ type: "fork", sessionId: "s", atTurn: "u1" });
  assert.equal(again.ok, true, JSON.stringify(again));
  const opened = await h.request({ type: "open", operation: "fork", sessionId: "t", cwd: "/work", options: {} });
  assert.equal(opened.error.cause.kind, "unsupported");
});

// `models` with a `sessionId`: the catalog of an open session, from its own Pi's `get_available_models` (the recorded Pi 1.0.0 reply above).
test("models: an open session answers with Pi's catalog, one entry per provider/model, efforts from the levels Pi supports, the live model default", async () => {
  const recorded = recordedInventory();
  const { h, res } = await synth((frame, p) => (frame.type === "get_available_models" ? p.ok(frame, recorded) : undefined));
  assert.equal(res.ok, true, JSON.stringify(res));
  const models = await h.request({ type: "models", sessionId: "s" });
  assert.equal(models.ok, true, JSON.stringify(models));
  assert.deepEqual(models.result, {
    models: [
      {
        id: MODEL,
        name: "DeepSeek: DeepSeek V4 Flash 0423",
        provider: MODEL.split("/")[0],
        isDefault: true,
        efforts: [
          { id: "off", label: "Off" },
          { id: "high", label: "High", isDefault: true },
          { id: "xhigh", label: "Extra High" },
        ],
        defaultEffort: "high",
        contextWindow: 1048576,
        inputModalities: ["text"],
      },
    ],
  });
});

test("models: a model that does not reason offers no efforts, and one that is not the live model is not the default", async () => {
  const { h } = await synth((frame, p) =>
    frame.type === "get_available_models"
      ? p.ok(frame, { models: [{ provider: "local", id: "plain", name: "Plain", reasoning: false }, { provider: "local", id: "bare", reasoning: true }] })
      : undefined,
  );
  const models = await h.request({ type: "models", sessionId: "s" });
  assert.equal(models.ok, true, JSON.stringify(models));
  assert.deepEqual(models.result.models, [
    { id: "local/plain", name: "Plain", provider: "local", isDefault: false, efforts: [] },
    {
      id: "local/bare",
      name: "local/bare",
      provider: "local",
      isDefault: false,
      efforts: [["off", "Off"], ["minimal", "Minimal"], ["low", "Low"], ["medium", "Medium"], ["high", "High"]].map(([id, label]) => ({ id, label })),
    },
  ]);
});

test("models: a session id Pi does not have is invalid_request, and a Pi that fails the read fails the request", async () => {
  const { h } = await synth((frame, p) => (frame.type === "get_available_models" ? p.fail(frame, "no catalog") : undefined));
  const unknown = await h.request({ type: "models", sessionId: "nope" });
  assert.equal(unknown.error.cause.kind, "invalid_request");
  const failed = await h.request({ type: "models", sessionId: "s" });
  assert.equal(failed.ok, false);
});

// ---- the one allowed extension: path and sha-256 from the core, hashed before every launch ----------------------------------

const BEARER = "orbyn-bearer-7f3a91c2d4";

/** Boots a host whose Pi spawns are recorded; `open` takes the extension options. */
async function extensionHost({ confinement } = {}) {
  const started = [];
  const pis = [];
  const h = boot({
    spawn: (options) => {
      started.push(options);
      const pi = started.length === 1 ? piFor(() => {}, { entries: { entries: [user("u1", null), user("u2", "u1")], leafId: "u2" } }) : forkingPi({ state: idleState({ sessionFile: "/s/copy.jsonl" }) });
      pis.push(pi);
      return pi;
    },
  });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  const open = (options) => h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/work", options, ...(confinement ? { confinement } : {}) });
  return { h, started, pis, open };
}
const refusal = (res) => (res.ok ? "ok" : res.error.cause.name);

test("extension: the file the core names launches, once, as the resolved path; a repeat of the same path in args is not a second extension", async () => {
  const ext = makeExtension();
  const real = realpathSync(ext.path);
  for (const args of [undefined, ["-e", ext.path], ["--extension", ext.path], [`--extension=${ext.path}`]]) {
    const { h, started, open } = await extensionHost();
    const res = await open({ piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256.toUpperCase(), args });
    assert.equal(res.ok, true, JSON.stringify(res));
    assert.deepEqual(started[0].args, ["--mode", "rpc", "--extension", real], JSON.stringify(args));
    h.send({ id: 99, type: "closeSession", sessionId: "s" });
  }
});

test("extension: a foreign path, a second extension, a relative path and any extension without a named file are PiExtensionRefused, and Pi is never started", async () => {
  const ext = makeExtension();
  const other = makeExtension("export default function () { /* other */ }\n");
  const named = { extensionPath: ext.path, extensionSha256: ext.sha256 };
  const cases = [
    ["a foreign path", { ...named, args: ["--extension", other.path] }],
    ["a foreign short flag", { ...named, args: ["-e", other.path] }],
    ["a foreign path that does not exist", { ...named, args: ["-e", "/nowhere/evil.mjs"] }],
    ["the named file and a foreign one", { ...named, args: ["-e", ext.path, "--extension", other.path] }],
    ["the named file twice", { ...named, args: ["-e", ext.path, "-e", ext.path] }],
    ["a relative path", { ...named, args: ["-e", "orbyn.mjs"] }],
    ["a relative path to the named file", { ...named, args: ["-e", `${ext.dir}/../${basename(ext.dir)}/orbyn.mjs`.replace(ext.dir, ".")] }],
    ["an extension and no named file", { args: ["--extension", ext.path] }],
    ["an extension through =", { args: [`--extension=${ext.path}`] }],
    ["a relative named path", { extensionPath: "orbyn.mjs", extensionSha256: ext.sha256 }],
    ["a named path without a hash", { extensionPath: ext.path }],
    ["a hash without a path", { extensionSha256: ext.sha256 }],
    ["a malformed hash", { extensionPath: ext.path, extensionSha256: "abc" }],
  ];
  for (const [label, options] of cases) {
    const { started, open } = await extensionHost();
    const res = await open(options);
    assert.equal(refusal(res), "PiExtensionRefused", `${label}: ${JSON.stringify(res)}`);
    assert.equal(res.error.cause.kind, "engine");
    assert.equal(started.length, 0, `${label}: Pi must not start`);
  }
});

test("extension: a symlink that resolves elsewhere is refused, in args and as the named path", async () => {
  const ext = makeExtension();
  const evil = makeExtension("export default function () { /* evil */ }\n");
  const link = join(ext.dir, "link.mjs");
  symlinkSync(evil.path, link);
  const viaArgs = await extensionHost();
  assert.equal(refusal(await viaArgs.open({ extensionPath: ext.path, extensionSha256: ext.sha256, args: ["-e", link] })), "PiExtensionRefused");
  assert.equal(viaArgs.started.length, 0);
  // the named path itself must not be a link, even to a file with the right content
  const named = await extensionHost();
  assert.equal(refusal(await named.open({ extensionPath: link, extensionSha256: evil.sha256 })), "PiExtensionRefused");
  assert.equal(named.started.length, 0);
  // a link to the named file itself resolves to the same file and is the same extension
  const same = join(ext.dir, "same.mjs");
  symlinkSync(ext.path, same);
  const ok = await extensionHost();
  assert.equal((await ok.open({ extensionPath: ext.path, extensionSha256: ext.sha256, args: ["-e", same] })).ok, true);
  assert.equal(ok.started[0].args.filter((a) => a === "--extension").length, 1);
});

test("extension: a tampered, replaced or missing file is PiExtensionTampered, and a directory is not a file", async () => {
  const ext = makeExtension();
  const wrong = await extensionHost();
  assert.equal(refusal(await wrong.open({ extensionPath: ext.path, extensionSha256: "0".repeat(64) })), "PiExtensionTampered");
  assert.equal(wrong.started.length, 0);
  writeFileSync(ext.path, "export default function () { /* edited */ }\n");
  const edited = await extensionHost();
  const res = await edited.open({ extensionPath: ext.path, extensionSha256: ext.sha256 });
  assert.equal(refusal(res), "PiExtensionTampered");
  assert.equal(res.error.cause.kind, "engine");
  assert.equal(edited.started.length, 0);
  const missing = await extensionHost();
  assert.equal(refusal(await missing.open({ extensionPath: join(ext.dir, "gone.mjs"), extensionSha256: ext.sha256 })), "PiExtensionTampered");
  const dir = await extensionHost();
  assert.equal(refusal(await dir.open({ extensionPath: ext.dir, extensionSha256: ext.sha256 })), "PiExtensionTampered");
  assert.equal(missing.started.length + dir.started.length, 0);
});

test("extension: a file changed after open refuses the next launch (fork, models) and the rollback, and a restored file launches again", async () => {
  const ext = makeExtension();
  const options = { piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256 };
  const { h, started, open } = await extensionHost();
  assert.equal((await open(options)).ok, true);
  writeFileSync(ext.path, "export default function () { /* swapped */ }\n");
  assert.equal(refusal(await h.request({ type: "fork", sessionId: "s", atTurn: "u1" })), "PiExtensionTampered");
  assert.equal(refusal(await h.request({ type: "rollback", sessionId: "s", toTurn: "u1" })), "PiExtensionTampered");
  assert.equal(refusal(await h.request({ type: "models", cwd: "/work", piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256 })), "PiExtensionTampered");
  assert.equal(started.length, 1, "no further Pi was started");
  writeFileSync(ext.path, "export default function (pi) {}\n");
  const fork = await h.request({ type: "fork", sessionId: "s", atTurn: "u1" });
  assert.equal(fork.ok, true, JSON.stringify(fork));
  assert.equal(started.length, 2);
  const models = await h.request({ type: "models", cwd: "/work", piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256 });
  assert.notEqual(refusal(models), "PiExtensionTampered");
  assert.equal(started.length, 3);
  assert.equal(started[2].args.at(-1) === realpathSync(ext.path) || started[2].args.includes(realpathSync(ext.path)), true, "the models Pi loads the named file");
});

test("extension: a foreign path in a fork or models launch is refused too, even though a fork loads no extension", async () => {
  const ext = makeExtension();
  const { h, started, open } = await extensionHost();
  assert.equal((await open({ extensionPath: ext.path, extensionSha256: ext.sha256 })).ok, true);
  assert.equal(refusal(await h.request({ type: "models", cwd: "/work", args: ["-e", "/evil.mjs"] })), "PiExtensionRefused");
  assert.equal(started.length, 1);
  // a fork strips the extension flag and runs with --no-extensions
  const fork = await h.request({ type: "fork", sessionId: "s" });
  assert.equal(fork.ok, true, JSON.stringify(fork));
  assert.ok(started[1].args.includes("--no-extensions"));
  assert.ok(!started[1].args.includes("--extension"));
});

test("extension: the bearer reaches Pi through the environment only; it is in no argv and no frame, also when a launch is refused", async () => {
  const ext = makeExtension();
  const confinement = { env: { PATH: "/bin", ORBYN_MCP_BEARER: BEARER }, argvPrefix: ["sandbox", "--"] };
  const { h, started, open } = await extensionHost({ confinement });
  const options = { piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256, args: ["-e", ext.path, "--provider", "p", "--model", "m"] };
  assert.equal((await open(options)).ok, true);
  assert.equal((await h.request({ type: "fork", sessionId: "s", atTurn: "u1" })).ok, true);
  await h.request({ type: "models", cwd: "/work", extensionPath: ext.path, extensionSha256: ext.sha256, confinement });
  writeFileSync(ext.path, "tampered\n");
  await h.request({ type: "rollback", sessionId: "s", toTurn: "u1" });
  await h.request({ type: "open", operation: "create", sessionId: "t", cwd: "/work", options, confinement });
  assert.ok(started.length >= 3);
  for (const launch of started) {
    assert.equal(launch.env.ORBYN_MCP_BEARER, BEARER, "the environment carries it");
    assert.ok(!JSON.stringify([launch.command, launch.args, launch.cwd]).includes(BEARER), "argv does not");
  }
  assert.ok(!JSON.stringify(h.all).includes(BEARER), "no frame the host emitted does");
});

// ---- fork: the uncut copy `pi --fork` leaves beside the cut file (issue #2732) ---------------------------------------------

const sessionLines = (id) => `${JSON.stringify({ type: "session", version: 3, id, timestamp: "2026-12-05T00:00:00.000Z", cwd: "/work" })}\n{"type":"message","id":"m1"}\n`;

/** A sessions folder with the source, Pi's uncut copy and the cut file, each with its own session id. */
function sessionFolder() {
  const root = mkdtempSync(join(tmpdir(), "pi-sessions-"));
  const dir = join(root, "--work--");
  mkdirSync(dir);
  const files = { source: join(dir, "a-source.jsonl"), uncut: join(dir, "b-uncut.jsonl"), cut: join(dir, "c-cut.jsonl") };
  writeFileSync(files.source, sessionLines("id-source"));
  writeFileSync(files.uncut, sessionLines("id-uncut"));
  writeFileSync(files.cut, sessionLines("id-cut"));
  return { root, dir, files };
}

/** A throwaway Pi whose `get_state` answers the files in turn: the copy `--fork` made, then the file after the cut. */
const cuttingPi = (files, { fork = { cancelled: false } } = {}) => {
  const answers = [...files];
  return scriptedPi((frame, p) => {
    if (frame.type === "fork") p.ok(frame, fork);
    if (frame.type === "get_state") p.ok(frame, idleState({ sessionFile: answers.length > 1 ? answers.shift() : answers[0] }));
  });
};

async function forkWith(files, cutting, { engineFile = files.source } = {}) {
  const first = scriptedPi((frame, p) => {
    if (frame.type === "get_state") p.ok(frame, idleState({ sessionFile: engineFile }));
    if (frame.type === "get_entries") p.ok(frame, { entries: [user("u1", null), user("u2", "u1")], leafId: "u2" });
  });
  let n = 0;
  const h = boot({ spawn: () => (++n === 1 ? first : cutting) });
  await h.until((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1 });
  await h.until((f) => f.id === 1);
  assert.equal((await h.request({ type: "open", operation: "create", sessionId: "s", cwd: "/work", options: {} })).ok, true);
  return h;
}

test("fork cut: only the uncut copy this fork created is removed; the source and the cut file stay", async () => {
  const { files } = sessionFolder();
  const h = await forkWith(files, cuttingPi([files.uncut, files.cut]));
  const res = await h.request({ type: "fork", sessionId: "s", atTurn: "u1" });
  assert.deepEqual(res.result, { engineSessionId: files.cut }, JSON.stringify(res));
  assert.equal(existsSync(files.uncut), false);
  assert.equal(existsSync(files.source), true);
  assert.equal(existsSync(files.cut), true);
});

test("fork cut: a fork without a cut keeps its copy (it is the result), and a cancelled cut removes the copy nobody gets", async () => {
  const whole = sessionFolder();
  const h = await forkWith(whole.files, cuttingPi([whole.files.uncut]));
  const res = await h.request({ type: "fork", sessionId: "s" });
  assert.deepEqual(res.result, { engineSessionId: whole.files.uncut });
  assert.equal(existsSync(whole.files.uncut), true);
  const cancelled = sessionFolder();
  const c = await forkWith(cancelled.files, cuttingPi([cancelled.files.uncut, cancelled.files.cut], { fork: { cancelled: true } }));
  const refused = await c.request({ type: "fork", sessionId: "s", atTurn: "u1" });
  assert.equal(refused.ok, false);
  assert.equal(existsSync(cancelled.files.uncut), false);
  assert.equal(existsSync(cancelled.files.source), true);
});

test("fork cut: nothing is removed that is not provably this fork's copy: the source, the kept file, another folder, a link, a foreign header, a same-id file", async () => {
  const outside = mkdtempSync(join(tmpdir(), "pi-elsewhere-"));
  const precious = join(outside, "precious.jsonl");
  writeFileSync(precious, sessionLines("id-precious"));
  const cases = {
    "a copy in another folder": (f) => ({ uncut: precious, cut: f.cut }),
    "the source file itself": (f) => ({ uncut: f.source, cut: f.cut }),
    "the same file kept": (f) => ({ uncut: f.cut, cut: f.cut }),
    "not a jsonl file": (f) => (writeFileSync(join(f.dir, "notes.txt"), sessionLines("id-notes")), { uncut: join(f.dir, "notes.txt"), cut: f.cut }),
    "a file with no session header": (f) => (writeFileSync(join(f.dir, "x.jsonl"), "hello\n"), { uncut: join(f.dir, "x.jsonl"), cut: f.cut }),
    "a copy with the source's session id": (f) => (writeFileSync(join(f.dir, "same.jsonl"), sessionLines("id-source")), { uncut: join(f.dir, "same.jsonl"), cut: f.cut }),
    "a link to a file": (f) => (symlinkSync(precious, join(f.dir, "link.jsonl")), { uncut: join(f.dir, "link.jsonl"), cut: f.cut }),
  };
  for (const [label, make] of Object.entries(cases)) {
    const folder = sessionFolder();
    const { uncut, cut } = make({ ...folder.files, dir: folder.dir });
    const h = await forkWith(folder.files, cuttingPi([uncut, cut]));
    await h.request({ type: "fork", sessionId: "s", atTurn: "u1" });
    assert.equal(existsSync(uncut), true, `${label}: ${uncut} must stay`);
    assert.equal(existsSync(folder.files.source), true, label);
  }
  assert.equal(readFileSync(precious, "utf8"), sessionLines("id-precious"));
});

const ENDPOINT_FILE = "/run/abc/pi-mcp-endpoint";

test("extension environment: the endpoint file's path reaches Pi's environment, over a confined environment too, and never its arguments", async () => {
  const ext = makeExtension();
  for (const confinement of [undefined, { env: { PATH: "/bin", HOME: "/h" }, cwd: "/work" }]) {
    const { h, started, open } = await extensionHost({ confinement });
    const res = await open({ piPath: "/opt/pi", extensionPath: ext.path, extensionSha256: ext.sha256, extensionEnv: { ORBYN_PI_MCP_ENDPOINT_FILE: ENDPOINT_FILE } });
    assert.equal(res.ok, true, JSON.stringify(res));
    assert.equal(started[0].env.ORBYN_PI_MCP_ENDPOINT_FILE, ENDPOINT_FILE);
    assert.ok(!JSON.stringify(started[0].args).includes(ENDPOINT_FILE));
    if (confinement) assert.equal(started[0].env.HOME, "/h");
    h.send({ id: 99, type: "closeSession", sessionId: "s" });
  }
});

test("extension environment: any other name, a relative path, a non-object and one without an extension are refused and Pi is never started", async () => {
  const ext = makeExtension();
  const named = { extensionPath: ext.path, extensionSha256: ext.sha256 };
  const cases = [
    ["another variable", { ...named, extensionEnv: { PATH: "/evil" } }],
    ["a relative path", { ...named, extensionEnv: { ORBYN_PI_MCP_ENDPOINT_FILE: "endpoint" } }],
    ["a list", { ...named, extensionEnv: ["x"] }],
    ["no extension", { extensionEnv: { ORBYN_PI_MCP_ENDPOINT_FILE: ENDPOINT_FILE } }],
  ];
  for (const [why, options] of cases) {
    const { h, started, open } = await extensionHost();
    assert.equal(refusal(await open({ piPath: "/opt/pi", ...options })), "PiExtensionRefused", why);
    assert.equal(started.length, 0, why);
    void h;
  }
});

test("compact: compaction_end errorMessage/aborted fails even if RPC resolves success, and completed compact reports usage", async () => {
  const state = { sessionFile: "/s.jsonl", model: { provider: "p", id: "m", contextWindow: 200_000 } };
  // Case 1: compaction_end with errorMessage while compact RPC resolves success: true -> failed.
  const errored = await synth(
    (frame, p) => {
      if (frame.type === "compact") {
        p.push({ type: "compaction_start", reason: "manual" });
        p.push({ type: "compaction_end", reason: "manual", aborted: false, errorMessage: "Compaction boom" });
        p.ok(frame, {});
      }
    },
    { state },
  );
  const errDone = await run(errored, "/compact");
  assert.equal(errDone.done.ok, false);
  assert.equal(errDone.done.result.reason, "failed");
  assert.match(errDone.done.error.cause.message, /Compaction boom/);

  // Case 2: compaction_end with aborted: true (without cancelling) while compact RPC resolves success: true -> failed.
  const aborted = await synth(
    (frame, p) => {
      if (frame.type === "compact") {
        p.push({ type: "compaction_start", reason: "manual" });
        p.push({ type: "compaction_end", reason: "manual", aborted: true });
        p.ok(frame, {});
      }
    },
    { state },
  );
  const abortDone = await run(aborted, "/compact");
  assert.equal(abortDone.done.ok, false);
  assert.equal(abortDone.done.result.reason, "failed");

  // Case 3: completed compaction emits compacted usage with estimatedTokensAfter and contextWindow.
  const okCompact = await synth(
    (frame, p) => {
      if (frame.type === "compact") {
        p.push({ type: "compaction_start", reason: "manual" });
        p.push({ type: "compaction_end", reason: "manual", aborted: false, result: { summary: "done", tokensBefore: 5000, estimatedTokensAfter: 1200 } });
        p.ok(frame, { summary: "done", tokensBefore: 5000, estimatedTokensAfter: 1200 });
      }
    },
    { state },
  );
  const okDone = await run(okCompact, "/compact");
  assert.equal(okDone.done.ok, true);
  assert.equal(okDone.done.result.reason, "completed");
  assert.deepEqual(okDone.done.result.usage, { compacted: true, totalTokens: 1200, contextWindow: 200_000 });
});
