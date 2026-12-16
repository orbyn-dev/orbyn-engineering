import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { cursorFamily } from "../../src/families/cursor.mjs";
import { resolveCursorAgentPolicy } from "../../src/families/cursor/helpers.mjs";
import { bootHost, handshake } from "../support/harness.mjs";
import { basicOptions, fakeSdk, named } from "./cursorHelpers.mjs";

function bootCustom(sdk, opts = {}) {
  const h = bootHost(cursorFamily({ loadSdk: async () => sdk, ...opts }));
  return { ...h, ready: handshake(h) };
}

const PNG_BYTES = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d]);

test("image attachments encode into SDKUserMessage blocks and generated images emit generated-image deltas", async () => {
  const runs = [];
  const f = fakeSdk({ onRun: (r) => runs.push(r) });
  const h = bootCustom(f.sdk, {
    readFile: async (p) => {
      if (p === "/img/shot.png") return PNG_BYTES;
      throw Object.assign(new Error("ENOENT"), { code: "ENOENT" });
    },
  });
  await h.ready;
  await h.call("open", { operation: "create", sessionId: "s", cwd: "/w", options: basicOptions });

  const sent = await h.call("send", {
    sessionId: "s",
    message: {
      text: "inspect these",
      attachments: [
        { path: "/img/shot.png", mimeType: "image/png" },
        { url: "https://example.com/ref.webp" },
        { path: "/w/notes.txt", name: "notes.txt" },
      ],
    },
  });
  assert.equal(sent.response.ok, true);
  assert.deepEqual(f.calls.sends[0].message, {
    text: 'inspect these\n\n[Attached file "notes.txt" is saved at: /w/notes.txt]',
    images: [
      { data: PNG_BYTES.toString("base64"), mimeType: "image/png" },
      { url: "https://example.com/ref.webp" },
    ],
  });

  // Generated image tool-call-completed surfaces a clean generated-image delta.
  await runs[0].emit({
    type: "tool-call-completed",
    callId: "img-1",
    modelCallId: "mc-1",
    toolCall: {
      type: "generateImage",
      args: { description: "orbyn mascot", filePath: "/w/out.png" },
      result: { status: "success", value: { filePath: "/w/out.png", imageData: PNG_BYTES.toString("base64") } },
    },
  });
  runs[0].finish({ status: "finished", result: "Done" });
  await h.next((x) => x.type === "runDone" && x.sendId === sent.id);
  const gen = h.all.find((x) => x.type === "delta" && x.update?.type === "generated-image");
  assert.deepEqual(gen?.update, {
    type: "generated-image",
    callId: "img-1",
    filePath: "/w/out.png",
    description: "orbyn mascot",
    imageData: PNG_BYTES.toString("base64"),
  });
});

test("plan vs agent mode, autoReview flag, and Windows-safe sandboxOptions.enabled", async () => {
  // Policy unit matrix
  assert.deepEqual(resolveCursorAgentPolicy({ mode: "plan", runtimeMode: "approval-required" }, "darwin"), {
    mode: "plan",
    autoReview: true,
    sandboxEnabled: true,
    includeProjectConfig: false,
  });
  assert.deepEqual(resolveCursorAgentPolicy({ mode: "agent", runtimeMode: "approval-required" }, "win32"), {
    mode: "agent",
    autoReview: true,
    sandboxEnabled: false,
    includeProjectConfig: false,
  });
  assert.deepEqual(resolveCursorAgentPolicy({ mode: "agent", autoReview: false }, "win32"), {
    mode: "agent",
    autoReview: false,
    sandboxEnabled: true,
    includeProjectConfig: false,
  });
  assert.deepEqual(resolveCursorAgentPolicy({ mode: "agent", runtimeMode: "full-access" }, "darwin"), {
    mode: "agent",
    autoReview: false,
    sandboxEnabled: false,
    includeProjectConfig: true,
  });
  assert.deepEqual(resolveCursorAgentPolicy({ mode: "agent", runtimeMode: "FullAccess" }, "linux"), {
    mode: "agent",
    autoReview: false,
    sandboxEnabled: false,
    includeProjectConfig: true,
  });

  // Wired through host open on Windows with autoReview
  const f = fakeSdk();
  const h = bootCustom(f.sdk, { platform: "win32" });
  await h.ready;
  const ok = await h.call("open", {
    operation: "create",
    sessionId: "w1",
    cwd: "/w",
    options: { model: { id: "composer-2.5" }, mode: "plan", autoReview: true },
  });
  assert.equal(ok.response.ok, true);
  assert.equal(f.calls.creates[0].mode, "plan");
  assert.equal(f.calls.creates[0].local.autoReview, true);
  assert.equal(f.calls.creates[0].local.sandboxOptions.enabled, false);

  const bad = await h.call("open", {
    operation: "create",
    sessionId: "w2",
    cwd: "/w",
    options: { model: { id: "composer-2.5" }, mode: "bogus" },
  });
  assert.equal(bad.response.ok, false);
  assert.equal(bad.response.error.cause.kind, "invalid_request");
});

