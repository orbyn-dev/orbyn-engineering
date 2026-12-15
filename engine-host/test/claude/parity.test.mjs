import assert from "node:assert/strict";
import { mkdtemp, mkdir, readFile, rm, stat, symlink, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { AsyncQueue } from "../../src/asyncQueue.mjs";
import { claudeFamily } from "../../src/families/claude.mjs";
import {
  claudeAutoMemoryRestores,
  isClaudeMemoryPath,
  isUnchangedSinceRemovedWrite,
  undoRemovedAutoMemoryWrites,
  withoutModifiedStamp,
} from "../../src/families/claude/autoMemoryRollback.mjs";
import { bootHost, handshake } from "../support/harness.mjs";

function makeLiveQuery(overrides = {}) {
  const out = new AsyncQueue();
  const controlRequests = [];
  const bgCalls = [];
  const readMcpCalls = [];
  const reconnectCalls = [];
  let interrupted = 0;
  const query = {
    [Symbol.asyncIterator]: () => out[Symbol.asyncIterator](),
    interrupt: async () => {
      interrupted += 1;
    },
    backgroundTasks: async (toolUseId) => {
      bgCalls.push(toolUseId);
      return true;
    },
    request: async (payload) => {
      controlRequests.push(payload);
      return { response: { ok: true, echoed: payload } };
    },
    readMcpResource: async (server, uri) => {
      readMcpCalls.push({ server, uri });
      return { contents: [{ uri, text: "hello" }] };
    },
    mcpServerStatus: async () => [],
    reconnectMcpServer: async (serverName) => {
      reconnectCalls.push(serverName);
    },
    close: () => out.close(),
    ...overrides,
  };
  return { out, query, controlRequests, bgCalls, readMcpCalls, reconnectCalls, getInterrupted: () => interrupted };
}

function bootWithFactory(factory) {
  const seenOptions = [];
  const sdk = {
    query: ({ prompt, options }) => {
      seenOptions.push(options);
      return factory({ prompt, options });
    },
  };
  const h = bootHost(claudeFamily({ loadSdk: async () => sdk }));
  return { ...h, seenOptions };
}

async function openSession(h, options = {}, extra = {}) {
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: "/tmp/x", options, ...extra });
  const reply = await h.next((f) => f.id === 2);
  assert.equal(reply.ok, true);
}

test("SDK options passthrough preserves settings, agents, additionalDirectories, and env on unconfined spawn", async () => {
  const live = makeLiveQuery();
  const h = bootWithFactory(() => live.query);
  const env = {
    CLAUDE_CODE_ENABLE_TODO_TOOLS: "1",
    CLAUDE_CONFIG_DIR: "/tmp/claude-cfg",
    ANTHROPIC_BASE_URL: "https://proxy.example.test",
    ANTHROPIC_AUTH_TOKEN: "tok-123",
    ANTHROPIC_API_KEY: "sk-ant-test",
  };
  const sdkOpts = {
    model: "claude-sonnet-4-6",
    settings: { alwaysThinkingEnabled: true },
    agents: { reviewer: { description: "Reviews code", prompt: "Review carefully." } },
    additionalDirectories: ["/tmp/extra-a", "/tmp/extra-b"],
    env,
  };
  await openSession(h, { sdk: sdkOpts });
  h.send({ id: 3, type: "send", sessionId: "s", message: "hi" });
  await h.next((f) => f.id === 3);

  const passed = h.seenOptions[0];
  assert.deepEqual(passed.settings, sdkOpts.settings);
  assert.deepEqual(passed.agents, sdkOpts.agents);
  assert.deepEqual(passed.additionalDirectories, sdkOpts.additionalDirectories);
  assert.deepEqual(passed.env, env);
  assert.equal(typeof passed.onElicitation, "function");

  // Unconfined spawn merges sdk.env so all custom env vars reach the child process.
  const child = passed.spawnClaudeCodeProcess({
    command: process.execPath,
    args: ["-e", "process.stdout.write(JSON.stringify(process.env))"],
    cwd: process.cwd(),
    env: { BASE_KEY: "from-sdk" },
  });
  const spawnedEnv = await new Promise((resolve, reject) => {
    let buf = "";
    child.stdout.on("data", (c) => (buf += c));
    child.on("error", reject);
    child.on("close", () => resolve(JSON.parse(buf)));
  });
  assert.equal(spawnedEnv.BASE_KEY, "from-sdk");
  assert.equal(spawnedEnv.CLAUDE_CODE_ENABLE_TODO_TOOLS, "1");
  assert.equal(spawnedEnv.CLAUDE_CONFIG_DIR, "/tmp/claude-cfg");
  assert.equal(spawnedEnv.ANTHROPIC_BASE_URL, "https://proxy.example.test");
  assert.equal(spawnedEnv.ANTHROPIC_AUTH_TOKEN, "tok-123");
  assert.equal(spawnedEnv.ANTHROPIC_API_KEY, "sk-ant-test");

  live.out.push({ type: "result", subtype: "success", is_error: false });
  await h.next((f) => f.type === "runDone" && f.sendId === 3);
});

