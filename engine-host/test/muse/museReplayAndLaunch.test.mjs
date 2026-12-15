import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { museLaunch, programMissing, SDK_VERSION, verbatimPath } from "../../src/families/muse.mjs";
import { sameWorkspaceRoot } from "./replayMuse.mjs";
import { handshake, settle } from "../support/harness.mjs";
import { boot, fixture, open, replayHost, runs, ready } from "./museHelpers.mjs";

test("hello names the family, the pinned SDK version and the requests it implements", async () => {
  const { h } = replayHost(fixture("permission"));
  const hello = await h.next((f) => f.type === "hello");
  assert.equal(hello.family, "muse");
  assert.equal(hello.sdk.name, "@muse-code/sdk");
  assert.deepEqual(hello.capabilities, ["steer", "models", "usage", "oneShot"]);
  const pkg = JSON.parse(readFileSync(new URL("../../package.json", import.meta.url), "utf8"));
  assert.equal(pkg.dependencies["@muse-code/sdk"], SDK_VERSION);
  assert.equal(hello.sdk.version, SDK_VERSION);
});

test("permission: every ask is a frame, allow is once-only, deny rejects, one runDone per send", async () => {
  const { replay, h, opened } = await ready("permission");
  assert.equal(opened.result.engineSessionId, replay.sessionId());

  h.send({ id: 3, type: "send", sessionId: "s", message: replay.promptTexts()[0] });
  const accepted = await h.next((f) => f.id === 3);
  assert.equal(accepted.ok, true);
  assert.ok(accepted.result.turnId, "turn id reported");
  const ask1 = await h.next((f) => f.type === "permission" && f.sendId === 3);
  assert.equal(ask1.tool, "bash");
  assert.match(ask1.input.rawArgs, /touch muse-approved\.txt/);
  assert.equal(ask1.input.subject.command, "touch muse-approved.txt");
  // The engine's own choices travel as received, including the always-allow one the core never picks.
  assert.deepEqual(ask1.options.map((o) => o.choiceId), ["allow_once", "allow_local_prefix", "abort"]);
  h.send({ id: 4, type: "respond", requestId: ask1.requestId, decision: { behavior: "allow" } });
  assert.deepEqual((await h.next((f) => f.id === 4)).result, null);
  const done1 = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.equal(done1.ok, true);
  assert.equal(done1.result.reason, "completed");
  assert.equal(done1.result.threadDisposition, "reusable");

  h.send({ id: 5, type: "send", sessionId: "s", message: replay.promptTexts()[1] });
  assert.equal((await h.next((f) => f.id === 5)).ok, true);
  const ask2 = await h.next((f) => f.type === "permission" && f.sendId === 5);
  assert.notEqual(ask2.requestId, ask1.requestId);
  h.send({ id: 6, type: "respond", requestId: ask2.requestId, decision: { behavior: "deny", message: "no" } });
  await h.next((f) => f.id === 6);
  const done2 = await h.next((f) => f.type === "runDone" && f.sendId === 5);
  assert.equal(done2.result.reason, "completed");

  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.equal(runs(h, 5).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
  // approval/decide carried allow_once, then abort (Reject): never allow_local_prefix.
  const decides = replay.outbound.filter((f) => f.method === "approval/decide").map((f) => f.params.choiceId);
  assert.deepEqual(decides, ["allow_once", "abort"]);
});

test("a late respond is ignored and logged, never sent to the engine", async () => {
  const { replay, h } = await ready("permission");
  h.send({ id: 3, type: "respond", requestId: "p-99", decision: { behavior: "allow" } });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);
  assert.ok(h.all.some((f) => f.type === "log" && f.event.type === "lateRespond"));
  assert.ok(!replay.outbound.some((f) => f.method === "approval/decide"));
});

