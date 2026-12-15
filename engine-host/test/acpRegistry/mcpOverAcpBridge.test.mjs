import assert from "node:assert/strict";
import { test } from "node:test";
import {
  createMcpOverAcpBridge,
  MAX_CONNECTIONS,
  MAX_MESSAGE_BYTES,
} from "../../src/families/acpRegistry/mcpOverAcpBridge.mjs";

function jsonResponse(body, { status = 200, headers = {} } = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json", ...headers },
  });
}

function sseResponse(events, { status = 200, headers = {} } = {}) {
  const encoder = new TextEncoder();
  const stream = new ReadableStream({
    start(controller) {
      for (const event of events) {
        controller.enqueue(encoder.encode(event));
      }
      controller.close();
    },
  });
  return new Response(stream, {
    status,
    headers: { "content-type": "text/event-stream", ...headers },
  });
}

test("mcpOverAcpBridge: connect validates serverId and enforces MAX_CONNECTIONS = 16", async () => {
  const bridge = createMcpOverAcpBridge({
    servers: [{ serverId: "orbyn-mcp", endpoint: "http://127.0.0.1:9999/mcp" }],
    fetchImpl: async () => jsonResponse({ jsonrpc: "2.0", id: 1, result: {} }),
  });

  await assert.rejects(() => bridge.connect({ serverId: "unknown" }), /Unknown ACP MCP server/);
  await assert.rejects(() => bridge.connect({}), /Unknown ACP MCP server/);

  const ids = [];
  for (let i = 0; i < MAX_CONNECTIONS; i += 1) {
    const res = await bridge.connect({ serverId: "orbyn-mcp" });
    assert.equal(typeof res.connectionId, "string");
    ids.push(res.connectionId);
  }
  await assert.rejects(() => bridge.connect({ serverId: "orbyn-mcp" }), /Too many MCP-over-ACP connections/);
  assert.equal(bridge.connectionCount, MAX_CONNECTIONS);
  await bridge.dispose();
  assert.equal(bridge.connectionCount, 0);
});

test("mcpOverAcpBridge: message, notification, SSE parsing, and -32603 on inner error", async () => {
  const calls = [];
  const bridge = createMcpOverAcpBridge({
    servers: {
      srv: { endpoint: "http://127.0.0.1:9999/mcp", authorization: "Bearer tok" },
    },
    fetchImpl: async (url, init) => {
      const body = init.body ? JSON.parse(init.body) : null;
      calls.push({ method: init.method, headers: init.headers, body, url });
      if (body?.method === "initialize") {
        return jsonResponse(
          { jsonrpc: "2.0", id: body.id, result: { protocolVersion: "2025-03-26" } },
          { headers: { "mcp-session-id": "sess-42" } },
        );
      }
      if (body?.method === "notifications/initialized") {
        return new Response(null, { status: 202 });
      }
      if (body?.method === "tools/list") {
        return sseResponse([
          `event: message\ndata: ${JSON.stringify({ jsonrpc: "2.0", id: body.id, result: { tools: ["a"] } })}\n\n`,
        ]);
      }
      if (body?.method === "tools/fail") {
        return jsonResponse({ jsonrpc: "2.0", id: body.id, error: { code: -32001, message: "boom" } });
      }
      if (init.method === "DELETE") {
        return new Response(null, { status: 404 });
      }
      return new Response(null, { status: 500 });
    },
  });

  const { connectionId } = await bridge.connect({ serverId: "srv" });
  const initResult = await bridge.message({ connectionId, method: "initialize", params: {} });
  assert.deepEqual(initResult, { protocolVersion: "2025-03-26" });

  await bridge.notification({ connectionId, method: "notifications/initialized" });
  assert.equal(calls[1].body.id, undefined);
  assert.equal(calls[1].headers["mcp-session-id"], "sess-42");
  assert.equal(calls[1].headers["mcp-protocol-version"], "2025-03-26");

  const listResult = await bridge.message({ connectionId, method: "tools/list" });
  assert.deepEqual(listResult, { tools: ["a"] });

  await assert.rejects(
    () => bridge.message({ connectionId, method: "tools/fail" }),
    (err) => err.code === -32603 && /boom/.test(err.message),
  );

  await assert.rejects(
    () => bridge.message({ connectionId, method: "tools/http500" }),
    (err) => err.code === -32603 && /HTTP 500/.test(err.message),
  );

  // 404 on DELETE is accepted.
  const disc = await bridge.disconnect({ connectionId });
  assert.deepEqual(disc, {});
  assert.equal(calls.at(-1).method, "DELETE");
  assert.equal(calls.at(-1).headers["mcp-session-id"], "sess-42");
});