test("onElicitation: form with schema emits question and maps accept/decline; url emits permission and maps allow/deny", async () => {
  const live = makeLiveQuery();
  const h = bootWithFactory(() => live.query);
  await openSession(h);
  h.send({ id: 3, type: "send", sessionId: "s", message: "elicitation" });
  await h.next((f) => f.id === 3);

  const { onElicitation } = h.seenOptions[0];

  // Form accept via Rust-style `answers` keyed by question text
  const formAcceptPromise = onElicitation(
    {
      serverName: "docs",
      message: "Enter project details",
      mode: "form",
      requestedSchema: {
        type: "object",
        required: ["slug"],
        properties: {
          slug: { type: "string", title: "Slug", description: "Project slug" },
          env: { type: "string", title: "Env", enum: ["prod", "staging"] },
        },
      },
    },
    { requestId: "req-1" },
  );
  const q1 = await h.next((f) => f.type === "question");
  assert.equal(q1.tool, "mcp_elicitation");
  assert.equal(q1.input.serverName, "docs");
  assert.equal(Array.isArray(q1.input.questions), true);
  assert.equal(q1.input.questions.length, 2);
  assert.equal(q1.input.questions[0].header, "Slug");
  assert.equal(q1.input.questions[0].question, "Project slug");
  assert.equal(q1.input.questions[1].header, "Env");
  assert.equal(q1.input.questions[1].question, "Enter project details");
  assert.deepEqual(
    q1.input.questions[1].options.map((o) => ({ label: o.label, description: o.description })),
    [
      { label: "prod", description: "prod" },
      { label: "staging", description: "staging" },
    ],
  );
  h.send({
    id: 4,
    type: "respond",
    requestId: q1.requestId,
    decision: { answers: { "Project slug": "orbyn", "Enter project details": "prod" } },
  });
  assert.deepEqual(await formAcceptPromise, { action: "accept", content: { slug: "orbyn", env: "prod" } });

  // Form decline
  const formDeclinePromise = onElicitation(
    {
      serverName: "docs",
      message: "Enter token",
      mode: "form",
      requestedSchema: { type: "object", properties: { token: { type: "string" } } },
    },
    { requestId: "req-2" },
  );
  const q2 = await h.next((f) => f.type === "question");
  h.send({ id: 5, type: "respond", requestId: q2.requestId, decision: { behavior: "deny" } });
  assert.deepEqual(await formDeclinePromise, { action: "decline" });

  // URL mode allow
  const urlAllowPromise = onElicitation(
    {
      serverName: "linear",
      message: "Open browser to authorize",
      mode: "url",
      url: "https://linear.app/oauth",
      displayName: "Linear",
      title: "Authorize Linear",
    },
    { requestId: "req-3" },
  );
  const p1 = await h.next((f) => f.type === "permission");
  assert.equal(p1.tool, "mcp_elicitation");
  assert.deepEqual(p1.input, {
    serverName: "linear",
    message: "Open browser to authorize",
    mode: "url",
    url: "https://linear.app/oauth",
    displayName: "Linear",
    title: "Authorize Linear",
  });
  h.send({ id: 6, type: "respond", requestId: p1.requestId, decision: { behavior: "allow" } });
  assert.deepEqual(await urlAllowPromise, { action: "accept" });

  // URL mode deny
  const urlDenyPromise = onElicitation(
    { serverName: "linear", message: "Authorize?", mode: "url", url: "https://linear.app/oauth" },
    { requestId: "req-4" },
  );
  const p2 = await h.next((f) => f.type === "permission");
  h.send({ id: 7, type: "respond", requestId: p2.requestId, decision: { behavior: "deny" } });
  assert.deepEqual(await urlDenyPromise, { action: "decline" });

  live.out.push({ type: "result", subtype: "success", is_error: false });
  await h.next((f) => f.type === "runDone" && f.sendId === 3);
});

