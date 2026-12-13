import assert from "node:assert/strict";
import { PassThrough } from "node:stream";
import { createInterface } from "node:readline";
import { test } from "node:test";
import { runHost } from "../src/host.mjs";
import { opencodeFamily } from "../src/families/opencode.mjs";
import { claudeFamily } from "../src/families/claude.mjs";
import { codexFamily } from "../src/families/codex.mjs";
import { cursorFamily } from "../src/families/cursor.mjs";
import { piFamily } from "../src/families/pi.mjs";
import { acpFamily } from "../src/families/acp.mjs";

function startHost(family) {
  const input = new PassThrough();
  const output = new PassThrough();
  const frames = [];
  const waiters = [];
  createInterface({ input: output }).on("line", (line) => {
    frames.push(JSON.parse(line));
    for (const w of [...waiters]) w();
  });
  runHost({ family, input, output });
  const next = (pred) =>
    new Promise((resolve) => {
      const check = () => {
        const i = frames.findIndex(pred);
        if (i < 0) return false;
        const [f] = frames.splice(i, 1);
        waiters.splice(waiters.indexOf(check), 1);
        resolve(f);
        return true;
      };
      waiters.push(check);
      check();
    });
  const send = (f) => input.write(`${JSON.stringify(f)}\n`);
  const close = () => input.end();
  return { next, send, close, frames };
}

test("6-family background capability matrix is declared honestly", async () => {
  const families = [
    {
      name: "opencode",
      family: opencodeFamily({ loadSdk: async () => ({ createOpencodeClient: () => ({}) }) }),
      report: true,
      hold: true,
      stop: true,
    },
    {
      name: "claude",
      family: claudeFamily({ loadSdk: async () => ({}) }),
      report: true,
      hold: false,
      stop: true,
    },
    {
      name: "codex",
      family: codexFamily({}),
      report: true,
      hold: false,
      stop: false,
    },
    {
      name: "cursor",
      family: cursorFamily({ loadSdk: async () => ({}) }),
      report: false,
      hold: false,
      stop: false,
    },
    {
      name: "pi",
      family: piFamily({}),
      report: false,
      hold: false,
      stop: false,
    },
    {
      name: "acp",
      family: acpFamily({}),
      report: false,
      hold: false,
      stop: false,
    },
  ];

  for (const spec of families) {
    const h = startHost(spec.family);
    const hello = await h.next((f) => f.type === "hello");
    assert.equal(hello.family, spec.name);
    assert.equal(
      hello.capabilities.includes("backgroundReport"),
      spec.report,
      `${spec.name} backgroundReport`,
    );
    assert.equal(
      hello.capabilities.includes("backgroundHold"),
      spec.hold,
      `${spec.name} backgroundHold`,
    );
    assert.equal(
      hello.capabilities.includes("stopTask"),
      spec.stop,
      `${spec.name} stopTask`,
    );
    h.close();
  }
});

