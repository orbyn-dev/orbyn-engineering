import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { discoverCursorSkills, loadWorkspaceMcpServers, parseJsonc } from "../../src/families/cursor/helpers.mjs";
import { replayCursorSdk } from "./replayCursor.mjs";
import { boot, fixture, openOptions, openSession, promptOf, transcript } from "./cursorHelpers.mjs";

test("simple: open, one turn, session id, ordered frames, exactly one runDone", async () => {
  const replay = replayCursorSdk(fixture("simple"));
  const h = boot(replay.sdk);
  const opened = await openSession(h, "simple");
  assert.equal(opened.engineSessionId, "agent-8f8933e5-b50d-4c9b-aaf3-5bd1fadda6f6");
  const { id, response } = await h.call("send", { sessionId: "s", message: promptOf("simple"), options: { model: { id: "composer-2.5" }, mode: "agent" } });
  assert.equal(response.ok, true);
  assert.equal(response.result.runId, "run-42618f51-5137-4daa-8d57-c514aeed4187");
  assert.equal(response.result.engineSessionId, opened.engineSessionId);
  const done = await h.next((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.ok, true);
  assert.equal(done.result.reason, "completed");
  assert.equal(done.result.threadDisposition, "reusable");
  assert.equal(done.result.usage.totalTokens > 0, true);
  const mine = h.all.filter((f) => f.sendId === id || f.id === id);
  assert.equal(mine[0].type, "response", "the response precedes every delta");
  assert.equal(mine.at(-1).type, "runDone", "runDone is last");
  assert.equal(mine.filter((f) => f.type === "runDone").length, 1);
  const updates = mine.filter((f) => f.type === "delta").map((f) => f.update.type);
  assert.ok(updates.includes("text-delta") && updates.includes("thinking-delta"), "SDK updates pass through");
  assert.equal(h.all.some((f) => f.type === "permission" || f.type === "question"), false, "Cursor has no approvals");
});

test("deltas are the SDK update, untouched, in order", async () => {
  const replay = replayCursorSdk(fixture("tool_call_read_only"));
  const h = boot(replay.sdk);
  await openSession(h, "tool_call_read_only");
  const { id } = await h.call("send", { sessionId: "s", message: promptOf("tool_call_read_only"), options: { model: { id: "composer-2.5" }, mode: "agent" } });
  await h.next((f) => f.type === "runDone" && f.sendId === id);
  const recorded = transcript("tool_call_read_only").filter((l) => l.frame?.type === "interaction.update").map((l) => l.frame.update);
  const got = h.all.filter((f) => f.type === "delta" && f.sendId === id).map((f) => f.update);
  assert.deepEqual(got, recorded);
  assert.ok(got.some((u) => u.type === "tool-call-started"));
});

test("multi_turn: two sends on one agent, two runDone", async () => {
  const replay = replayCursorSdk(fixture("multi_turn"));
  const h = boot(replay.sdk);
  await openSession(h, "multi_turn");
  const prompts = transcript("multi_turn").filter((l) => l.frame?.type === "run.start").map((l) => l.frame.message);
  assert.equal(prompts.length, 2);
  for (const p of prompts) {
    const { id } = await h.call("send", { sessionId: "s", message: p, options: { model: { id: "composer-2.5" }, mode: "agent" } });
    const done = await h.next((f) => f.type === "runDone" && f.sendId === id);
    assert.equal(done.result.reason, "completed");
  }
  assert.equal(replay.calls.opens.length, 1, "one agent for the session");
});

test("closeSession closes the agent; resume reopens it by engineSessionId", async () => {
  const replay = replayCursorSdk(fixture("provider_thread_resume"));
  const h = boot(replay.sdk);
  const opened = await openSession(h, "provider_thread_resume");
  const prompts = transcript("provider_thread_resume").filter((l) => l.frame?.type === "run.start").map((l) => l.frame.message);
  const sendOpts = { model: { id: "composer-2.5" }, mode: "agent" };
  const first = await h.call("send", { sessionId: "s", message: prompts[0], options: sendOpts });
  await h.next((f) => f.type === "runDone" && f.sendId === first.id);
  assert.equal((await h.call("closeSession", { sessionId: "s" })).response.ok, true);
  assert.deepEqual(replay.calls.closes, [opened.engineSessionId]);
  const resumed = await h.call("open", { operation: "resume", sessionId: "s", engineSessionId: opened.engineSessionId, cwd: "/tmp/cursor-work", options: openOptions("provider_thread_resume") });
  assert.equal(resumed.response.result.engineSessionId, opened.engineSessionId);
  const second = await h.call("send", { sessionId: "s", message: prompts[1], options: sendOpts });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === second.id);
  assert.equal(done.result.reason, "completed");
});