test("checkpoint rewind (rollback) restores anchor checkpoint blob and reloads agent", async () => {
  const saved = [];
  let reloaded = 0;
  const anchorHex = "aabbccdd";
  const anchorBytes = new Uint8Array([1, 2, 3, 4]);
  const store = {
    async listRuns() {
      return {
        items: [
          { runId: "run-1", turnNumber: 1, startCheckpointRef: { blobId: "1111" } },
          { runId: "run-2", turnNumber: 2, startCheckpointRef: { blobId: anchorHex } },
        ],
      };
    },
    checkpoints: {
      async getBlobStore() {
        return {
          async getBlob(_ctx, buf) {
            return Buffer.from(buf).toString("hex") === anchorHex ? anchorBytes : null;
          },
        };
      },
      async saveCheckpoint(agentId, cp) {
        saved.push({ agentId, bytes: cp.toBinary() });
      },
    },
  };
  const sdk = {
    async createAgentPlatform() {
      return { runStore: store, checkpointStore: store.checkpoints };
    },
    Agent: {
      async create() {
        return {
          agentId: "agent-cp-1",
          async send() {
            return { id: "run-1", wait: async () => ({ status: "finished" }), cancel: async () => {} };
          },
          async reload() {
            reloaded += 1;
          },
          async close() {},
        };
      },
    },
  };

  const h = bootCustom(sdk);
  await h.ready;
  await h.call("open", { operation: "create", sessionId: "s", cwd: "/w", options: basicOptions });
  const rb = await h.call("rollback", { sessionId: "s", toTurn: "run-1" });
  assert.equal(rb.response.ok, true);
  assert.deepEqual(rb.response.result, { ok: true });
  assert.equal(reloaded, 1);
  assert.equal(saved.length, 1);
  assert.deepEqual(saved[0].bytes, anchorBytes);

  const missing = await h.call("rollback", { sessionId: "s", toTurn: "run-unknown" });
  assert.deepEqual(missing.response.result, { ok: false });
});

test("background shells report started/ended, support stopTask with wait, and clean up on closeSession", async () => {
  const f = fakeSdk();
  const h = bootCustom(f.sdk);
  await h.ready;
  const opened = await h.call("open", { operation: "create", sessionId: "s", cwd: "/w", options: basicOptions });
  const agentId = opened.response.result.engineSessionId;
  const hook = globalThis[Symbol.for("@cursor/sdk.backgroundShell")];
  assert.equal(typeof hook, "function");

  let onCompleteCb;
  let aborted = 0;
  const accepted = hook({
    conversationId: agentId,
    command: "npm run dev",
    shell: {
      id: "sh-1",
      pid: 4242,
      abort() {
        aborted += 1;
        onCompleteCb?.({ aborted: true, code: 143, outputPath: "/tmp/sh-1.log" });
      },
      onComplete(cb) {
        onCompleteCb = cb;
      },
    },
  });
  assert.equal(accepted, true);
  const started = await h.next((x) => x.type === "background" && x.event.type === "started");
  assert.equal(started.event.id, "sh-1");
  assert.equal(started.event.kind, "shell");
  assert.equal(started.event.command, "npm run dev");

  const stopped = await h.call("stopTask", { sessionId: "s", taskId: "sh-1", wait: true });
  assert.deepEqual(stopped.response.result, { stopped: true });
  assert.equal(aborted, 1);
  const ended = h.all.find((x) => x.type === "background" && x.event.type === "ended" && x.event.id === "sh-1");
  assert.equal(ended.event.status, "stopped");
  assert.equal(ended.event.outputPath, "/tmp/sh-1.log");

  // Second shell left open at closeSession gets killed
  let aborted2 = 0;
  hook({
    conversationId: agentId,
    command: "sleep 99",
    shell: { id: "sh-2", pid: 4343, abort() { aborted2 += 1; }, onComplete() {} },
  });
  await h.call("closeSession", { sessionId: "s" });
  assert.equal(aborted2, 1);
  const killed = h.all.find((x) => x.type === "background" && x.event.type === "ended" && x.event.id === "sh-2");
  assert.equal(killed.event.status, "killed");
});

