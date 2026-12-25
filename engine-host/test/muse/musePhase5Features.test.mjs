import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import {
  buildMuseMcpConfig,
  buildMuseTurnInput,
  detectImageMimeType,
  museApprovalMode,
  museInitializeParams,
  musePermissionProfile,
  museServeArgs,
  spawnMuseWithLifecycle,
  startMuseProcess,
} from "../../src/families/muse.mjs";
import { handshake } from "../support/harness.mjs";
import { boot, open } from "./museHelpers.mjs";

const PNG_BYTES = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00]);
const JPEG_BYTES = Buffer.from([0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10]);
const GIF_BYTES = Buffer.from("GIF89a\x01\x00\x01\x00", "binary");
const WEBP_BYTES = Buffer.from([0x52, 0x49, 0x46, 0x46, 0x24, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50]);

function createMockSdk({ grantedCapabilities = ["sessionMcp"], onCommand, onRequest } = {}) {
  const state = {
    spawns: [],
    initParams: [],
    commands: [],
    requests: [],
    handlers: [],
    closeCalls: 0,
    child: null,
  };
  const spawn = (opts) => {
    state.spawns.push(opts);
    const child = new EventEmitter();
    child.pid = 42420 + state.spawns.length;
    child.stderrTail = [];
    state.child = child;
    let exitResolve = () => {};
    const exited = new Promise((r) => (exitResolve = r));
    let cmdSeq = 0;
    const closeFn = async () => {
      state.closeCalls++;
      exitResolve({ code: 0, signal: null });
    };
    return {
      child,
      exited,
      async initialize(params) {
        state.initParams.push(params);
        const connection = {
          onNotification: (fn) => state.handlers.push(fn),
          onProtocolError() {},
          onServerRequest() {},
          closed: new Promise(() => {}),
          mintCommandId: () => `cmd-${++cmdSeq}`,
          async request(method, reqParams) {
            state.requests.push([method, reqParams]);
            if (onRequest) return onRequest(method, reqParams, state);
            return { providerId: "meta", models: [] };
          },
          async command(method, cmdParams, cmdOpts) {
            state.commands.push([method, cmdParams, cmdOpts]);
            if (onCommand) return onCommand(method, cmdParams, cmdOpts, state);
            if (method === "session/start") return { session: { sessionId: cmdParams.sessionId ?? "cmd-1" } };
            if (method === "session/resume") return { session: { sessionId: cmdParams.sessionId } };
            if (method === "turn/start") return { turnId: cmdOpts?.commandId ?? "turn-1", status: "accepted" };
            return { status: "accepted" };
          },
        };
        return {
          connection,
          child,
          initializeResult: { schema: { version: 1 }, grantedCapabilities },
          exited,
          close: closeFn,
        };
      },
      close: closeFn,
    };
  };
  return { spawn, state };
}

test("sessionMcp: requests capability and injects mcpServers/mcpUrl on session/start and session/resume", async () => {
  const mock = createMockSdk({ grantedCapabilities: ["sessionMcp"] });
  const h = boot({ spawn: mock.spawn });
  await handshake(h);

  const mcpServers = {
    docs: { url: "http://127.0.0.1:4100/mcp", headers: { Authorization: "Bearer tok" } },
  };
  await open(h, { options: { mcpServers, mcpUrl: "http://127.0.0.1:4200/mcp", mcpAuthorization: "Bearer orbyn" } });

  assert.deepEqual(mock.state.initParams[0].capabilities, { requestedCapabilities: ["sessionMcp"] });
  const startCmd = mock.state.commands.find(([m]) => m === "session/start");
  assert.deepEqual(startCmd[1].config, {
    mcpServers: {
      docs: { transport: "streamableHttp", mode: "optional", url: "http://127.0.0.1:4100/mcp", headers: { Authorization: "Bearer tok" } },
      orbyn: { transport: "streamableHttp", mode: "optional", url: "http://127.0.0.1:4200/mcp", headers: { Authorization: "Bearer orbyn" } },
    },
  });

  h.send({
    id: 10,
    type: "open",
    operation: "resume",
    engineSessionId: "prev-1",
    sessionId: "s-resume",
    cwd: "/work",
    options: { mcpUrl: "http://127.0.0.1:4300/mcp" },
  });
  assert.equal((await h.next((f) => f.id === 10)).ok, true);
  const resumeCmd = mock.state.commands.find(([m]) => m === "session/resume");
  assert.deepEqual(resumeCmd[1].config, {
    mcpServers: {
      orbyn: { transport: "streamableHttp", mode: "optional", url: "http://127.0.0.1:4300/mcp" },
    },
  });
});