test("steer reaches run.steer; complete_delivered is accepted", async () => {
  const replay = replayCursorSdk(fixture("message_steering"));
  const h = boot(replay.sdk);
  await openSession(h, "message_steering");
  const { id } = await h.call("send", { sessionId: "s", message: promptOf("message_steering"), options: { model: { id: "composer-2.5" }, mode: "agent" } });
  await h.next((f) => f.type === "delta" && f.sendId === id);
  const steerText = transcript("message_steering").find((l) => l.frame?.type === "run.steer").frame.text;
  const { response } = await h.call("steer", { sendId: id, messageId: "m-1", text: steerText });
  assert.deepEqual(response.result, { outcome: "accepted", messageId: "m-1" });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "completed");
  assert.deepEqual(replay.calls.steers, [steerText]);
});

test("cancel calls run.cancel and the run ends once as cancelled", async () => {
  const replay = replayCursorSdk(fixture("turn_interrupt_mid_tool"));
  const h = boot(replay.sdk);
  await openSession(h, "turn_interrupt_mid_tool");
  const { id } = await h.call("send", { sessionId: "s", message: promptOf("turn_interrupt_mid_tool"), options: { model: { id: "composer-2.5" }, mode: "agent" } });
  await h.next((f) => f.type === "delta" && f.update.type === "tool-call-started");
  const { response } = await h.call("cancel", { sendId: id });
  assert.deepEqual(response.result, { cancelled: true });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === id);
  assert.equal(done.result.reason, "cancelled");
  await h.call("closeSession", { sessionId: "s" });
  assert.equal(replay.calls.cancels, 1);
  assert.equal(replay.calls.closes.length, 1);
  assert.equal(replay.done(), true, "the whole transcript was consumed");
  assert.equal(h.all.filter((f) => f.type === "runDone").length, 1);
});

// More T3 recordings, replayed whole: every outbound SDK call is asserted by the replay, every recorded
// update comes back as a delta in order, and each send ends with exactly one runDone.
for (const name of ["proposed_plan", "queued_turn", "skill_invocation", "subagent", "todo_list"]) {
  test(`${name}: the recorded transcript replays to completion`, async () => {
    const replay = replayCursorSdk(fixture(name));
    const h = boot(replay.sdk);
    await openSession(h, name);
    const sends = transcript(name).filter((l) => l.frame?.type === "run.start").map((l) => l.frame);
    const recorded = transcript(name).filter((l) => l.frame?.type === "interaction.update").map((l) => l.frame.update);
    let done;
    for (const f of sends) {
      const { id, response } = await h.call("send", { sessionId: "s", message: f.message, options: { model: f.options.model, mode: f.options.mode } });
      assert.equal(response.ok, true, JSON.stringify(response));
      done = await h.next((x) => x.type === "runDone" && x.sendId === id);
      assert.equal(done.result.reason, "completed");
      assert.equal(done.result.usage.totalTokens > 0, true);
    }
    assert.deepEqual(h.all.filter((x) => x.type === "delta").map((x) => x.update), recorded);
    assert.equal(h.all.filter((x) => x.type === "runDone").length, sends.length);
    assert.equal(h.all.some((x) => x.type === "permission" || x.type === "question"), false);
    await h.call("closeSession", { sessionId: "s" });
  });
}


// --- main.mjs: the family is enabled by default unless opted out, and the SDK is never a dependency ---

const main = fileURLToPath(new URL("../../src/main.mjs", import.meta.url));
function startMain(env) {
  const base = { ...process.env };
  delete base.ORBYN_ENGINE_HOST_CURSOR;
  return spawn(process.execPath, [main, "cursor"], { env: { ...base, ...env }, stdio: ["pipe", "pipe", "pipe"] });
}
const lineOf = (child) => new Promise((resolve) => createInterface({ input: child.stdout }).once("line", resolve));
const exited = (child) => new Promise((resolve) => child.once("exit", (code) => resolve(code)));

test("when ORBYN_ENGINE_HOST_CURSOR is 0 or false the family is unknown and the host exits 2", async () => {
  for (const flag of ["0", "false"]) {
    const child = startMain({ ORBYN_ENGINE_HOST_CURSOR: flag });
    let err = "";
    child.stderr.on("data", (d) => (err += d));
    assert.equal(await exited(child), 2, flag);
    assert.match(err, /unknown family: cursor/, flag);
  }
});