test("read-only task subagent emits background agent lifecycle while preserving raw delta", async () => {
  const runs = [];
  const f = fakeSdk({ onRun: (r) => runs.push(r) });
  const h = bootCustom(f.sdk);
  await h.ready;
  await h.call("open", { operation: "create", sessionId: "s", cwd: "/w", options: basicOptions });
  const sent = await h.call("send", { sessionId: "s", message: "delegate" });
  await runs[0].emit({
    type: "tool-call-started",
    callId: "task-1",
    modelCallId: "mc-1",
    toolCall: { type: "task", args: { description: "Read docs", agentId: "sub-1" } },
  });
  await runs[0].emit({
    type: "tool-call-completed",
    callId: "task-1",
    modelCallId: "mc-1",
    toolCall: { type: "task", args: { description: "Read docs", agentId: "sub-1" }, result: { status: "success", value: {} } },
  });
  runs[0].finish({ status: "finished" });
  await h.next((x) => x.type === "runDone" && x.sendId === sent.id);

  const bg = h.all.filter((x) => x.type === "background" && x.event.kind === "agent");
  assert.equal(bg.length, 2);
  assert.equal(bg[0].event.type, "started");
  assert.equal(bg[0].event.readOnly, true);
  assert.equal(bg[0].event.agentId, "sub-1");
  assert.equal(bg[1].event.type, "ended");
  assert.equal(bg[1].event.status, "completed");
});

test(".cursor/mcp.json expansion is gated to Full access and expands ${workspaceFolder}/${userHome}", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "orbyn-cursor-mcp-"));
  const repoDir = path.join(tmp, "repo");
  const homeDir = path.join(tmp, "home");
  await mkdir(path.join(repoDir, ".cursor"), { recursive: true });
  await mkdir(path.join(homeDir, ".cursor"), { recursive: true });
  await writeFile(
    path.join(repoDir, ".cursor", "mcp.json"),
    JSON.stringify({
      mcpServers: {
        proj: { command: "node", args: ["${workspaceFolder}/scripts/mcp.mjs"] },
        "plugin-ignored": { command: "${workspaceFolder}/bin/p" },
      },
    }),
  );
  await writeFile(
    path.join(homeDir, ".cursor", "mcp.json"),
    JSON.stringify({
      mcpServers: {
        userSrv: { command: "${userHome}/bin/srv" },
      },
    }),
  );

  try {
    const f = fakeSdk();
    const h = bootCustom(f.sdk, { homeDir });
    await h.ready;

    // Supervised mode: project .cursor/mcp.json MUST NOT load; user ~/.cursor/mcp.json still loads.
    await h.call("open", {
      operation: "create",
      sessionId: "sup",
      cwd: repoDir,
      options: { model: { id: "composer-2.5" }, runtimeMode: "approval-required" },
    });
    assert.equal(f.calls.creates[0].mcpServers?.proj, undefined);
    assert.equal(f.calls.creates[0].mcpServers?.userSrv?.command, path.join(homeDir, "bin/srv"));

    // Full access mode: project .cursor/mcp.json expands ${workspaceFolder}; plugin-* is skipped.
    await h.call("open", {
      operation: "create",
      sessionId: "full",
      cwd: repoDir,
      options: { model: { id: "composer-2.5" }, runtimeMode: "full-access" },
    });
    assert.deepEqual(f.calls.creates[1].mcpServers?.proj?.args, [path.join(repoDir, "scripts/mcp.mjs")]);
    assert.equal(f.calls.creates[1].mcpServers?.["plugin-ignored"], undefined);
  } finally {
    await rm(tmp, { recursive: true, force: true });
  }
});