test("onElicitation settles as cancel on signal abort and on cancel/closeSession", async () => {
  const live = makeLiveQuery();
  const h = bootWithFactory(() => live.query);
  await openSession(h, { cancelGraceMs: 20 });
  h.send({ id: 3, type: "send", sessionId: "s", message: "abort-test" });
  await h.next((f) => f.id === 3);

  const { onElicitation } = h.seenOptions[0];

  // AbortSignal cancellation
  const ac = new AbortController();
  const abortedPromise = onElicitation(
    { serverName: "srv", message: "Confirm?", mode: "url", url: "https://example.test" },
    { signal: ac.signal, requestId: "req-abort" },
  );
  await h.next((f) => f.type === "permission");
  ac.abort();
  assert.deepEqual(await abortedPromise, { action: "cancel" });

  // Cancel request settles pending elicitation as cancel
  const cancelPromise = onElicitation(
    { serverName: "srv", message: "Confirm again?", mode: "url", url: "https://example.test" },
    { requestId: "req-cancel" },
  );
  await h.next((f) => f.type === "permission");
  h.send({ id: 4, type: "cancel", sendId: 3 });
  assert.deepEqual(await cancelPromise, { action: "cancel" });
  await h.next((f) => f.id === 4);
  await h.next((f) => f.type === "runDone" && f.sendId === 3);
});