test("mcpOverAcpBridge: per-connection init mutex serializes until protocolVersion negotiated", async () => {
  const order = [];
  let releaseInit;
  let markInitStarted;
  const initStarted = new Promise((resolve) => {
    markInitStarted = resolve;
  });
  const initGate = new Promise((resolve) => {
    releaseInit = resolve;
  });

  const bridge = createMcpOverAcpBridge({
    servers: [{ serverId: "s", endpoint: "http://127.0.0.1/mcp" }],
    fetchImpl: async (_url, init) => {
      const body = JSON.parse(init.body);
      order.push(`start:${body.method}`);
      if (body.method === "initialize") {
        markInitStarted();
        await initGate;
        order.push("end:initialize");
        return jsonResponse(
          { jsonrpc: "2.0", id: body.id, result: { protocolVersion: "2025-03-26" } },
          { headers: { "mcp-session-id": "s1" } },
        );
      }
      order.push(`end:${body.method}`);
      return jsonResponse({ jsonrpc: "2.0", id: body.id, result: { ok: true } });
    },
  });

  const { connectionId } = await bridge.connect({ serverId: "s" });
  const p1 = bridge.message({ connectionId, method: "initialize" });
  const p2 = bridge.message({ connectionId, method: "tools/list" });
  await initStarted;
  await Promise.resolve();
  assert.deepEqual(order, ["start:initialize"]);
  releaseInit();
  await Promise.all([p1, p2]);
  assert.deepEqual(order, ["start:initialize", "end:initialize", "start:tools/list", "end:tools/list"]);
});

test("mcpOverAcpBridge: enforces MAX_MESSAGE_BYTES and stopCalls aborts in-flight calls", async () => {
  const bridge = createMcpOverAcpBridge({
    servers: [{ serverId: "s", endpoint: "http://127.0.0.1/mcp" }],
    fetchImpl: (_url, init) =>
      new Promise((_resolve, reject) => {
        init.signal?.addEventListener("abort", () => reject(new Error("aborted")), { once: true });
      }),
  });
  const { connectionId } = await bridge.connect({ serverId: "s" });

  await assert.rejects(
    () => bridge.message({ connectionId, method: "big", params: { blob: "x".repeat(MAX_MESSAGE_BYTES) } }),
    /exceeds 8 MiB/,
  );

  const pending = bridge.message({ connectionId, method: "slow" });
  bridge.stopCalls();
  await assert.rejects(() => pending, /stopped/);
});

test("mcpOverAcpBridge: disconnect timeout restores connection for retry/dispose", async () => {
  let deleteAttempts = 0;
  const bridge = createMcpOverAcpBridge({
    servers: [{ serverId: "s", endpoint: "http://127.0.0.1/mcp" }],
    disconnectTimeoutMs: 40,
    fetchImpl: (_url, init) => {
      if (init.method === "POST") {
        const body = JSON.parse(init.body);
        return Promise.resolve(
          jsonResponse(
            { jsonrpc: "2.0", id: body.id, result: { protocolVersion: "2025-03-26" } },
            { headers: { "mcp-session-id": "s-timeout" } },
          ),
        );
      }
      deleteAttempts += 1;
      if (deleteAttempts === 1) {
        return new Promise(() => {}); // hangs until timeout
      }
      return Promise.resolve(new Response(null, { status: 200 }));
    },
  });
  const { connectionId } = await bridge.connect({ serverId: "s" });
  await bridge.message({ connectionId, method: "initialize" });

  await assert.rejects(() => bridge.disconnect({ connectionId }), /did not answer disconnect/);
  assert.equal(bridge.connectionCount, 1);
  await bridge.dispose();
  assert.equal(bridge.connectionCount, 0);
  assert.equal(deleteAttempts, 2);
});