test("subagent approval: the child's ask is a permission frame answered by respond", async () => {
  const { replay, h } = await ready("subagent_approval");
  h.send({ id: 3, type: "send", sessionId: "s", message: replay.promptTexts()[0] });
  await h.next((f) => f.id === 3);
  const ask = await h.next((f) => f.type === "permission");
  assert.equal(ask.input.subagentOrigin.subagentId, "subagent-1");
  assert.equal(ask.sendId, 3);
  // Muse repeats the request as a server request and as notifications: one frame only.
  h.send({ id: 4, type: "respond", requestId: ask.requestId, decision: { behavior: "allow" } });
  await h.next((f) => f.id === 4);
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.equal(done.result.reason, "completed");
  await settle();
  assert.equal(h.all.filter((f) => f.type === "permission").length, 1);
  assert.equal(runs(h, 3).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("subagent interrupt: cancel interrupts the turn and the run ends cancelled, once", async () => {
  const { replay, h } = await ready("subagent_interrupt", { options: { disableSandbox: true } });
  h.send({ id: 3, type: "send", sessionId: "s", message: replay.promptTexts()[0] });
  await h.next((f) => f.id === 3);
  const delta = await h.next((f) => f.type === "delta" && f.update.params?.item?.kind === "subagent");
  assert.equal(delta.sendId, 3);
  h.send({ id: 4, type: "cancel", sendId: 3 });
  assert.deepEqual((await h.next((f) => f.id === 4)).result, { cancelled: true });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.equal(done.ok, true);
  assert.equal(done.result.reason, "cancelled");
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
  assert.ok(replay.outbound.some((f) => f.method === "turn/interrupt"));
});

test("workflow: the run is held while the workflow runs and ends on the follow-up turn", async () => {
  const { replay, h } = await ready("workflow", { options: { disableSandbox: true } });
  h.send({ id: 3, type: "send", sessionId: "s", message: replay.promptTexts()[0] });
  await h.next((f) => f.id === 3);
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.equal(done.result.reason, "completed");

  const started = h.all.find((f) => f.type === "background" && f.event.type === "started");
  const ended = h.all.find((f) => f.type === "background" && f.event.type === "ended");
  assert.equal(started.event.kind, "workflow");
  assert.equal(started.event.id, ended.event.id);
  assert.equal(ended.event.status, "completed");
  assert.equal(started.sessionId, "s");
  const at = (pred) => h.all.findIndex(pred);
  const startedAt = at((f) => f.type === "background" && f.event.type === "started");
  const endedAt = at((f) => f.type === "background" && f.event.type === "ended");
  const doneAt = at((f) => f.type === "runDone");
  const turnDoneAts = h.all.flatMap((f, i) => (f.type === "delta" && f.update.method === "turn/completed" ? [i] : []));
  assert.equal(turnDoneAts.length, 2);
  assert.ok(startedAt < turnDoneAts[0], "reported before the first turn ends");
  assert.ok(turnDoneAts[0] < endedAt && endedAt < doneAt, "first turn ended, workflow ended, then runDone");
  assert.ok(doneAt > turnDoneAts[1], "runDone follows the follow-up turn");
  await settle();
  assert.equal(runs(h, 3).length, 1);
  assert.deepEqual(replay.failures, []);
  assert.deepEqual(replay.remaining(), []);
});

test("confinement: argvPrefix prefixes the muse serve command and env is the whole environment", async () => {
  process.env.ORBYN_TEST_LEAK = "leak";
  process.env.META_API_KEY = "secret";
  const { replay, h } = replayHost(fixture("permission"));
  await handshake(h);
  const confinement = { argvPrefix: ["/usr/bin/sandbox-exec", "-f", "/p.sb", "--"], env: { PATH: "/bin", HOME: "/h", ORBYN_WORKER_ID: "w-1" }, cwd: "/work", writeRoots: ["/work"] };
  await open(h, { options: { musePath: "/opt/muse" }, request: { confinement } });
  const [spawn] = replay.spawns;
  assert.equal(spawn.command, "/usr/bin/sandbox-exec");
  assert.deepEqual(spawn.args, ["-f", "/p.sb", "--", "/opt/muse", "serve", "--trust-workspace"]);
  assert.deepEqual(spawn.env, { PATH: "/bin", HOME: "/h", ORBYN_WORKER_ID: "w-1", MUSE_NO_AUTO_UPDATE: "1" });
  assert.equal(spawn.cwd, "/work");
  const added = h.all.find((f) => f.type === "log" && f.event.type === "envAdded");
  assert.deepEqual(added.event.keys, ["MUSE_NO_AUTO_UPDATE"]);
  assert.ok(!JSON.stringify(h.all).includes("secret"), "no credential in any frame");
  delete process.env.ORBYN_TEST_LEAK;
  delete process.env.META_API_KEY;
});

test("without confinement the host environment is used but META_API_KEY is dropped", async () => {
  process.env.META_API_KEY = "secret";
  const { replay, h } = replayHost(fixture("permission"));
  await handshake(h);
  await open(h);
  const [spawn] = replay.spawns;
  assert.equal(spawn.command, "muse");
  assert.equal(spawn.env.META_API_KEY, undefined);
  assert.equal(spawn.env.MUSE_NO_AUTO_UPDATE, "1");
  delete process.env.META_API_KEY;
});

test("open refusals start nothing: bad prefix, attach, fork, resume without an id", async () => {
  const { replay, h } = replayHost(fixture("permission"));
  await handshake(h);
  const refuse = async (id, request, options) => {
    h.send({ id, type: "open", operation: "create", sessionId: `s${id}`, cwd: "/work", options: options ?? {}, ...request });
    return h.next((f) => f.id === id);
  };
  const bad = await refuse(2, { confinement: { argvPrefix: ["ok", ""] } });
  assert.equal(bad.error.cause.kind, "invalid_request");
  const attach = await refuse(3, {}, { serverUrl: "http://127.0.0.1:1" });
  assert.equal(attach.error.cause.kind, "unsupported");
  const fork = await refuse(4, { operation: "fork", engineSessionId: "x" });
  assert.equal(fork.error.cause.kind, "unsupported");
  const resume = await refuse(5, { operation: "resume" });
  assert.equal(resume.error.cause.kind, "invalid_request");
  assert.equal(replay.spawns.length, 0);
});

test("a missing muse binary is a plain engine error", async () => {
  const spawn = () => ({
    child: { stderrTail: [] },
    exited: new Promise(() => {}),
    async initialize() {
      throw Object.assign(new Error("spawn muse ENOENT"), { name: "MuseHostStartError", failure: { kind: "spawnFailed", error: { code: "ENOENT" } }, stderrTail: [] });
    },
    async close() {},
  });
  const h = boot({ spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: "/work", options: {} });
  const res = await h.next((f) => f.id === 2);
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.kind, "engine");
  assert.match(res.error.cause.message, /Muse Code is not installed/);
});

const failingStart = (error) => () => ({
  child: { stderrTail: [] },
  exited: new Promise(() => {}),
  async initialize() {
    throw error;
  },
  async close() {},
});
const epipe = () => Object.assign(new Error("write EPIPE"), { code: "EPIPE", syscall: "write", errno: -32 });
const openWith = async (spawn, options) => {
  const h = boot({ spawn });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: "/work", options });
  return h.next((f) => f.id === 2);
};