test("MCP Apps (mcpCall, mcpReadResource, mcpToolInfo) and MCP OAuth (mcpAuthenticate, mcpSubmitOAuthCallback, mcpReconnect)", async () => {
  let statuses = [{ name: "github", status: "needs-auth" }];
  const live = makeLiveQuery({
    mcpServerStatus: async () => statuses,
    request: async (payload) => {
      live.controlRequests.push(payload);
      if (payload.subtype === "mcp_authenticate") {
        return { response: { requiresUserAction: true, authUrl: "https://auth.example.test/start" } };
      }
      if (payload.subtype === "mcp_call") {
        return { response: { content: [{ type: "text", text: "ok" }] } };
      }
      if (payload.subtype === "mcp_tool_ui_meta_v1") {
        return { response: { resourceUri: "ui://widget/main" } };
      }
      return { response: {} };
    },
  });
  const h = bootWithFactory(() => live.query);
  await openSession(h);

  // Before query starts, mcpCall returns NoLiveQuery
  h.send({ id: 3, type: "mcpCall", sessionId: "s", tool: "mcp__github__list" });
  const noQuery = await h.next((f) => f.id === 3);
  assert.equal(noQuery.ok, false);
  assert.equal(noQuery.error.cause.name, "NoLiveQuery");

  // Start query
  h.send({ id: 4, type: "send", sessionId: "s", message: "start" });
  await h.next((f) => f.id === 4);

  // mcpCall with bare tool name + server passes server alongside tool; omitted sessionId falls back to live query
  h.send({ id: 5, type: "mcpCall", server: "github", tool: "list", arguments: { page: 1 } });
  const callRes = await h.next((f) => f.id === 5);
  assert.equal(callRes.ok, true);
  assert.deepEqual(callRes.result, { content: [{ type: "text", text: "ok" }] });
  assert.deepEqual(live.controlRequests[0], {
    subtype: "mcp_call",
    server: "github",
    tool: "list",
    arguments: { page: 1 },
    result_not_for_model: true,
  });

  // mcpReadResource via query.readMcpResource
  h.send({ id: 6, type: "mcpReadResource", sessionId: "s", server: "github", uri: "ui://widget/main" });
  const readRes = await h.next((f) => f.id === 6);
  assert.equal(readRes.ok, true);
  assert.deepEqual(live.readMcpCalls, [{ server: "github", uri: "ui://widget/main" }]);

  // mcpToolInfo returns { name, inputSchema, uiMeta }
  h.send({ id: 7, type: "mcpToolInfo", sessionId: "s", server: "github", tool: "list" });
  const infoRes = await h.next((f) => f.id === 7);
  assert.equal(infoRes.ok, true);
  assert.deepEqual(infoRes.result, {
    name: "list",
    inputSchema: { type: "object", properties: {} },
    uiMeta: { resourceUri: "ui://widget/main" },
  });

  // mcpAuthenticate accepts `server` alias and engineSessionId lookup
  live.out.push({ type: "system", subtype: "init", session_id: "eng-sess-1" });
  await h.next((f) => f.type === "session" && f.engineSessionId === "eng-sess-1");
  h.send({ id: 8, type: "mcpAuthenticate", sessionId: "eng-sess-1", server: "github" });
  const authRes = await h.next((f) => f.id === 8);
  assert.equal(authRes.ok, true);
  assert.deepEqual(authRes.result, { requiresUserAction: true, authUrl: "https://auth.example.test/start" });

  // mcpSubmitOAuthCallback rejects invalid URL
  h.send({ id: 9, type: "mcpSubmitOAuthCallback", sessionId: "s", server: "github", callbackUrl: "not-a-url" });
  const badUrl = await h.next((f) => f.id === 9);
  assert.equal(badUrl.ok, false);
  assert.equal(badUrl.error.cause.name, "InvalidRequest");

  // mcpSubmitOAuthCallback submits callback URL and reconnects
  h.send({
    id: 10,
    type: "mcpSubmitOAuthCallback",
    sessionId: "s",
    server: "github",
    callbackUrl: "https://localhost:8080/cb?code=abc",
  });
  const cbRes = await h.next((f) => f.id === 10);
  assert.equal(cbRes.ok, true);
  assert.deepEqual(cbRes.result, { connected: true });
  assert.deepEqual(live.controlRequests.at(-1), {
    subtype: "mcp_oauth_callback_url",
    serverName: "github",
    callbackUrl: "https://localhost:8080/cb?code=abc",
  });
  assert.deepEqual(live.reconnectCalls, ["github"]);

  // mcpSubmitOAuthCallback returns connected immediately when already connected
  statuses = [{ name: "github", status: "connected" }];
  h.send({
    id: 11,
    type: "mcpSubmitOAuthCallback",
    sessionId: "s",
    serverName: "github",
    callbackUrl: "ignored-when-connected",
  });
  const alreadyConnected = await h.next((f) => f.id === 11);
  assert.equal(alreadyConnected.ok, true);
  assert.deepEqual(alreadyConnected.result, { connected: true });
  assert.equal(live.reconnectCalls.length, 1);

  // mcpReconnect accepts `server` alias
  h.send({ id: 12, type: "mcpReconnect", sessionId: "s", server: "github" });
  const recRes = await h.next((f) => f.id === 12);
  assert.equal(recRes.ok, true);
  assert.deepEqual(live.reconnectCalls, ["github", "github"]);

  live.out.push({ type: "result", subtype: "success", is_error: false });
  await h.next((f) => f.type === "runDone" && f.sendId === 4);
});

