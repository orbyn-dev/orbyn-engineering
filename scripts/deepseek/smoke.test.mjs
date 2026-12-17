// Tests for the ACP smoke client and the pin verifier. The ACP server here is a
// scripted fixture that speaks the protocol hand-written; it is not DeepSeek
// Harness and no model turn is real.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { runAcpSmoke, parseSmokeArgs } from "./acp-smoke.mjs";
import { verifySource } from "./verify-pin.mjs";
import { readPin, sha256Bytes, sha256File } from "./lib.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const PIN_PATH = join(here, "..", "..", "scripts", "deepseek-pin.json");

const FAKE_SERVER = `import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createInterface } from "node:readline";

const here = dirname(fileURLToPath(import.meta.url));
writeFileSync(join(here, "env-observation.json"), JSON.stringify({
  PATH: process.env.PATH,
  HOME: process.env.HOME,
  DSH_HOME: process.env.DSH_HOME,
  DSH_PERMISSION_MODE: process.env.DSH_PERMISSION_MODE,
  args: process.argv.slice(2),
  cwd: process.cwd(),
  pathEntries: (process.env.PATH ?? "").split(process.platform === "win32" ? ";" : ":"),
}));
const active = new Map();
const persisted = new Map();
let created = 0;
const capabilities = JSON.parse(process.env.FAKE_SERVER_CAPABILITIES ?? "{}");
const lines = createInterface({ input: process.stdin });
const send = (frame) => process.stdout.write(JSON.stringify(frame) + "\\n");
lines.on("line", (line) => {
  const frame = JSON.parse(line);
  if (frame.id === undefined) return;
  const respond = (result) => send({ jsonrpc: "2.0", id: frame.id, result });
  if (frame.method === "initialize") {
    return respond({ protocolVersion: 1, agentInfo: { name: "fake-acp", version: "0.0.0" },
      agentCapabilities: { sessionCapabilities: { list: {}, resume: {}, close: {}, ...capabilities }, mcpCapabilities: { http: true }, promptCapabilities: { image: false } },
      authMethods: [] });
  }
  if (frame.method === "session/list") return respond({ sessions: [...persisted.values()].map((entry) => ({ sessionId: entry.id, cwd: entry.cwd })) });
  if (frame.method === "session/new") {
    created += 1;
    const id = "fake-" + created;
    active.set(id, { id, cwd: frame.params.cwd });
    return respond({ sessionId: id, configOptions: [] });
  }
  if (frame.method === "session/resume") {
    const entry = persisted.get(frame.params.sessionId);
    if (!entry) return send({ jsonrpc: "2.0", id: frame.id, error: { code: -32602, message: "unknown session" } });
    persisted.delete(entry.id);
    active.set(entry.id, entry);
    return respond({ configOptions: [] });
  }
  if (frame.method === "session/close") {
    const id = frame.params.sessionId;
    const entry = active.get(id);
    active.delete(id);
    if (entry) persisted.set(id, entry);
    return respond({});
  }
  if (frame.method === "session/prompt") {
    send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: frame.params.sessionId, update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "fixture reply" } } } });
    return respond({ stopReason: "end_turn", usage: { inputTokens: 1, outputTokens: 1 } });
  }
  respond({});
});
lines.on("close", () => process.exit(0));
`;

function fakeServer(dir) {
  const path = join(dir, "fake-acp.mjs");
  writeFileSync(path, FAKE_SERVER);
  return path;
}