// The SDK writes `initialize` before the spawn error arrives, so a missing program really answered `write EPIPE`
// (Muse Code 1.4.25 with @muse-code/sdk 1.4.6, a bad musePath). The not-found mapping reads `programMissing`,
// which is not applied on Windows, so the same guard `programMissing tells a missing path...` uses applies here.
test("a missing musePath that surfaces as EPIPE is a not-found error naming the path", async (t) => {
  if (process.platform === "win32") return t.skip("the Windows launcher resolves the name");
  const res = await openWith(failingStart(epipe()), { musePath: "/nonexistent/dir/muse" });
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.kind, "engine");
  assert.equal(res.error.cause.name, "MuseNotFound");
  assert.match(res.error.cause.message, /not found at \/nonexistent\/dir\/muse/);
});

test("an ENOENT start failure with a musePath names the path", async () => {
  const error = Object.assign(new Error("spawn ENOENT"), { name: "MuseHostStartError", failure: { kind: "spawnFailed", error: { code: "ENOENT" } }, stderrTail: [] });
  const res = await openWith(failingStart(error), { musePath: "/nonexistent/dir/muse" });
  assert.equal(res.error.cause.name, "MuseNotFound");
  assert.match(res.error.cause.message, /\/nonexistent\/dir\/muse/);
});