test("3-second steer auto-backgrounding: grace timer, retry until moved, and cleanup on tool_result", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"] });
  let attempts = 0;
  let resolveMoved;
  const movedDone = new Promise((r) => { resolveMoved = r; });
  const live = makeLiveQuery({
    backgroundTasks: async (toolUseId) => {
      live.bgCalls.push(toolUseId);
      attempts += 1;
      if (attempts >= 2) {
        resolveMoved();
        return true;
      }
      return false; // first returns false -> retries -> second returns true
    },
  });
  const h = bootWithFactory(() => live.query);
  await openSession(h, { steerToolGraceMs: 30, steerRetryIntervalMs: 20, steerRetryWindowMs: 500 });
  h.send({ id: 3, type: "send", sessionId: "s", message: "run long command" });
  await h.next((f) => f.id === 3);

  // Emit foreground Bash tool_use, a backgrounded Bash tool_use (ignored), and a Read tool_use (ignored)
  live.out.push({
    type: "assistant",
    message: {
      role: "assistant",
      content: [
        { type: "tool_use", id: "tu-fg", name: "Bash", input: { command: "sleep 10" } },
        { type: "tool_use", id: "tu-bg", name: "Bash", input: { command: "sleep 10", run_in_background: true } },
        { type: "tool_use", id: "tu-read", name: "Read", input: { file_path: "/tmp/a" } },
      ],
    },
  });
  await h.next((f) => f.type === "delta");

  // Send steer -> schedules backgrounding after graceMs
  h.send({ id: 4, type: "steer", sendId: 3, text: "also check tests", messageId: "m-1" });
  await h.next((f) => f.id === 4);

  // Immediately after steer (before graceMs), no backgroundTasks call yet
  assert.equal(live.bgCalls.length, 0);

  // Advance mock clock past grace + retry
  t.mock.timers.tick(35);
  await Promise.resolve();
  t.mock.timers.tick(25);
  await movedDone;
  assert.deepEqual(live.bgCalls, ["tu-fg", "tu-fg"]);

  // Second foreground tool cleared by tool_result before grace expires -> never backgrounded
  live.out.push({
    type: "assistant",
    message: {
      role: "assistant",
      content: [{ type: "tool_use", id: "tu-quick", name: "Task", input: { prompt: "quick" } }],
    },
  });
  await h.next((f) => f.type === "delta");
  live.out.push({
    type: "user",
    message: {
      role: "user",
      content: [{ type: "tool_result", tool_use_id: "tu-quick", content: "done" }],
    },
  });
  await h.next((f) => f.type === "delta");
  t.mock.timers.tick(80);
  await Promise.resolve();
  assert.deepEqual(live.bgCalls, ["tu-fg", "tu-fg"]);

  live.out.push({ type: "result", subtype: "success", is_error: false });
  await h.next((f) => f.type === "runDone" && f.sendId === 3);
});

test("auto-memory rollback: Write undo deletes, Edit undo restores, modified stamp ignored, external edit preserved", async () => {
  const tmp = await mkdtemp(path.join(os.tmpdir(), "claude-mem-rollback-"));
  try {
    const projectsDir = path.join(tmp, "projects");
    const memDir = path.join(projectsDir, "proj-a", "memory");
    await mkdir(memDir, { recursive: true });

    const createdFile = path.join(memDir, "created.md");
    const editedFile = path.join(memDir, "edited.md");
    const externalFile = path.join(memDir, "external.md");

    // Current disk state (including Claude's frontmatter `modified:` stamp on edited.md)
    await writeFile(createdFile, "---\ntitle: New\nmodified: 2026-12-15T12:00:00Z\n---\nbody\n", "utf8");
    await writeFile(editedFile, "---\ntitle: Note\nmodified: 2026-12-15T12:05:00Z\n---\nhello world world\n", "utf8");
    await writeFile(externalFile, "changed externally by another session\n", "utf8");

    const transcriptPath = path.join(projectsDir, "proj-a", "sess-1.jsonl");
    const lines = [
      JSON.stringify({ uuid: "u-cursor", parentUuid: null }),
      JSON.stringify({
        uuid: "u-1",
        parentUuid: "u-cursor",
        toolUseResult: {
          filePath: createdFile,
          originalFile: null,
          content: "---\ntitle: New\n---\nbody\n",
        },
      }),
      JSON.stringify({
        uuid: "u-2",
        parentUuid: "u-1",
        toolUseResult: {
          filePath: editedFile,
          originalFile: "---\ntitle: Note\n---\nhello foo foo\n",
          oldString: "foo",
          newString: "world",
          replaceAll: true,
        },
      }),
      JSON.stringify({
        uuid: "u-3",
        logicalParentUuid: "u-2",
        toolUseResult: {
          filePath: externalFile,
          originalFile: "original\n",
          content: "session wrote this\n",
        },
      }),
      // Sidechain write should be ignored
      JSON.stringify({
        uuid: "u-side",
        parentUuid: "u-3",
        isSidechain: true,
        toolUseResult: { filePath: editedFile, originalFile: "x", content: "y" },
      }),
    ];
    await writeFile(transcriptPath, `${lines.join("\n")}\n`, "utf8");

    // Sanity check helper
    assert.equal(
      withoutModifiedStamp("---\ntitle: A\nmodified: 2026-01-01\n---\nhi"),
      withoutModifiedStamp("---\ntitle: A\n---\nhi"),
    );
    const restores = claudeAutoMemoryRestores({
      transcriptLines: lines,
      headUuid: "u-3",
      cursorUuid: "u-cursor",
      isMemoryPath: (p) => p.startsWith(memDir),
    });
    assert.equal(restores.length, 3);
    assert.equal(isUnchangedSinceRemovedWrite("---\ntitle: New\nmodified: 2026-12-15T12:00:00Z\n---\nbody\n", restores[2]), true);

    const applied = await undoRemovedAutoMemoryWrites({
      transcriptPath,
      claudeProjectsDir: projectsDir,
      headUuid: "u-3",
      cursorUuid: "u-cursor",
    });
    assert.deepEqual(applied.sort(), [createdFile, editedFile].sort());

    // createdFile was deleted
    await assert.rejects(() => stat(createdFile), { code: "ENOENT" });
    // editedFile was restored to prior content
    assert.equal(await readFile(editedFile, "utf8"), "---\ntitle: Note\n---\nhello foo foo\n");
    // externalFile was preserved because disk content diverged
    assert.equal(await readFile(externalFile, "utf8"), "changed externally by another session\n");
  } finally {
    await rm(tmp, { recursive: true, force: true });
  }
});