test("a packaged-entry smoke boots in a clean environment and reads the offline ACP surface", async () => {
  const dir = mkdtempSync(join(tmpdir(), "deepseek-smoke-test-"));
  try {
    const server = fakeServer(dir);
    const report = await runAcpSmoke({
      mode: "packaged-entry",
      command: process.execPath,
      args: [server, "--profile", "acp"],
      dataDir: join(dir, "data"),
      exerciseSessions: true,
      timeoutMs: 20_000,
    });
    assert.equal(report.passed, true);
    assert.equal(report.initialize.protocolVersion, 1);
    assert.deepEqual(report.initialize.capabilities, { list: true, resume: true, close: true, loadSession: false, mcpHttp: true, imagePrompts: false });
    assert.equal(report.sessionList.count, 0);
    assert.match(report.sessionNew.sessionId, /^fake-/);
    // A closed session is persisted and listed; an active one is not.
    assert.deepEqual(report.sessionListAfterClose, [report.sessionNew.sessionId]);
    assert.equal(report.sessionResume.sessionId, report.sessionNew.sessionId);
    assert.equal(report.exit.code, 0);
    const observed = JSON.parse(readFileSync(join(dir, "env-observation.json"), "utf8"));
    assert.equal(observed.DSH_PERMISSION_MODE, "workspace-write");
    assert.equal(observed.DSH_HOME, join(dir, "data", "deepseek", "dsh-home"));
    assert.notEqual(observed.HOME, process.env.HOME, "the user's home must not leak into the runtime");
    assert.equal(observed.pathEntries.length, 1, "the clean PATH holds only the isolated empty folder");
    assert.match(observed.pathEntries[0], /empty-bin$/);
    assert.deepEqual(observed.args, ["--profile", "acp"]);
    assert.ok(!observed.PATH.includes("/usr/bin") && !observed.PATH.includes("/bin"), observed.PATH);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a missing session capability fails the smoke with the missing name", async () => {
  const dir = mkdtempSync(join(tmpdir(), "deepseek-smoke-test-"));
  try {
    const server = fakeServer(dir);
    const lacking = join(dir, "fake-acp-lacking.mjs");
    writeFileSync(lacking, FAKE_SERVER.replace("sessionCapabilities: { list: {}, resume: {}, close: {}, ...capabilities }", "sessionCapabilities: { list: {}, resume: {} }"));
    await assert.rejects(
      runAcpSmoke({ mode: "packaged-entry", command: process.execPath, args: [lacking, "--profile", "acp"], dataDir: join(dir, "data"), timeoutMs: 20_000 }),
      /did not advertise session close/,
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a live prompt only runs with explicit acknowledgement and records stopReason and usage", async () => {
  const dir = mkdtempSync(join(tmpdir(), "deepseek-smoke-test-"));
  try {
    const server = fakeServer(dir);
    assert.throws(() => parseSmokeArgs(["--command", process.execPath, "--checkout", dir, "--data-dir", join(dir, "d"), "--prompt", "hi"]), /acknowledge-live-turn/);
    const report = await runAcpSmoke({
      mode: "packaged-entry",
      command: process.execPath,
      args: [server, "--profile", "acp"],
      dataDir: join(dir, "data"),
      prompt: "fixture prompt (no model is called)",
      acknowledgeLiveTurn: true,
      timeoutMs: 20_000,
    });
    assert.equal(report.liveTurn.stopReason, "end_turn");
    assert.deepEqual(report.liveTurn.usage, { inputTokens: 1, outputTokens: 1 });
    assert.deepEqual(report.liveTurn.updateMethods, ["session/update"]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("smoke arguments require absolute packaged paths and a data folder", () => {
  assert.throws(() => parseSmokeArgs(["--node", "node", "--entry", "/x", "--data-dir", "/d"]), /absolute/);
  assert.throws(() => parseSmokeArgs(["--node", "/n", "--entry", "/x"]), /data-dir/);
  const parsed = parseSmokeArgs(["--node", "/n", "--entry", "/e", "--data-dir", "/d"]);
  assert.deepEqual(parsed.args, ["/e", "--profile", "acp"]);
  assert.equal(parsed.command, "/n");
});

function gitAvailable() {
  try {
    execFileSync("git", ["--version"], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
}

test("the pin verifier accepts a matching clean clone and refuses drift", (t) => {
  if (!gitAvailable()) {
    t.skip("git is not installed");
    return;
  }
  const dir = mkdtempSync(join(tmpdir(), "deepseek-pin-test-"));
  try {
    const clone = join(dir, "clone");
    mkdirSync(join(clone, "apps", "cli"), { recursive: true });
    const files = {
      "package.json": JSON.stringify({ version: "0.3.0-rc.2", packageManager: "pnpm@11.28.5", engines: { node: "^24.22.3 || >=26.13.1" } }) + "\n",
      "apps/cli/package.json": JSON.stringify({ name: "@deepseek-ai/dsh", version: "0.3.0-rc.2" }) + "\n",
      "pnpm-lock.yaml": "lockfileVersion: '9.0'\n",
      LICENSE: "MIT License\n",
      "THIRD_PARTY_NOTICES.md": "# notices\n",
      "README.md": "fixture\n",
    };
    for (const [path, text] of Object.entries(files)) writeFileSync(join(clone, ...path.split("/")), text);
    const git = (...args) => execFileSync("git", ["-C", clone, ...args], { encoding: "utf8" }).trim();
    git("init", "-q");
    git("config", "user.email", "test@example.invalid");
    git("config", "user.name", "Fixture");
    git("add", "-A");
    git("commit", "-qm", "fixture");
    const commit = git("rev-parse", "HEAD");
    git("tag", "dsh-v0.3.0-rc.2");
    const pin = {
      tag: "dsh-v0.3.0-rc.2",
      commit,
      version: "0.3.0-rc.2",
      source: { archivePrefix: `deepseek-harness-${commit}/`, bytes: 0, sha256: "" },
      lockfile: { path: "pnpm-lock.yaml", sha256: sha256File(join(clone, "pnpm-lock.yaml")) },
      licenseFile: { path: "LICENSE", sha256: sha256File(join(clone, "LICENSE")) },
      noticesFile: { path: "THIRD_PARTY_NOTICES.md", sha256: sha256File(join(clone, "THIRD_PARTY_NOTICES.md")) },
      toolchain: { node: { engines: "^24.22.3 || >=26.13.1", build: "26.13.1" }, pnpm: { packageManager: "pnpm@11.28.5", build: "11.28.5" } },
      patches: [],
    };
    const archive = execFileSync("git", ["-C", clone, "archive", "--format=tar.gz", `--prefix=${pin.source.archivePrefix}`, commit], { maxBuffer: 64 * 1024 * 1024 });
    pin.source.bytes = archive.length;
    pin.source.sha256 = sha256Bytes(archive);
    const report = verifySource(clone, pin);
    assert.equal(report.commit, commit);
    assert.equal(report.tag, "dsh-v0.3.0-rc.2");
    assert.equal(report.sourceArchive, pin.source.sha256);

    // A dirty tree or a changed lockfile is refused.
    writeFileSync(join(clone, "README.md"), "changed\n");
    assert.throws(() => verifySource(clone, pin), /uncommitted changes/);
    git("checkout", "--", "README.md");
    const drifted = { ...pin, lockfile: { ...pin.lockfile, sha256: "0".repeat(64) } };
    assert.throws(() => verifySource(clone, drifted), /pnpm-lock\.yaml is/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("the repository pin parses with its active candidate", () => {
  const { active, name } = readPin(PIN_PATH);
  assert.equal(name, "candidate");
  assert.equal(active.tag, "dsh-v0.3.0-rc.3");
});