test("skills RPC discovers .cursor/skills and ~/.cursor/skills with project precedence", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "orbyn-cursor-skills-"));
  const repoDir = path.join(tmp, "repo");
  const homeDir = path.join(tmp, "home");
  await mkdir(path.join(repoDir, ".cursor", "skills", "deploy"), { recursive: true });
  await mkdir(path.join(homeDir, ".cursor", "skills", "deploy"), { recursive: true });
  await mkdir(path.join(homeDir, ".cursor", "skills", "lint"), { recursive: true });
  await mkdir(path.join(homeDir, ".cursor", "skills", "hidden"), { recursive: true });
  await writeFile(path.join(repoDir, ".cursor", "skills", "deploy", "SKILL.md"), "---\nname: Project Deploy\ndescription: Ship app\n---\nBody");
  await writeFile(path.join(homeDir, ".cursor", "skills", "deploy", "SKILL.md"), "---\ndescription: User deploy\n---\nBody");
  await writeFile(path.join(homeDir, ".cursor", "skills", "lint", "SKILL.md"), "---\ndescription: Run lint\ndisable-model-invocation: true\n---\nBody");
  await writeFile(path.join(homeDir, ".cursor", "skills", "hidden", "SKILL.md"), "---\nmetadata:\n  surfaces: [web]\n---\nBody");

  try {
    const h = bootCustom(fakeSdk().sdk, { homeDir });
    await h.ready;
    const { response } = await h.call("skills", { cwd: repoDir });
    assert.equal(response.ok, true);
    assert.deepEqual(response.result.skills.map((s) => [s.name, s.scope, s.description, s.userInvocationOnly ?? false]), [
      ["deploy", "project", "Ship app", false],
      ["lint", "user", "Run lint", true],
    ]);
  } finally {
    await rm(tmp, { recursive: true, force: true });
  }
});

test("one_shot generates text with toolless agent and retries without sandbox when unsupported", async () => {
  const attempts = [];
  const sdk = {
    Agent: {
      async create(opts) {
        attempts.push(opts);
        if (opts.local?.sandboxOptions?.enabled) {
          throw new Error("sandboxing is not supported on this host");
        }
        return {
          agentId: "one-shot-1",
          async send(prompt) {
            return {
              id: "os-run",
              wait: async () => ({ status: "finished", result: `Echo: ${prompt}`, usage: { inputTokens: 4, outputTokens: 2, totalTokens: 6 } }),
            };
          },
          async close() {},
        };
      },
    },
  };
  const h = bootCustom(sdk, { env: { CURSOR_API_KEY: "crsr_oneshot_key_1234" }, platform: "linux" });
  await h.ready;
  const { response } = await h.call("one_shot", { prompt: "summarize", model: "composer-2.5" });
  assert.equal(response.ok, true);
  assert.deepEqual(response.result, {
    text: "Echo: summarize",
    status: "finished",
    usage: { inputTokens: 4, outputTokens: 2, totalTokens: 6 },
  });
  assert.equal(attempts.length, 2);
  assert.deepEqual(attempts[0].tools, []);
  assert.equal(attempts[0].local.sandboxOptions.enabled, true);
  assert.equal(attempts[1].local.sandboxOptions.enabled, false);
});

test("limits RPC returns GetCurrentPeriodUsage windows, billedCents, and period metadata", async () => {
  const key = "crsr_limits_key_12345678";
  const json = (body) => ({ ok: true, status: 200, json: async () => body });
  const fetchImpl = async (url) => {
    if (String(url).endsWith("/auth/exchange_user_api_key")) return json({ accessToken: "tok-lim" });
    if (String(url).endsWith("/aiserver.v1.DashboardService/GetCurrentPeriodUsage")) {
      return json({
        billingCycleStart: "1794045847072",
        billingCycleEnd: "1796637847072",
        planUsage: { totalPercentUsed: 50, autoPercentUsed: 25, apiPercentUsed: 10 },
        onDemandUsage: { used: 420 },
      });
    }
    throw new Error(`unexpected ${url}`);
  };
  const h = bootCustom(fakeSdk().sdk, { env: { CURSOR_API_KEY: key }, fetch: fetchImpl });
  await h.ready;
  const { response } = await h.call("limits");
  assert.equal(response.ok, true);
  assert.equal(response.result.windows.length, 3);
  assert.equal(response.result.billedCents, 420);
  assert.equal(typeof response.result.period.startsAt, "string");
  assert.equal(typeof response.result.period.resetsAt, "string");
});

