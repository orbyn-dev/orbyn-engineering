import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { existsSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PassThrough } from "node:stream";
import { test } from "node:test";
import { spawnServer } from "../../src/families/opencode.mjs";

// spawnServer is the one place that runs a real child process for OpenCode. These tests start a
// stand-in program (node running a small script) that prints what `opencode serve` prints, so the
// startup banner, the exit paths and stop() run for real without an OpenCode install.

const dir = mkdtempSync(join(tmpdir(), "oc-server-"));
let n = 0;
function standIn(body) {
  const file = join(dir, `server${n++}.mjs`);
  writeFileSync(file, body);
  return { command: process.execPath, args: [file], env: { PATH: process.env.PATH, MARK: "marked" }, cwd: dir };
}
const idle = "setInterval(() => {}, 1000);";

test("spawnServer: resolves with the URL from the listening banner and stop ends the process", async () => {
  const server = await spawnServer(standIn(`console.log("opencode server listening on http://127.0.0.1:4321"); ${idle}`));
  assert.equal(server.url, "http://127.0.0.1:4321");
  server.stop();
  await server.exited;
});

test("spawnServer: a banner split across chunks and an IPv6 address still resolve", async () => {
  const server = await spawnServer(
    standIn(`process.stdout.write("starting\\nserver list"); setTimeout(() => process.stdout.write("ening on http://[::1]:5000\\n"), 50); ${idle}`),
  );
  assert.equal(server.url, "http://[::1]:5000");
  server.stop();
  await server.exited;
});

test("spawnServer: a colored banner does not leak escape codes into the URL", async () => {
  const server = await spawnServer(
    standIn(`console.log("\\u001b[32mopencode server listening on http://127.0.0.1:4321\\u001b[0m"); ${idle}`),
  );
  assert.equal(server.url, "http://127.0.0.1:4321");
  server.stop();
  await server.exited;
});

test("spawnServer: gets exactly the environment and folder it is given", async () => {
  const server = await spawnServer(
    standIn(`import { basename } from "node:path"; console.log("server listening on http://127.0.0.1:1/" + process.env.MARK + "/" + (process.env.HOME ?? "nohome") + "/" + basename(process.cwd())); ${idle}`),
  );
  assert.match(server.url, /^http:\/\/127\.0\.0\.1:1\/marked\/nohome\/oc-server-/);
  server.stop();
  await server.exited;
});

test("spawnServer: a process that exits before it listens is a plain error", async () => {
  await assert.rejects(spawnServer(standIn(`console.log("no banner"); process.exit(1);`)), /stopped before it was ready/);
});

test("spawnServer: a missing program rejects with ENOENT for the host to name", async () => {
  await assert.rejects(spawnServer({ command: join(dir, "no-such-opencode"), args: [], env: {}, cwd: dir }), (e) => e.code === "ENOENT");
});

test("spawnServer: stop is safe to call again after the process has gone", async () => {
  const server = await spawnServer(standIn(`console.log("server listening on http://127.0.0.1:9"); ${idle}`));
  server.stop();
  await server.exited;
  server.stop();
});

test("spawnServer: detaches its stdout startup listener once the server URL is found", async () => {
  const child = new EventEmitter();
  child.stdout = new PassThrough();
  child.stderr = new PassThrough();
  child.kill = () => {
    child.emit("exit", 0, null);
    return true;
  };
  const fakeSpawn = () => {
    queueMicrotask(() => child.stdout.write("opencode server listening on http://127.0.0.1:4321\n"));
    return child;
  };
  const server = await spawnServer({ command: "opencode", args: ["serve"], env: {}, cwd: dir, spawn: fakeSpawn });
  assert.equal(server.url, "http://127.0.0.1:4321");
  assert.equal(child.stdout.listenerCount("data"), 0, "startup stdout listener must be removed after URL resolves");
  server.stop();
  await server.exited;
});

// The one test that runs the real program. It needs the OpenCode desktop app's bundled CLI (or the
// path in ORBYN_OPENCODE_CLI), runs in an empty HOME so no login of the person's is read, and is
// skipped where that program is not installed.
const realCli = process.env.ORBYN_OPENCODE_CLI ?? "/Applications/OpenCode.app/Contents/Resources/opencode-cli";

test("spawnServer: the real opencode serve prints a banner the launcher reads, and the password it was given is enforced", { skip: !existsSync(realCli) && "OpenCode CLI not installed" }, async () => {
  const home = mkdtempSync(join(tmpdir(), "oc-real-home-"));
  const server = await spawnServer({
    command: realCli,
    args: ["serve", "--hostname=127.0.0.1", "--port=0"],
    env: { PATH: "/usr/bin:/bin", HOME: home, OPENCODE_PASSWORD: "stand-in-test-password" },
    cwd: home,
  });
  try {
    assert.match(server.url, /^http:\/\/127\.0\.0\.1:\d+$/);
    const anonymous = await fetch(`${server.url}/api/server`);
    assert.equal(anonymous.status, 401, "a request without the password is refused");
    const basic = `Basic ${Buffer.from("opencode:stand-in-test-password").toString("base64")}`;
    const signedIn = await fetch(`${server.url}/api/server`, { headers: { Authorization: basic } });
    assert.notEqual(signedIn.status, 401, "the password from OPENCODE_PASSWORD is accepted");
  } finally {
    server.stop();
    await server.exited;
  }
});