test("an EPIPE from a program that exists stays an engine error, not a not-found", async () => {
  const res = await openWith(failingStart(epipe()), { musePath: process.execPath });
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.kind, "engine");
  assert.notEqual(res.error.cause.name, "MuseNotFound");
  assert.match(res.error.cause.message, /EPIPE/);
});

test("programMissing tells a missing path or name from an existing one", async (t) => {
  if (process.platform === "win32") return t.skip("the Windows launcher resolves the name");
  assert.equal(await programMissing("/nonexistent/dir/muse"), true);
  assert.equal(await programMissing(process.execPath), false);
  assert.equal(await programMissing("no-such-muse-program", { PATH: "/nonexistent/a:/nonexistent/b" }), true);
  assert.equal(await programMissing("node", { PATH: process.execPath.replace(/\/node$/, "") }), false);
});


test("Windows launcher: PATH and PATHEXT resolve muse, a .cmd runs under cmd.exe, other platforms are unchanged", () => {
  const env = { Path: "C:\\bin;C:\\npm", PathExt: ".EXE;.CMD", comspec: "C:\\Windows\\System32\\cmd.exe" };
  const only = (hit) => ({ platform: "win32", exists: (p) => p === hit });
  assert.deepEqual(museLaunch("muse", env, only("C:\\npm\\muse.CMD")), { command: "C:\\Windows\\System32\\cmd.exe", args: ["/d", "/c", "C:\\npm\\muse.CMD"] });
  assert.deepEqual(museLaunch("muse", env, only("C:\\bin\\muse.EXE")), { command: "C:\\bin\\muse.EXE", args: [] });
  assert.deepEqual(museLaunch("C:\\Program Files\\m\\muse.cmd", env, only("C:\\Program Files\\m\\muse.cmd")).args, ["/d", "/c", "@", "C:\\Program Files\\m\\muse.cmd"]);
  assert.deepEqual(museLaunch("muse", env, only("nothing")), { command: "muse", args: [] }, "unresolved: let the spawn report it");
  assert.deepEqual(museLaunch("muse", env, { platform: "darwin" }), { command: "muse", args: [] });
});

test("verbatim paths for Windows turn roots", () => {
  assert.equal(verbatimPath("C:\\work\\p"), "\\\\?\\C:\\work\\p");
  assert.equal(verbatimPath("\\\\srv\\share\\p"), "\\\\?\\UNC\\srv\\share\\p");
  assert.equal(verbatimPath("\\\\?\\C:\\p"), "\\\\?\\C:\\p");
});

test("workspace roots are compared as directories, not as platform spellings", () => {
  const same = (recorded, actual, platform) => assert.equal(sameWorkspaceRoot(recorded, actual, { platform }), true, `${recorded} and ${actual} on ${platform}`);
  const differ = (recorded, actual, platform) => assert.equal(sameWorkspaceRoot(recorded, actual, { platform }), false, `${recorded} and ${actual} on ${platform}`);
  // One directory: the recorded POSIX spelling, the family's verbatim Windows spelling, separators and case.
  same("/work/project", "/work/project", "linux");
  same("/work/project/", "/work/project", "linux");
  same("/work/project", verbatimPath("C:\\work\\project"), "win32");
  same("/work/project", "\\\\?\\C:\\work\\project", "win32");
  same("/work/project", "\\work\\project", "win32");
  same("/work/project", "/Work/Project", "win32");
  // A different directory still differs on every platform, so the comparison never passes vacuously.
  for (const platform of ["darwin", "linux", "win32"]) {
    differ("/work/project", "/work/other", platform);
    differ("/work/project", "/work/project/nested", platform);
    differ("/work/one", "C:\\work\\two", platform);
    differ("/work/project", "", platform);
    differ("/work/project", undefined, platform);
  }
  differ("/work/project", "/Work/Project", "linux"); // case is significant on POSIX
  differ("C:\\work\\one", "D:\\work\\one", "win32"); // both name a drive: the drive is part of the directory
});