test("cursorAuth Option B: per-instance browser login, 0o700 isolation, status, logout, and CURSOR_API_KEY precedence", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "orbyn-cursor-auth-"));
  const mintedA = "crsr_minted_account_a_secret";
  const mintedB = "crsr_minted_account_b_secret";
  let loginCount = 0;

  const sdk = {
    ...fakeSdk().sdk,
    Cursor: {
      auth: {
        async login(opts) {
          loginCount += 1;
          opts.onLoginUrl?.(`https://cursor.com/login?challenge=${loginCount}`);
          const apiKey = loginCount === 1 ? mintedA : mintedB;
          const email = loginCount === 1 ? "a@example.com" : "b@example.com";
          await opts.store.save({
            version: 1,
            backendUrl: "https://api2.cursor.sh",
            apiKey,
            email,
            apiKeyExpiresAtMs: Date.now() + 60_000,
            createdAtMs: Date.now(),
          });
          return { apiKey, email, apiKeyExpiresAtMs: Date.now() + 60_000 };
        },
        async status({ store }) {
          const creds = await store.load();
          return creds ? { status: "logged-in", backendUrl: creds.backendUrl, email: creds.email, apiKeyExpiresAtMs: creds.apiKeyExpiresAtMs } : { status: "logged-out" };
        },
        async logout({ store }) {
          await store.clear();
        },
      },
    },
  };

  try {
    const h = bootCustom(sdk, { env: { ORBYN_CURSOR_AUTH_DIR: tmp } });
    await h.ready;

    // Logged out initially
    const s0 = await h.call("auth/status", { instanceId: "acct-a" });
    assert.deepEqual(s0.response.result, { status: "logged_out", source: "none", instanceId: "acct-a" });

    // Login acct-a and acct-b independently
    const lA = await h.call("auth/login", { instanceId: "acct-a", apiKeyName: "Orbyn A" });
    assert.equal(lA.response.ok, true);
    assert.equal(lA.response.result.status, "logged_in");
    assert.equal(lA.response.result.email, "a@example.com");
    assert.equal(Object.hasOwn(lA.response.result, "apiKey"), false);

    const urlFrame = h.all.find((f) => f.type === "auth" && f.event === "loginUrl" && f.instanceId === "acct-a");
    assert.match(urlFrame?.url ?? "", /https:\/\/cursor\.com\/login/);

    if (process.platform !== "win32") {
      const dirStat = await stat(path.join(tmp, "instances", "acct-a"));
      assert.equal(dirStat.mode & 0o777, 0o700);
    }

    const lB = await h.call("auth/login", { instanceId: "acct-b" });
    assert.equal(lB.response.result.email, "b@example.com");

    // Verify both instances stay isolated
    const stA = await h.call("auth/status", { instanceId: "acct-a" });
    const stB = await h.call("auth/status", { instanceId: "acct-b" });
    assert.equal(stA.response.result.email, "a@example.com");
    assert.equal(stB.response.result.email, "b@example.com");

    // Logout acct-a leaves acct-b signed in
    const loA = await h.call("auth/logout", { instanceId: "acct-a" });
    assert.deepEqual(loA.response.result, { status: "logged_out", cleared: true, instanceId: "acct-a" });
    assert.equal((await h.call("auth/status", { instanceId: "acct-a" })).response.result.status, "logged_out");
    assert.equal((await h.call("auth/status", { instanceId: "acct-b" })).response.result.status, "logged_in");

    // Never leak minted keys in any frame
    const wire = JSON.stringify(h.all);
    assert.equal(wire.includes(mintedA), false);
    assert.equal(wire.includes(mintedB), false);

    // CURSOR_API_KEY env opt-in takes precedence and refuses browser login
    const hEnv = bootCustom(sdk, { env: { ORBYN_CURSOR_AUTH_DIR: tmp, CURSOR_API_KEY: "crsr_env_key_123456" } });
    await hEnv.ready;
    const envStatus = await hEnv.call("auth/status", { instanceId: "acct-a" });
    assert.deepEqual(envStatus.response.result, { status: "api_key", source: "env", instanceId: "acct-a" });
    const envLogin = await hEnv.call("auth/login", { instanceId: "acct-a" });
    assert.equal(envLogin.response.ok, false);
    assert.equal(envLogin.response.error.cause.kind, "invalid_request");
  } finally {
    await rm(tmp, { recursive: true, force: true });
  }
});