test("by default (unset, empty, or 1) the host says hello, and a missing SDK fails open with a plain message", async () => {
  for (const flag of [undefined, "", "1"]) {
    const child = startMain({
      ...(flag === undefined ? {} : { ORBYN_ENGINE_HOST_CURSOR: flag }),
      ORBYN_CURSOR_SDK_MODULE: "/nonexistent/cursor-sdk.mjs",
    });
    const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
    const hello = JSON.parse((await lines.next()).value);
    assert.equal(hello.family, "cursor");
    child.stdin.write(`${JSON.stringify({ id: 1, type: "init", protocol: 1 })}\n`);
    assert.equal(JSON.parse((await lines.next()).value).ok, true);
    child.stdin.write(`${JSON.stringify({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: process.cwd(), options: {} })}\n`);
    const res = JSON.parse((await lines.next()).value);
    assert.equal(res.ok, false);
    assert.equal(res.error.cause.message, "The Cursor SDK is not available in this build.");
    assert.equal(res.error.cause.kind, "unsupported");
    child.stdin.end();
    assert.equal(await exited(child), 0);
  }
});

test("@cursor/sdk is an exact-pinned dependency and stays out of the single-file bundle", () => {
  const pkg = JSON.parse(readFileSync(new URL("../../package.json", import.meta.url), "utf8"));
  assert.match(pkg.dependencies["@cursor/sdk"], /^\d+\.\d+\.\d+$/);
  for (const key of ["devDependencies", "optionalDependencies", "peerDependencies"]) {
    assert.equal(Object.keys(pkg[key] ?? {}).includes("@cursor/sdk"), false, key);
  }
  const build = readFileSync(new URL("../../scripts/build-sea.mjs", import.meta.url), "utf8");
  assert.match(build, /external:\s*\[[^\]]*"@cursor\/sdk"/);
});

test("early cancel during send startup handles waitPromise rejections without unhandledRejection", async () => {
  let releaseSend;
  const sdk = {
    Agent: class {
      constructor() { this.agentId = "cur-early-cancel"; }
      static async create() { return new this(); }
      send() {
        return new Promise((resolve) => {
          releaseSend = () => resolve({
            id: "run-early-cancel",
            wait: () => Promise.reject(new Error("sdk wait failed after cancel")),
            cancel: async () => {},
          });
        });
      }
      async close() {}
    },
  };
  const unhandled = [];
  const onUnhandled = (reason) => unhandled.push(reason);
  process.on("unhandledRejection", onUnhandled);
  try {
    const h = boot(sdk);
    await h.ready;
    await h.call("open", { operation: "create", sessionId: "s", cwd: "/w", options: { runtimeMode: "supervised" } });
    const sendPromise = h.call("send", { sessionId: "s", message: "hello" });
    await Promise.resolve();
    const cancelRes = await h.call("cancel", { sendId: 3 });
    assert.equal(cancelRes.response.ok, true);
    releaseSend();
    const sendRes = await sendPromise;
    assert.equal(sendRes.response.ok, false);
    assert.equal(sendRes.response.error.cause.kind, "cancelled");
    await new Promise((r) => setImmediate(r));
    assert.deepEqual(unhandled, []);
  } finally {
    process.off("unhandledRejection", onUnhandled);
  }
});

test("parseJsonc strips comments and trailing commas while preserving ,} and ,] inside strings", () => {
  const input = `{
    // line comment
    "obj": "keep,}",
    "arr": ["keep, ]", "esc\\",}", /* block */],
  }`;
  assert.deepEqual(parseJsonc(input), { obj: "keep,}", arr: ["keep, ]", 'esc",}'] });
});

test("empty HOME falls back to USERPROFILE in loadWorkspaceMcpServers and discoverCursorSkills", async () => {
  const base = mkdtempSync(join(tmpdir(), "cursor-home-fallback-"));
  try {
    const projectDir = join(base, "project");
    const userHome = join(base, "user-home");
    mkdirSync(join(projectDir, ".cursor"), { recursive: true });
    mkdirSync(join(userHome, ".cursor", "skills", "fallback-skill"), { recursive: true });
    writeFileSync(
      join(userHome, ".cursor", "mcp.json"),
      JSON.stringify({ mcpServers: { fromUser: { command: "${workspaceFolder}/bin/srv" } } }),
    );
    writeFileSync(
      join(userHome, ".cursor", "skills", "fallback-skill", "SKILL.md"),
      "---\nname: Fallback Skill\ndescription: discovered via USERPROFILE\n---\n",
    );

    const servers = await loadWorkspaceMcpServers({
      cwd: projectDir,
      env: { HOME: "   ", USERPROFILE: userHome },
      includeProject: false,
      resolveGitRoot: async (d) => d,
    });
    assert.ok(servers.fromUser, "expected user MCP server from USERPROFILE when HOME is blank");
    assert.equal(servers.fromUser.command, `${projectDir}/bin/srv`);

    const skills = await discoverCursorSkills({
      env: { HOME: "", USERPROFILE: userHome },
    });
    assert.ok(skills.some((s) => s.name === "fallback-skill"), "expected user skill from USERPROFILE when HOME is empty");
  } finally {
    rmSync(base, { recursive: true, force: true });
  }
});