test("rollback invokes auto-memory rollback best-effort and succeeds even when transcript is absent", async () => {
  const live = makeLiveQuery();
  const h = bootWithFactory(() => live.query);
  await openSession(h);

  h.send({ id: 3, type: "send", sessionId: "s", message: "turn 1" });
  await h.next((f) => f.id === 3);
  live.out.push({ type: "assistant", session_id: "sess-rb", uuid: "11111111-1111-4111-8111-111111111111", message: { role: "assistant", content: [] } });
  live.out.push({ type: "result", subtype: "success", is_error: false });
  await h.next((f) => f.type === "runDone" && f.sendId === 3);

  h.send({
    id: 4,
    type: "rollback",
    sessionId: "s",
    toTurn: "turn-3",
    transcriptPath: "/tmp/nonexistent-claude-transcript-does-not-exist.jsonl",
  });
  const res = await h.next((f) => f.id === 4);
  assert.equal(res.ok, true);
  assert.deepEqual(res.result, { ok: true });
});

test("auto-memory rollback refuses symlinks inside memory/ and never modifies or unlinks targets", async () => {
  const tmp = await mkdtemp(path.join(os.tmpdir(), "claude-mem-symlink-"));
  try {
    const projectsDir = path.join(tmp, "projects");
    const memDir = path.join(projectsDir, "proj-a", "memory");
    const outsideDir = path.join(tmp, "outside");
    await mkdir(memDir, { recursive: true });
    await mkdir(outsideDir, { recursive: true });
    const outsideFile = path.join(outsideDir, "secret.md");
    await writeFile(outsideFile, "untouched\n", "utf8");
    const linkInMem = path.join(memDir, "escape.md");
    const dirLink = path.join(memDir, "sub");
    await symlink(outsideFile, linkInMem);
    await symlink(outsideDir, dirLink);
    const viaDirLink = path.join(dirLink, "secret.md");

    assert.equal(isClaudeMemoryPath(projectsDir, linkInMem), false);
    assert.equal(isClaudeMemoryPath(projectsDir, viaDirLink), false);

    const transcriptPath = path.join(projectsDir, "proj-a", "sess-sym.jsonl");
    const lines = [
      JSON.stringify({ uuid: "u-0", parentUuid: null }),
      JSON.stringify({ uuid: "u-1", parentUuid: "u-0", toolUseResult: { filePath: linkInMem, originalFile: null, content: "untouched\n" } }),
      JSON.stringify({ uuid: "u-2", parentUuid: "u-1", toolUseResult: { filePath: viaDirLink, originalFile: "old\n", content: "untouched\n" } }),
    ];
    await writeFile(transcriptPath, `${lines.join("\n")}\n`, "utf8");

    const applied = await undoRemovedAutoMemoryWrites({ transcriptPath, claudeProjectsDir: projectsDir, headUuid: "u-2", cursorUuid: "u-0" });
    assert.deepEqual(applied, []);
    assert.equal(await readFile(outsideFile, "utf8"), "untouched\n");
    assert.equal((await stat(linkInMem)).isFile(), true);
  } finally {
    await rm(tmp, { recursive: true, force: true });
  }
});