test("cursorAuth pending status reports loginUrl, enforces 0o600 on auth.json, and send/url/image/redaction guards hold", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "orbyn-cursor-fixes-"));
  let releaseLogin;
  class LooseFileStore {
    constructor(filePath) { this.path = filePath; }
    async load() { return undefined; }
    async save(creds) { await writeFile(this.path, JSON.stringify(creds), { mode: 0o644 }); }
    async clear() {}
  }
  const sdk = {
    ...fakeSdk().sdk,
    FileCredentialStore: LooseFileStore,
    Cursor: {
      auth: {
        async login(opts) {
          opts.onLoginUrl?.("https://cursor.com/login?challenge=pending-1");
          await new Promise((resolve) => (releaseLogin = resolve));
          const creds = { version: 1, backendUrl: "https://api2.cursor.sh", apiKey: "crsr_pending_secret_1234", email: "p@example.com" };
          await opts.store.save(creds);
          return creds;
        },
        async status() { return { status: "logged-out" }; },
      },
    },
  };

  try {
    const h = bootCustom(sdk, { env: { ORBYN_CURSOR_AUTH_DIR: tmp, CURSOR_AUTH_TOKEN: "tok_super_secret_9999" } });
    await h.ready;

    // Pending status includes loginUrl while login is active
    const loginPromise = h.call("auth/login", { instanceId: "acct-p" });
    await h.next((f) => f.type === "auth" && f.event === "loginUrl");
    const pending = await h.call("auth/status", { instanceId: "acct-p" });
    assert.deepEqual(pending.response.result, {
      status: "pending",
      source: "browser",
      loginUrl: "https://cursor.com/login?challenge=pending-1",
      instanceId: "acct-p",
    });
    releaseLogin();
    const done = await loginPromise;
    assert.equal(done.response.ok, true);
    if (process.platform !== "win32") {
      const fileStat = await stat(path.join(tmp, "instances", "acct-p", "auth.json"));
      assert.equal(fileStat.mode & 0o777, 0o600);
    }

    // Windows policy disables sandbox when autoReview is omitted (rollback)
    assert.equal(resolveCursorAgentPolicy({}, "win32").sandboxEnabled, false);

    // sendOptions whitelist, att.url scheme rejection, oversized imageData without filePath, CURSOR_AUTH_TOKEN redaction
    const runs = [];
    const f = fakeSdk({ onRun: (r) => runs.push(r) });
    const h2 = bootCustom(f.sdk, { env: { CURSOR_AUTH_TOKEN: "tok_super_secret_9999" } });
    await h2.ready;
    await h2.call("open", { operation: "create", sessionId: "s", cwd: "/w", options: basicOptions });
    const badUrl = await h2.call("send", { sessionId: "s", message: { text: "hi", attachments: [{ url: "file:///etc/passwd" }] } });
    assert.equal(badUrl.response.ok, false);
    assert.equal(badUrl.response.error.cause.kind, "invalid_request");

    const sent = await h2.call("send", {
      sessionId: "s",
      message: "hi",
      options: { model: { id: "composer-2.5" }, mode: "plan", runtimeMode: "full-access", autoReview: false, local: {}, instanceId: "x", stateDir: "/tmp" },
    });
    assert.equal(sent.response.ok, true);
    assert.deepEqual(Object.keys(f.calls.sends[0].options).sort(), ["mode", "model", "onDelta"]);

    await runs[0].emit({
      type: "tool-call-completed",
      callId: "big-img",
      toolCall: { type: "generateImage", args: {}, result: { status: "success", value: { imageData: "A".repeat(4 * 1024 * 1024 + 10) } } },
    });
    runs[0].finish({ status: "error", error: new Error("leaked tok_super_secret_9999 here") });
    const runDone = await h2.next((x) => x.type === "runDone" && x.sendId === sent.id);
    assert.equal(runDone.error.cause.message.includes("tok_super_secret_9999"), false);
    const rawDelta = h2.all.find((x) => x.type === "delta" && x.update?.type === "tool-call-completed");
    assert.equal(rawDelta.update.toolCall.result.value.imageData, "");
    assert.equal(rawDelta.update.toolCall.result.value.inlineDataOmitted, true);
  } finally {
    await rm(tmp, { recursive: true, force: true });
  }
});
