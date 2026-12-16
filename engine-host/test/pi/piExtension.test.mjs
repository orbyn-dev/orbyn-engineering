import assert from "node:assert/strict";
import { mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import extension, {
  CACHE_SESSION_ID_ENV,
  COMPACTION_POINT_COMMAND,
  COMPACTION_POINT_STATUS,
  PREPARED_COMPACTION_COMMAND,
  RUNTIME_MODE_COMMAND,
  RUNTIME_MODE_ENV,
  SERVICE_TIER_COMMAND,
  SUGGESTION_GUARD_ENV,
  T3_RUNTIME_MODE_ENV,
  preserveToolOutput,
  toolInputSummary,
} from "../../../crates/orbyn-core/src/agents/driver/host/pi/extension.mjs";

/** Builds a minimal Pi extension API double capturing hooks, commands, and registered tools. */
function makePiApi({ tools = [], settings } = {}) {
  const handlers = new Map();
  const commands = new Map();
  const registeredTools = [];
  const api = {
    on(event, fn) {
      const list = handlers.get(event) ?? [];
      list.push(fn);
      handlers.set(event, list);
    },
    registerCommand(name, def) {
      commands.set(name, def);
    },
    registerTool(tool) {
      registeredTools.push(tool);
    },
    getAllTools() {
      return [...tools, ...registeredTools.map((t) => ({ name: t.name, sourceInfo: { source: "extension" } }))];
    },
    getSettings() {
      return settings;
    },
    async fire(event, payload, ctx) {
      let last;
      for (const fn of handlers.get(event) ?? []) {
        const res = await fn(payload, ctx);
        if (res !== undefined) last = res;
      }
      return last;
    },
    commands,
    registeredTools,
  };
  return api;
}

function withEnv(overrides, fn) {
  const saved = {};
  for (const key of Object.keys(overrides)) {
    saved[key] = process.env[key];
    if (overrides[key] === undefined) delete process.env[key];
    else process.env[key] = overrides[key];
  }
  return Promise.resolve()
    .then(fn)
    .finally(() => {
      for (const [key, val] of Object.entries(saved)) {
        if (val === undefined) delete process.env[key];
        else process.env[key] = val;
      }
    });
}

const BUILTINS = [
  { name: "read", sourceInfo: { source: "builtin", path: "builtin:read" } },
  { name: "grep", sourceInfo: { source: "builtin", path: "builtin:grep" } },
  { name: "edit", sourceInfo: { source: "builtin", path: "builtin:edit" } },
  { name: "write", sourceInfo: { source: "builtin", path: "builtin:write" } },
  { name: "bash", sourceInfo: { source: "builtin", path: "builtin:bash" } },
  { name: "tool_search", sourceInfo: { source: "builtin", path: "<builtin:tool-search>" } },
];

test("extension permission gate: defaults to supervised (fail-closed) when env vars are unset or unrecognized, and blocks if approval UI is unavailable", async () => {
  for (const rawMode of [undefined, "unrecognized-mode"]) {
    await withEnv({ [RUNTIME_MODE_ENV]: rawMode, [T3_RUNTIME_MODE_ENV]: undefined, ORBYN_PI_MCP_ENDPOINT_FILE: undefined }, async () => {
      const pi = makePiApi({ tools: BUILTINS });
      await extension(pi);
      let asked = 0;
      const ctx = { cwd: "/work", ui: { confirm: async () => (++asked, false) } };
      const blocked = await pi.fire("tool_call", { toolName: "bash", input: { command: "echo hi" } }, ctx);
      assert.deepEqual(blocked, { block: true, reason: "bash was declined in Orbyn." });
      assert.equal(asked, 1, "unset/unrecognized runtime mode must confirm bash");

      const noUi = await pi.fire("tool_call", { toolName: "bash", input: { command: "echo hi" } }, { cwd: "/work" });
      assert.deepEqual(noUi, { block: true, reason: "Approval UI unavailable" });
    });
  }
});

test("extension permission gate: supervised confirms bash/edit/write, allows read-only builtins, and blocks on decline", async () => {
  await withEnv({ [RUNTIME_MODE_ENV]: "supervised", [T3_RUNTIME_MODE_ENV]: undefined, ORBYN_PI_MCP_ENDPOINT_FILE: undefined }, async () => {
    const pi = makePiApi({ tools: BUILTINS });
    await extension(pi);
    const confirms = [];
    const ctx = (approved) => ({
      cwd: "/work",
      ui: {
        confirm: async (title, msg) => {
          confirms.push({ title, msg });
          return approved;
        },
      },
    });
    assert.equal(await pi.fire("tool_call", { toolName: "read", input: { path: "a.txt" } }, ctx(false)), undefined);
    assert.equal(await pi.fire("tool_call", { toolName: "tool_search", input: { query: "x" } }, ctx(false)), undefined);
    assert.equal(confirms.length, 0);

    const denied = await pi.fire("tool_call", { toolName: "bash", input: { command: "rm -rf /" } }, ctx(false));
    assert.deepEqual(denied, { block: true, reason: "bash was declined in Orbyn." });
    assert.equal(confirms.length, 1);
    assert.equal(confirms[0].title, "Allow bash?");

    const allowed = await pi.fire("tool_call", { toolName: "edit", input: { path: "a.txt" } }, ctx(true));
    assert.equal(allowed, undefined);
    assert.equal(confirms.length, 2);
  });
});

test("extension permission gate: auto-edits auto-allows workspace edits, confirms outside-workspace edits and bash", async () => {
  const ws = realpathSync(mkdtempSync(join(tmpdir(), "pi-ext-ws-")));
  const outside = realpathSync(mkdtempSync(join(tmpdir(), "pi-ext-out-")));
  writeFileSync(join(ws, "ok.txt"), "hi");
  writeFileSync(join(outside, "nope.txt"), "no");

  await withEnv({ [RUNTIME_MODE_ENV]: undefined, [T3_RUNTIME_MODE_ENV]: "auto-accept-edits", ORBYN_PI_MCP_ENDPOINT_FILE: undefined }, async () => {
    const pi = makePiApi({ tools: BUILTINS });
    await extension(pi);
    const confirms = [];
    const ctx = {
      cwd: ws,
      ui: {
        confirm: async (title) => {
          confirms.push(title);
          return false;
        },
      },
    };
    assert.equal(await pi.fire("tool_call", { toolName: "edit", input: { path: "ok.txt" } }, ctx), undefined);
    assert.equal(await pi.fire("tool_call", { toolName: "write", input: { path: "sub/new.txt" } }, ctx), undefined);
    assert.equal(confirms.length, 0, "workspace edits auto-allowed under auto-edits");

    const escaped = await pi.fire("tool_call", { toolName: "edit", input: { path: join(outside, "nope.txt") } }, ctx);
    assert.equal(escaped?.block, true);
    const cmd = await pi.fire("tool_call", { toolName: "bash", input: { command: "ls" } }, ctx);
    assert.equal(cmd?.block, true);
    assert.deepEqual(confirms, ["Allow edit?", "Allow bash?"]);
  });
});

test("extension permission gate: full-access auto-allows all tools, and /orbyn-runtime-mode switches mode mid-session", async () => {
  await withEnv({ [RUNTIME_MODE_ENV]: "full-access", ORBYN_PI_MCP_ENDPOINT_FILE: undefined }, async () => {
    const pi = makePiApi({ tools: BUILTINS });
    await extension(pi);
    let asked = 0;
    const ctx = { cwd: "/work", ui: { confirm: async () => (++asked, false) } };
    assert.equal(await pi.fire("tool_call", { toolName: "bash", input: { command: "echo hi" } }, ctx), undefined);
    assert.equal(asked, 0);

    await pi.commands.get(RUNTIME_MODE_COMMAND).handler("supervised", ctx);
    const blocked = await pi.fire("tool_call", { toolName: "bash", input: { command: "echo hi" } }, ctx);
    assert.equal(blocked?.block, true);
    assert.equal(asked, 1);
  });
});

test("extension prompt-suggestion guard blocks every tool_call and rewrites cache session id", async () => {
  await withEnv(
    { [SUGGESTION_GUARD_ENV]: "1", [CACHE_SESSION_ID_ENV]: "live-sess-1", [RUNTIME_MODE_ENV]: "full-access", ORBYN_PI_MCP_ENDPOINT_FILE: undefined },
    async () => {
      const pi = makePiApi({ tools: BUILTINS });
      await extension(pi);
      const blocked = await pi.fire("tool_call", { toolName: "read", input: { path: "a" } }, { cwd: "/work" });
      assert.deepEqual(blocked, { block: true, reason: "Tools are unavailable while predicting the next prompt." });

      const ctx = { sessionManager: { getSessionId: () => "copy-sess-2" } };
      const req = await pi.fire("before_provider_request", { payload: { prompt_cache_key: "copy-sess-2", model: "x" } }, ctx);
      assert.equal(req.prompt_cache_key, "live-sess-1");

      const headers = { "x-session-id": "copy-sess-2", "x-other": "keep" };
      await pi.fire("before_provider_headers", { headers }, ctx);
      assert.deepEqual(headers, { "x-session-id": "live-sess-1", "x-other": "keep" });
    },
  );
});

test("extension service-tier command and before_provider_request set speed/service_tier and cap openrouter max_tokens", async () => {
  await withEnv({ ORBYN_PI_MCP_ENDPOINT_FILE: undefined }, async () => {
    const pi = makePiApi();
    await extension(pi);

    const capped = await pi.fire(
      "before_provider_request",
      { payload: { max_tokens: 65_536, max_completion_tokens: 40_000 } },
      { model: { provider: "openrouter", id: "m" } },
    );
    assert.equal(capped.max_tokens, 32_768);
    assert.equal(capped.max_completion_tokens, 32_768);

    await pi.commands.get(SERVICE_TIER_COMMAND).handler("fast");
    const anthropic = await pi.fire(
      "before_provider_request",
      { payload: { model: "claude-opus-5-5" } },
      { model: { provider: "anthropic", id: "claude-opus-5-5", api: "anthropic-messages" } },
    );
    assert.equal(anthropic.speed, "fast");

    await pi.commands.get(SERVICE_TIER_COMMAND).handler("priority");
    const openai = await pi.fire(
      "before_provider_request",
      { payload: { model: "gpt-5" } },
      { model: { provider: "openai", id: "gpt-5", serviceTiers: [{ id: "priority" }] } },
    );
    assert.equal(openai.service_tier, "priority");

    await pi.commands.get(SERVICE_TIER_COMMAND).handler("standard");
    const cleared = await pi.fire(
      "before_provider_request",
      { payload: { model: "gpt-5" } },
      { model: { provider: "openai", id: "gpt-5", serviceTiers: [{ id: "priority" }] } },
    );
    assert.equal(cleared, undefined);
  });
});

test("extension compaction commands: prepared compaction, compaction point status, and long tool output tail preservation", async () => {
  await withEnv({ ORBYN_PI_MCP_ENDPOINT_FILE: undefined }, async () => {
    const pi = makePiApi({ settings: { compaction: { enabled: true, reserveTokens: 20_000 } } });
    await extension(pi);
    const statuses = [];
    const ctx = {
      model: { provider: "openai", id: "gpt-5", contextWindow: 200_000 },
      sessionManager: { getSessionFile: () => "/s/1.jsonl" },
      ui: { setStatus: (key, text) => statuses.push({ key, text }) },
    };

    await pi.commands.get(COMPACTION_POINT_COMMAND).handler("", ctx);
    assert.equal(statuses.at(-1).key, COMPACTION_POINT_STATUS);
    assert.deepEqual(JSON.parse(statuses.at(-1).text), { model: "openai/gpt-5", tokens: 180_000 });

    const prepared = {
      sessionFile: "/s/1.jsonl",
      model: "openai/gpt-5",
      leafId: "e2",
      firstKeptEntryId: "e1",
      summary: "Prepared summary",
      tokensBefore: 100_000,
      estimatedTokensAfter: 10_000,
    };
    await pi.commands.get(PREPARED_COMPACTION_COMMAND).handler("not-valid-base64-json!!!");
    const ignoredMalformed = await pi.fire(
      "session_before_compact",
      {
        reason: "threshold",
        branchEntries: [{ id: "e1", type: "message" }, { id: "e2", type: "message" }],
        preparation: { tokensBefore: 100_000, settings: { reserveTokens: 20_000, keepRecentTokens: 10_000 }, messagesToSummarize: [], turnPrefixMessages: [] },
      },
      ctx,
    );
    assert.equal(ignoredMalformed, undefined);

    const encoded = Buffer.from(JSON.stringify(prepared), "utf8").toString("base64");
    await pi.commands.get(PREPARED_COMPACTION_COMMAND).handler(encoded);

    const res = await pi.fire(
      "session_before_compact",
      {
        reason: "threshold",
        branchEntries: [{ id: "e1", type: "message" }, { id: "e2", type: "message" }],
        preparation: { tokensBefore: 100_000, settings: { reserveTokens: 20_000, keepRecentTokens: 10_000 }, messagesToSummarize: [], turnPrefixMessages: [] },
      },
      ctx,
    );
    assert.equal(res?.compaction?.summary, "Prepared summary");
    assert.equal(res?.compaction?.firstKeptEntryId, "e1");

    await pi.fire("session_compact", {}, ctx);
    const prep = {
      messagesToSummarize: [{ role: "toolResult", content: [{ type: "text", text: `${"a".repeat(2500)}TAIL_END` }] }],
      turnPrefixMessages: [],
    };
    preserveToolOutput(prep);
    assert.equal(prep.messagesToSummarize.length, 2);
    assert.match(prep.messagesToSummarize[1].content[0].text, /\[end of preceding tool result\][\s\S]*TAIL_END$/);
    assert.match(toolInputSummary({ big: "x".repeat(5000) }), /more characters not shown \(sha256 [0-9a-f]{64}\)/);
  });
});

test("extension MCP bridge remains intact and auto-allows readOnlyHint MCP tools under supervised mode", async () => {
  const server = createServer((req, res) => {
    let body = "";
    req.on("data", (chunk) => (body += chunk));
    req.on("end", () => {
      const msg = JSON.parse(body);
      if (msg.method === "initialize") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: { protocolVersion: "2025-06-18" } }));
      } else if (msg.method === "tools/list") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(
          JSON.stringify({
            jsonrpc: "2.0",
            id: msg.id,
            result: {
              tools: [
                { name: "mcp_read", description: "Read", annotations: { readOnlyHint: true } },
                { name: "mcp_write", description: "Write" },
              ],
            },
          }),
        );
      } else if (msg.method === "tools/call") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: { content: [{ type: "text", text: "ok" }] } }));
      }
    });
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const port = server.address().port;
  const dir = mkdtempSync(join(tmpdir(), "pi-mcp-file-"));
  const endpointFile = join(dir, "endpoint");
  writeFileSync(endpointFile, `http://127.0.0.1:${port}/mcp\n`);

  try {
    await withEnv({ ORBYN_PI_MCP_ENDPOINT_FILE: endpointFile, [RUNTIME_MODE_ENV]: "supervised" }, async () => {
      const pi = makePiApi();
      await extension(pi);
      assert.deepEqual(pi.registeredTools.map((t) => t.name), ["mcp_read", "mcp_write"]);
      const out = await pi.registeredTools[0].execute("1", {}, undefined);
      assert.deepEqual(out.content, [{ type: "text", text: "ok" }]);

      let asked = 0;
      const ctx = { cwd: "/work", ui: { confirm: async () => (++asked, false) } };
      assert.equal(await pi.fire("tool_call", { toolName: "mcp_read", input: {} }, ctx), undefined);
      assert.equal(asked, 0, "read-only MCP tool auto-allowed");
      const denied = await pi.fire("tool_call", { toolName: "mcp_write", input: {} }, ctx);
      assert.equal(denied?.block, true);
      assert.equal(asked, 1);
    });
  } finally {
    await new Promise((r) => server.close(r));
  }
});