test("opencode: shellStarted includes cwd and closeSession defers teardown until last background shell ends", async () => {
  let emitEvent;
  let stoppedServers = 0;
  const removedShells = [];
  const fakeClient = {
    server: {
      info: async () => ({ version: "2.0.18" }),
    },
    session: {
      create: async () => ({ id: "ses_bg_1", data: { id: "ses_bg_1" } }),
      prompt: async () => ({ id: "msg_1", data: { id: "msg_1" } }),
      interrupt: async () => ({ interrupted: true }),
      permission: { set: async () => ({}) },
    },
    shell: {
      remove: async (args) => {
        removedShells.push(args);
        emitEvent({ type: "shell.deleted", data: { id: args.id } });
      },
    },
    event: {
      subscribe: () => ({
        [Symbol.asyncIterator]() {
          const queue = [{ type: "server.connected" }];
          let resolveWait;
          emitEvent = (ev) => {
            if (resolveWait) {
              const r = resolveWait;
              resolveWait = null;
              r({ value: ev, done: false });
            } else {
              queue.push(ev);
            }
          };
          return {
            next() {
              if (queue.length > 0) return Promise.resolve({ value: queue.shift(), done: false });
              return new Promise((resolve) => {
                resolveWait = resolve;
              });
            },
          };
        },
      }),
    },
  };

  const h = startHost(
    opencodeFamily({
      loadSdk: async () => ({ OpenCode: { make: () => fakeClient } }),
      launch: async () => ({
        url: "http://127.0.0.1:1234",
        password: "pw",
        exited: new Promise(() => {}),
        stop: () => {
          stoppedServers++;
        },
      }),
    }),
  );

  await h.next((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1, instance: "opencode-bg" });
  assert.equal((await h.next((f) => f.id === 1)).ok, true);

  h.send({ id: 2, type: "open", operation: "create", sessionId: "s1", cwd: "/repo", options: {} });
  assert.equal((await h.next((f) => f.id === 2)).ok, true);

  h.send({ id: 3, type: "send", sessionId: "s1", message: "run background cargo test" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);

  // Link tool call and create shell with cwd.
  emitEvent({
    type: "session.tool.progress",
    data: { sessionID: "ses_bg_1", id: "call_1", metadata: { shellID: "sh_1" } },
  });
  emitEvent({
    type: "shell.created",
    data: {
      info: {
        id: "sh_1",
        command: "cargo test -p orbyn-core",
        cwd: "/repo/crates",
        metadata: { sessionID: "ses_bg_1" },
      },
    },
  });

  const started = await h.next((f) => f.type === "background" && f.event.type === "started");
  assert.equal(started.event.id, "sh_1");
  assert.equal(started.event.toolCallId, "call_1");
  assert.equal(started.event.kind, "shell");
  assert.equal(started.event.command, "cargo test -p orbyn-core");
  assert.equal(started.event.cwd, "/repo/crates");

  // Run finishes while shell is still running.
  emitEvent({ type: "session.execution.succeeded", data: { sessionID: "ses_bg_1" } });
  const done = await h.next((f) => f.type === "runDone" && f.sendId === 3);
  assert.equal(done.ok, true);

  // closeSession is deferred while sh_1 is open; server must NOT stop yet.
  h.send({ id: 4, type: "closeSession", sessionId: "s1" });
  assert.equal((await h.next((f) => f.id === 4)).ok, true);
  assert.equal(stoppedServers, 0, "server stays alive while background shell is open");

  // stopTask still reaches the deferred session and removes the shell.
  h.send({ id: 5, type: "stopTask", sessionId: "s1", taskId: "sh_1" });
  const stopRes = await h.next((f) => f.id === 5);
  assert.equal(stopRes.ok, true);
  assert.deepEqual(stopRes.result, { stopped: true });
  assert.equal(removedShells.length, 1);
  assert.equal(removedShells[0].id, "sh_1");

  const ended = await h.next((f) => f.type === "background" && f.event.type === "ended");
  assert.equal(ended.event.id, "sh_1");
  assert.equal(ended.event.status, "killed");

  // Once the last open task ended, deferred closeSession cleans up and stops the server.
  assert.equal(stoppedServers, 1, "server stops after last deferred background task ends");
  h.close();
});

test("claude: task_started enriches command/description/cwd, stopTask forwards, and closeSession emits killed for open tasks", async () => {
  const stoppedTasks = [];
  let pushMsg;
  const sdk = {
    query: () => {
      const queue = [];
      let resolveWait;
      pushMsg = (msg) => {
        if (resolveWait) {
          const r = resolveWait;
          resolveWait = null;
          r({ value: msg, done: false });
        } else {
          queue.push(msg);
        }
      };
      return {
        stopTask: async (taskId) => {
          stoppedTasks.push(taskId);
        },
        close: () => {},
        [Symbol.asyncIterator]() {
          return {
            next() {
              if (queue.length > 0) return Promise.resolve({ value: queue.shift(), done: false });
              return new Promise((resolve) => {
                resolveWait = resolve;
              });
            },
          };
        },
      };
    },
  };

  const h = startHost(claudeFamily({ loadSdk: async () => sdk }));
  await h.next((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1, instance: "claude-bg" });
  assert.equal((await h.next((f) => f.id === 1)).ok, true);

  h.send({ id: 2, type: "open", operation: "create", sessionId: "c1", cwd: "/work", options: {} });
  assert.equal((await h.next((f) => f.id === 2)).ok, true);

  h.send({ id: 3, type: "send", sessionId: "c1", message: "start bg shell" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);

  pushMsg({
    type: "system",
    subtype: "task_started",
    task_id: "bash_42",
    task_type: "local_bash",
    tool_use_id: "toolu_99",
    command: "gh pr checks --watch",
    description: "Watch PR checks",
    cwd: "/work/repo",
  });

  const started = await h.next((f) => f.type === "background" && f.event.type === "started");
  assert.equal(started.event.id, "bash_42");
  assert.equal(started.event.kind, "shell");
  assert.equal(started.event.toolCallId, "toolu_99");
  assert.equal(started.event.command, "gh pr checks --watch");
  assert.equal(started.event.description, "Watch PR checks");
  assert.equal(started.event.cwd, "/work/repo");

  // stopTask forwards cleanly.
  h.send({ id: 4, type: "stopTask", sessionId: "c1", taskId: "bash_42" });
  const stopRes = await h.next((f) => f.id === 4);
  assert.equal(stopRes.ok, true);
  assert.deepEqual(stopRes.result, { stopped: true });
  assert.deepEqual(stoppedTasks, ["bash_42"]);

  // Close session while task is still open (no task_notification arrived) -> emits ended with status "killed".
  h.send({ id: 5, type: "closeSession", sessionId: "c1" });
  const killed = await h.next((f) => f.type === "background" && f.event.type === "ended");
  assert.equal(killed.event.id, "bash_42");
  assert.equal(killed.event.kind, "shell");
  assert.equal(killed.event.status, "killed");
  assert.equal((await h.next((f) => f.id === 5)).ok, true);

  h.close();
});

test("opencode: deferred closeSession does not evict a resumed session or stop its live server (P1.1)", async () => {
  let emitEvent;
  let stoppedServers = 0;
  const fakeClient = {
    server: { info: async () => ({ version: "2.0.18" }) },
    session: {
      create: async () => ({ id: "ses_shared_1" }),
      get: async ({ sessionID }) => ({ id: sessionID }),
      prompt: async () => ({ id: "msg_1" }),
      interrupt: async () => ({ interrupted: true }),
    },
    shell: { remove: async () => {} },
    event: {
      subscribe: () => ({
        [Symbol.asyncIterator]() {
          const queue = [{ type: "server.connected" }];
          let resolveWait;
          emitEvent = (ev) => {
            if (resolveWait) {
              const r = resolveWait;
              resolveWait = null;
              r({ value: ev, done: false });
            } else {
              queue.push(ev);
            }
          };
          return {
            next() {
              if (queue.length > 0) return Promise.resolve({ value: queue.shift(), done: false });
              return new Promise((resolve) => {
                resolveWait = resolve;
              });
            },
          };
        },
      }),
    },
  };

  const h = startHost(
    opencodeFamily({
      loadSdk: async () => ({ OpenCode: { make: () => fakeClient } }),
      launch: async () => ({
        url: "http://127.0.0.1:1234",
        exited: new Promise(() => {}),
        stop: () => {
          stoppedServers++;
        },
      }),
    }),
  );

  await h.next((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1, instance: "opencode-p1-1" });
  assert.equal((await h.next((f) => f.id === 1)).ok, true);

  // Open s1, start a background shell, finish run, defer closeSession on s1.
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s1", cwd: "/repo", options: {} });
  assert.equal((await h.next((f) => f.id === 2)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s1", message: "start shell" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);
  emitEvent({ type: "session.tool.progress", data: { sessionID: "ses_shared_1", id: "call_1", metadata: { shellID: "sh_old" } } });
  emitEvent({ type: "shell.created", data: { info: { id: "sh_old", command: "sleep 60", cwd: "/repo", metadata: { sessionID: "ses_shared_1" } } } });
  await h.next((f) => f.type === "background" && f.event.type === "started" && f.event.id === "sh_old");
  emitEvent({ type: "session.execution.succeeded", data: { sessionID: "ses_shared_1" } });
  await h.next((f) => f.type === "runDone" && f.sendId === 3);

  h.send({ id: 4, type: "closeSession", sessionId: "s1" });
  assert.equal((await h.next((f) => f.id === 4)).ok, true);

  // Resume the same engineSessionId under a new host session s2 before sh_old exits.
  h.send({ id: 5, type: "open", operation: "resume", sessionId: "s2", engineSessionId: "ses_shared_1", cwd: "/repo", options: {} });
  assert.equal((await h.next((f) => f.id === 5)).ok, true);

  // Now sh_old exits -> s1 finalizes close, but MUST NOT evict s2 or stop the server!
  emitEvent({ type: "shell.exited", data: { id: "sh_old", status: "exited", exit: 0 } });
  const oldEnded = await h.next((f) => f.type === "background" && f.event.type === "ended" && f.event.id === "sh_old");
  assert.equal(oldEnded.sessionId, "s1");
  assert.equal(stoppedServers, 0, "server must stay alive for resumed session s2");

  // s2 must still receive events and complete a run normally.
  h.send({ id: 6, type: "send", sessionId: "s2", message: "follow up" });
  assert.equal((await h.next((f) => f.id === 6)).ok, true);
  emitEvent({ type: "session.execution.succeeded", data: { sessionID: "ses_shared_1" } });
  const done2 = await h.next((f) => f.type === "runDone" && f.sendId === 6);
  assert.equal(done2.ok, true);

  h.close();
});

test("opencode: child server crash emits failed ended for unended background tasks (P2.4)", async () => {
  let emitEvent;
  let crashServer;
  const fakeClient = {
    server: { info: async () => ({ version: "2.0.18" }) },
    session: {
      create: async () => ({ id: "ses_crash_1" }),
      prompt: async () => ({ id: "msg_1" }),
      interrupt: async () => ({ interrupted: true }),
    },
    shell: { remove: async () => {} },
    event: {
      subscribe: () => ({
        [Symbol.asyncIterator]() {
          const queue = [{ type: "server.connected" }];
          let resolveWait;
          emitEvent = (ev) => {
            if (resolveWait) {
              const r = resolveWait;
              resolveWait = null;
              r({ value: ev, done: false });
            } else {
              queue.push(ev);
            }
          };
          return {
            next() {
              if (queue.length > 0) return Promise.resolve({ value: queue.shift(), done: false });
              return new Promise((resolve) => {
                resolveWait = resolve;
              });
            },
          };
        },
      }),
    },
  };

  const h = startHost(
    opencodeFamily({
      loadSdk: async () => ({ OpenCode: { make: () => fakeClient } }),
      launch: async () => ({
        url: "http://127.0.0.1:1234",
        exited: new Promise((resolve) => {
          crashServer = () => resolve(1);
        }),
        stop: () => {},
      }),
    }),
  );

  await h.next((f) => f.type === "hello");
  h.send({ id: 1, type: "init", protocol: 1, instance: "opencode-p2-4" });
  assert.equal((await h.next((f) => f.id === 1)).ok, true);

  h.send({ id: 2, type: "open", operation: "create", sessionId: "s_crash", cwd: "/repo", options: {} });
  assert.equal((await h.next((f) => f.id === 2)).ok, true);
  h.send({ id: 3, type: "send", sessionId: "s_crash", message: "start shell" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);

  emitEvent({ type: "session.tool.progress", data: { sessionID: "ses_crash_1", id: "call_c1", metadata: { shellID: "sh_crash" } } });
  emitEvent({ type: "shell.created", data: { info: { id: "sh_crash", command: "npm test", cwd: "/repo", metadata: { sessionID: "ses_crash_1" } } } });
  await h.next((f) => f.type === "background" && f.event.type === "started" && f.event.id === "sh_crash");

  // Finish run and defer closeSession so the task is still open on a closing session.
  emitEvent({ type: "session.execution.succeeded", data: { sessionID: "ses_crash_1" } });
  await h.next((f) => f.type === "runDone" && f.sendId === 3);
  h.send({ id: 4, type: "closeSession", sessionId: "s_crash" });
  assert.equal((await h.next((f) => f.id === 4)).ok, true);

  // Crash the OpenCode server process -> must emit ended with status "failed" and a reason.
  crashServer();
  const ended = await h.next((f) => f.type === "background" && f.event.type === "ended" && f.event.id === "sh_crash");
  assert.equal(ended.sessionId, "s_crash");
  assert.equal(ended.event.kind, "shell");
  assert.equal(ended.event.status, "failed");
  assert.match(ended.event.reason, /exited/i);

  h.close();
});