test("sessionMcp: omits config when capability is not granted and rejects invalid mcpServers", async () => {
  const mock = createMockSdk({ grantedCapabilities: [] });
  const h = boot({ spawn: mock.spawn });
  await handshake(h);

  h.send({ id: 2, type: "open", operation: "create", sessionId: "bad", cwd: "/work", options: { mcpServers: ["nope"] } });
  const bad = await h.next((f) => f.id === 2);
  assert.equal(bad.ok, false);
  assert.equal(bad.error.cause.name, "InvalidMcpServers");
  assert.equal(mock.state.spawns.length, 0);

  await open(h, { options: { mcpUrl: "http://127.0.0.1:4300/mcp" } }, 3, "s-no-cap");
  const startCmd = mock.state.commands.find(([m]) => m === "session/start");
  assert.equal(startCmd[1].config, undefined);
  assert.ok(h.all.some((f) => f.type === "log" && f.event.type === "mcpCapabilityMissing"));
  assert.equal(buildMuseMcpConfig({}), undefined);
});

test("attachments: detects MIME magic bytes, reads image files, accepts base64Data, appends file paths", async () => {
  assert.equal(detectImageMimeType(PNG_BYTES), "image/png");
  assert.equal(detectImageMimeType(JPEG_BYTES), "image/jpeg");
  assert.equal(detectImageMimeType(GIF_BYTES), "image/gif");
  assert.equal(detectImageMimeType(WEBP_BYTES), "image/webp");
  assert.equal(detectImageMimeType(Buffer.from("plain text")), undefined);

  const dir = mkdtempSync(join(tmpdir(), "muse-attach-"));
  try {
    const imgPath = join(dir, "photo.jpg"); // deliberately .jpg extension with PNG magic bytes
    writeFileSync(imgPath, PNG_BYTES);
    const txtPath = join(dir, "notes.txt");
    writeFileSync(txtPath, "hello");

    const mock = createMockSdk();
    const h = boot({ spawn: mock.spawn });
    await handshake(h);
    await open(h);

    h.send({
      id: 3,
      type: "send",
      sessionId: "s",
      message: {
        text: "Inspect these",
        attachments: [
          { path: txtPath, name: "notes.txt" },
          { path: imgPath, mimeType: "image/jpeg" },
          { base64Data: WEBP_BYTES.toString("base64"), mimeType: "image/png" },
        ],
      },
    });
    const res = await h.next((f) => f.id === 3);
    assert.equal(res.ok, true, JSON.stringify(res));

    const turnStart = mock.state.commands.find(([m]) => m === "turn/start");
    assert.deepEqual(turnStart[1].input, [
      { type: "text", text: `Inspect these\n\n[Attached file "notes.txt" is saved at: ${txtPath}]` },
      { type: "image", base64Data: PNG_BYTES.toString("base64"), mediaType: "image/png" },
      { type: "image", base64Data: WEBP_BYTES.toString("base64"), mediaType: "image/webp" },
    ]);

    // Missing image file fails cleanly with InvalidAttachment.
    await assert.rejects(
      () => buildMuseTurnInput("hi", [{ path: join(dir, "missing.png"), mimeType: "image/png" }]),
      (err) => err.name === "InvalidAttachment" && err.kind === "invalid_request",
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("modes: supervised, auto (:auto-review), full-access (:unrestricted, allowAll, --disable-sandbox), and read-only models", async () => {
  assert.equal(museApprovalMode("supervised"), "promptUnmatched");
  assert.equal(musePermissionProfile("supervised"), ":ask-me");
  assert.equal(museApprovalMode("auto"), "promptUnmatched");
  assert.equal(musePermissionProfile("auto"), ":auto-review");
  assert.equal(museApprovalMode("full-access"), "allowAll");
  assert.equal(musePermissionProfile("full-access"), ":unrestricted");
  assert.equal(museApprovalMode("full_access"), "allowAll");
  assert.equal(musePermissionProfile("full_access"), ":unrestricted");
  assert.deepEqual(museServeArgs({ mode: "auto" }), ["serve", "--trust-workspace"]);
  assert.deepEqual(museServeArgs({ mode: "full-access" }), ["serve", "--trust-workspace", "--disable-sandbox"]);
  assert.deepEqual(museServeArgs({ readOnly: true, sessionLogging: false }), ["serve", "--disable-shell", "--disable-write", "--no-session-log"]);
  assert.deepEqual(museServeArgs({ readOnly: true, sessionLogging: true }), ["serve", "--disable-shell", "--disable-write"]);
  assert.deepEqual(museInitializeParams(true).capabilities, { requestedCapabilities: [] });
  assert.deepEqual(museInitializeParams(false).capabilities, { requestedCapabilities: ["sessionMcp"] });

  const mock = createMockSdk();
  const h = boot({ spawn: mock.spawn });
  await handshake(h);

  // auto mode on start
  await open(h, { options: { mode: "auto" } }, 2, "s-auto");
  assert.deepEqual(mock.state.spawns[0].args, ["serve", "--trust-workspace"]);
  assert.equal(mock.state.commands[0][1].approvalMode, "promptUnmatched");
  assert.equal(mock.state.commands[0][1].permissionProfile, ":auto-review");

  // full-access mode on resume
  h.send({ id: 3, type: "open", operation: "resume", engineSessionId: "r-1", sessionId: "s-full", cwd: "/work", options: { mode: "full-access" } });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);
  assert.deepEqual(mock.state.spawns[1].args, ["serve", "--trust-workspace", "--disable-sandbox"]);
  const resumeCmd = mock.state.commands.find(([m]) => m === "session/resume");
  assert.equal(resumeCmd[1].excludeItems, true);
  assert.equal(resumeCmd[1].permissionProfile, ":unrestricted");
  const setModeCmd = mock.state.commands.find(([m]) => m === "session/setApprovalMode");
  assert.deepEqual(setModeCmd[1], { sessionId: "r-1", mode: "allowAll" });

  // models runs in read-only mode with --no-session-log and requestedCapabilities: []
  h.send({ id: 4, type: "models", cwd: "/work", options: { env: { MUSE_PLAIN: "models-plain", META_API_KEY: "sk-muse-models-7777" } } });
  assert.equal((await h.next((f) => f.id === 4)).ok, true);
  assert.deepEqual(mock.state.spawns[2].args, ["serve", "--disable-shell", "--disable-write", "--no-session-log"]);
  assert.deepEqual(mock.state.initParams[2].capabilities, { requestedCapabilities: [] });
  assert.equal(mock.state.spawns[2].env.MUSE_PLAIN, "models-plain");
  assert.equal(mock.state.spawns[2].env.META_API_KEY, "sk-muse-models-7777");
});

test("oneShot: runs read-only with session log, tracks highest-revision non-retracted agentMessage", async () => {
  const mock = createMockSdk({
    onCommand(method, params, opts, state) {
      if (method === "session/start") return { session: { sessionId: "os-1" } };
      if (method === "turn/start") {
        const turnId = opts.commandId;
        queueMicrotask(() => {
          const notify = state.handlers.at(-1);
          notify({ method: "item/updated", params: { sessionId: "os-1", item: { itemId: "m1", kind: "agentMessage", turnId, revision: 2, text: "draft v2" } } });
          notify({ method: "item/updated", params: { sessionId: "os-1", item: { itemId: "m1", kind: "agentMessage", turnId, revision: 1, text: "stale v1" } } });
          notify({ method: "item/completed", params: { sessionId: "os-1", item: { itemId: "m2", kind: "agentMessage", turnId, revision: 1, text: "final answer" } } });
          notify({ method: "item/completed", params: { sessionId: "os-1", item: { itemId: "m3", kind: "agentMessage", turnId, revision: 1, text: "retracted", retracted: true } } });
          notify({ method: "turn/completed", params: { sessionId: "os-1", turnId, terminal: "completed" } });
        });
        return { turnId, status: "accepted" };
      }
      return { status: "accepted" };
    },
  });
  const h = boot({ spawn: mock.spawn });
  await handshake(h);
  h.send({ id: 5, type: "oneShot", cwd: "/work", prompt: "Summarize", model: "muse-spark-1.3", effort: "low", options: { env: { MUSE_PLAIN: "oneshot-plain", META_API_KEY: "sk-muse-oneshot-6666" } } });
  const res = await h.next((f) => f.id === 5);
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(res.result, { text: "final answer" });
  assert.deepEqual(mock.state.spawns[0].args, ["serve", "--disable-shell", "--disable-write"]);
  assert.equal(mock.state.spawns[0].env.MUSE_PLAIN, "oneshot-plain");
  assert.equal(mock.state.spawns[0].env.META_API_KEY, "sk-muse-oneshot-6666");
  assert.ok(!mock.state.spawns[0].args.includes("--no-session-log"));
  assert.deepEqual(mock.state.initParams[0].capabilities, { requestedCapabilities: [] });
  assert.equal(mock.state.commands[0][1].approvalMode, "denyUnmatched");
  assert.equal(mock.state.commands[0][1].modelId, "muse-spark-1.3");
  assert.equal(mock.state.commands[1][1].reasoningEffort, "low");
  assert.equal(mock.state.closeCalls, 1);
});

test("oneShot: denies approval/requested, cancels userInput/requested, rejects truncated and empty output", async () => {
  // 1. Approval requested -> denied + rejected
  const approvalMock = createMockSdk({
    onCommand(method, _params, opts, state) {
      if (method === "session/start") return { session: { sessionId: "os-a" } };
      if (method === "turn/start") {
        queueMicrotask(() => {
          state.handlers.at(-1)({
            method: "approval/requested",
            params: {
              sessionId: "os-a",
              approvalId: "ap-1",
              currentRequirementId: "req-1",
              availableChoices: [{ choiceId: "deny_once", decision: "denied" }],
            },
          });
        });
        return { turnId: opts.commandId, status: "accepted" };
      }
      return { status: "accepted" };
    },
  });
  const h1 = boot({ spawn: approvalMock.spawn });
  await handshake(h1);
  h1.send({ id: 2, type: "oneShot", cwd: "/work", prompt: "Run shell" });
  const r1 = await h1.next((f) => f.id === 2);
  assert.equal(r1.ok, false);
  assert.equal(r1.error.cause.name, "MuseOneShotInteractive");
  assert.ok(approvalMock.state.commands.some(([m, p]) => m === "approval/decide" && p.choiceId === "deny_once"));
  assert.equal(approvalMock.state.closeCalls, 1);

  // 1b. User input requested -> cancelled + rejected
  const inputMock = createMockSdk({
    onCommand(method, _params, opts, state) {
      if (method === "session/start") return { session: { sessionId: "os-u" } };
      if (method === "turn/start") {
        queueMicrotask(() => {
          state.handlers.at(-1)({
            method: "userInput/requested",
            params: { sessionId: "os-u", userInputId: "ui-1" },
          });
        });
        return { turnId: opts.commandId, status: "accepted" };
      }
      return { status: "accepted" };
    },
  });
  const h1b = boot({ spawn: inputMock.spawn });
  await handshake(h1b);
  h1b.send({ id: 22, type: "oneShot", cwd: "/work", prompt: "Ask user" });
  const r1b = await h1b.next((f) => f.id === 22);
  assert.equal(r1b.ok, false);
  assert.equal(r1b.error.cause.name, "MuseOneShotInteractive");
  assert.ok(inputMock.state.commands.some(([m, p]) => m === "userInput/cancel" && p.userInputId === "ui-1"));
  assert.equal(inputMock.state.closeCalls, 1);

  // 2. Truncated response -> rejected
  const truncMock = createMockSdk({
    onCommand(method, _params, opts, state) {
      if (method === "session/start") return { session: { sessionId: "os-t" } };
      if (method === "turn/start") {
        const turnId = opts.commandId;
        queueMicrotask(() => {
          const notify = state.handlers.at(-1);
          notify({ method: "item/completed", params: { sessionId: "os-t", item: { itemId: "m1", kind: "agentMessage", turnId, revision: 1, text: "cut off", truncated: true } } });
          notify({ method: "turn/completed", params: { sessionId: "os-t", turnId, terminal: "completed" } });
        });
        return { turnId, status: "accepted" };
      }
      return { status: "accepted" };
    },
  });
  const h2 = boot({ spawn: truncMock.spawn });
  await handshake(h2);
  h2.send({ id: 3, type: "oneShot", cwd: "/work", prompt: "Write essay" });
  const r2 = await h2.next((f) => f.id === 3);
  assert.equal(r2.ok, false);
  assert.equal(r2.error.cause.name, "MuseOneShotTruncated");
  assert.equal(truncMock.state.closeCalls, 1);

  // 3. Empty response -> rejected
  const emptyMock = createMockSdk({
    onCommand(method, _params, opts, state) {
      if (method === "session/start") return { session: { sessionId: "os-e" } };
      if (method === "turn/start") {
        const turnId = opts.commandId;
        queueMicrotask(() => {
          state.handlers.at(-1)({ method: "turn/completed", params: { sessionId: "os-e", turnId, terminal: "completed" } });
        });
        return { turnId, status: "accepted" };
      }
      return { status: "accepted" };
    },
  });
  const h3 = boot({ spawn: emptyMock.spawn });
  await handshake(h3);
  h3.send({ id: 4, type: "oneShot", cwd: "/work", prompt: "Say nothing" });
  const r3 = await h3.next((f) => f.id === 4);
  assert.equal(r3.ok, false);
  assert.equal(r3.error.cause.name, "MuseOneShotEmpty");
  assert.equal(emptyMock.state.closeCalls, 1);
});

test("lifecycle: MuseServeChild.spawn wrapper fires onProcessSpawn/onProcessExit on raw exit and deduplicates close()", async () => {
  const fakeChild = new EventEmitter();
  fakeChild.pid = 77777;
  let closeCalls = 0;
  const spawnedPids = [];
  const exits = [];

  class FakeServeChild {
    static spawn(opts) {
      const child = opts.spawnFn(opts.museBin, opts.args, {});
      return { child, stderrTail: [] };
    }
  }
  const origSpawn = FakeServeChild.spawn;
  const sdkModule = {
    MuseServeChild: FakeServeChild,
    spawnMspConnection(opts) {
      const serveChild = FakeServeChild.spawn({
        museBin: opts.command,
        args: opts.args,
        spawnFn: () => fakeChild,
      });
      return {
        child: serveChild,
        exited: new Promise(() => {}),
        async initialize() {
          return {
            connection: {},
            child: serveChild,
            initializeResult: { schema: { version: 1 }, grantedCapabilities: [] },
            exited: new Promise(() => {}),
            async close() {
              closeCalls++;
            },
          };
        },
        async close() {
          closeCalls++;
        },
      };
    },
  };

  const host = await startMuseProcess({
    sdkModule,
    request: { cwd: "/work", options: {} },
    onProcessSpawn: (pid) => spawnedPids.push(pid),
    onProcessExit: (exit) => exits.push(exit),
  });
  // Static method restored immediately after synchronous spawn.
  assert.equal(FakeServeChild.spawn, origSpawn);
  assert.deepEqual(spawnedPids, [77777]);

  // Raw `exit` fires onProcessExit even before `close` / stdio drain.
  fakeChild.emit("exit", 137, "SIGKILL");
  fakeChild.emit("exit", 137, "SIGKILL"); // duplicate ignored
  assert.deepEqual(exits, [{ code: 137, signal: "SIGKILL" }]);

  // Concurrent and repeated close() calls deduplicate via closePromise.
  await Promise.all([host.close(), host.close(), host.close()]);
  assert.equal(closeCalls, 1);

  // Startup timeout / abort never double-closes.
  let timeoutCloseCalls = 0;
  const controller = new AbortController();
  const slowSdk = {
    spawnMspConnection() {
      return {
        child: { stderrTail: [] },
        exited: new Promise(() => {}),
        initialize: () => new Promise(() => {}),
        close: async () => {
          timeoutCloseCalls++;
        },
      };
    },
  };
  const p = startMuseProcess({
    sdkModule: slowSdk,
    request: { cwd: "/work", options: {} },
    startTimeoutMs: 50,
    signal: controller.signal,
  });
  controller.abort(new Error("cancelled by caller"));
  await assert.rejects(() => p);
  assert.equal(timeoutCloseCalls, 1);

  // Direct spawnMuseWithLifecycle fallback when sdkModule omits MuseServeChild.
  const fallbackChild = new EventEmitter();
  fallbackChild.pid = 88888;
  const fallbackSpawns = [];
  const fallbackExits = [];
  spawnMuseWithLifecycle(
    { spawnMspConnection: () => ({ child: fallbackChild }) },
    { command: "muse", args: ["serve"] },
    { onProcessSpawn: (pid) => fallbackSpawns.push(pid), onProcessExit: (exit) => fallbackExits.push(exit) },
  );
  fallbackChild.emit("exit", 0, null);
  fallbackChild.emit("exit", 1, "SIGTERM"); // duplicate exit ignored
  assert.deepEqual(fallbackSpawns, [88888]);
  assert.deepEqual(fallbackExits, [{ code: 0, signal: null }]);
});
