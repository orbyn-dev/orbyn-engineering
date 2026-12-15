import assert from "node:assert/strict";
import { test } from "node:test";
import { AsyncQueue } from "../../src/asyncQueue.mjs";
import {
  basicAuthHeader,
  mergeDisableBackgroundCompactionEnv,
  opencodeFamily,
  parseUsageLimits,
  probeExternalServer,
  serverCapabilities,
} from "../../src/families/opencode.mjs";
import { bootHost, handshake, settle } from "../support/harness.mjs";

function mockResponse(status, body, contentType = "application/json") {
  const textBody = typeof body === "string" ? body : JSON.stringify(body);
  return {
    status,
    headers: new Headers(contentType ? { "content-type": contentType } : {}),
    text: async () => textBody,
    json: async () => JSON.parse(textBody),
  };
}

// ---- 1. External serverUrl + serverPassword ----

test("probeExternalServer: probes v2 /api/info with UTF-8 Basic auth", async () => {
  const seen = [];
  const fetchImpl = async (url, init) => {
    seen.push({ url, headers: init?.headers });
    return mockResponse(200, { version: "2.3.1", pid: 4242 });
  };
  const password = "pässwörd-🚀";
  const result = await probeExternalServer("http://127.0.0.1:4096/", password, { fetchImpl });
  assert.deepEqual(result, { generation: "v2", version: "2.3.1", pid: 4242 });
  assert.equal(seen.length, 1);
  assert.equal(seen[0].url, "http://127.0.0.1:4096/api/info");
  assert.equal(seen[0].headers.Authorization, basicAuthHeader(password));
  assert.equal(seen[0].headers.Authorization, `Basic ${Buffer.from(`opencode:${password}`, "utf8").toString("base64")}`);
});

test("probeExternalServer: falls back to /global/health for v1 when /api/info returns HTML 200 or 404", async () => {
  const seen = [];
  const fetchImpl = async (url) => {
    seen.push(url);
    if (url.endsWith("/api/info")) return mockResponse(200, "<html>v1 ui</html>", "text/html; charset=utf-8");
    return mockResponse(200, { healthy: true, version: "1.9.4" });
  };
  const result = await probeExternalServer("https://oc.example.com/sub/", "", { fetchImpl });
  assert.deepEqual(result, { generation: "v1", version: "1.9.4" });
  assert.deepEqual(seen, ["https://oc.example.com/sub/api/info", "https://oc.example.com/sub/global/health"]);
});

test("probeExternalServer: returns 'unauthorized' on HTTP 401 and undefined for non-OpenCode", async () => {
  const unauth = await probeExternalServer("http://127.0.0.1:4096", "bad", {
    fetchImpl: async () => mockResponse(401, "nope", "text/plain"),
  });
  assert.equal(unauth, "unauthorized");

  const unknown = await probeExternalServer("http://127.0.0.1:4096", "", {
    fetchImpl: async () => mockResponse(404, "not found", "text/plain"),
  });
  assert.equal(unknown, undefined);

  await assert.rejects(
    probeExternalServer("ftp://127.0.0.1:4096", "", { fetchImpl: async () => mockResponse(200, {}) }),
    (err) => err.kind === "invalid_request",
  );
});

test("external server attach: uses probed server, passes auth, never spawns or stops external server", async () => {
  let launches = 0;
  const makes = [];
  const events = new AsyncQueue();
  events.push({ type: "server.connected", data: {} });
  const client = {
    server: { info: async () => ({ version: "2.3.1", pid: 99 }) },
    session: { create: async () => ({ id: "ses_ext" }), prompt: async () => ({ id: "m1" }), interrupt: async () => ({ interrupted: true }) },
    event: { subscribe: () => events },
  };
  const h = bootHost(
    opencodeFamily({
      loadSdk: async () => ({ OpenCode: { make: (opts) => { makes.push(opts); return client; } } }),
      launch: async () => { launches++; throw new Error("should not launch"); },
      fetchImpl: async (url) => {
        if (url.endsWith("/api/info")) return mockResponse(200, { version: "2.3.1", pid: 99 });
        return mockResponse(404, "");
      },
    }),
  );
  await handshake(h);
  h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "ext-1",
    cwd: "/work",
    options: { serverUrl: "http://127.0.0.1:4096/", serverPassword: "secret" },
  });
  const res = await h.next((f) => f.id === 2);
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.equal(res.result.engineSessionId, "ses_ext");
  assert.equal(res.result.supportsNativeGoals, true);
  assert.equal(res.result.serverVersion, "2.3.1");
  assert.equal(launches, 0);
  assert.equal(makes[0].baseUrl, "http://127.0.0.1:4096");
  assert.equal(makes[0].headers.Authorization, basicAuthHeader("secret"));

  // Closing the session does not drop or stop the external server; reopening reuses it.
  h.send({ id: 3, type: "closeSession", sessionId: "ext-1" });
  assert.equal((await h.next((f) => f.id === 3)).ok, true);
  h.send({
    id: 4,
    type: "open",
    operation: "create",
    sessionId: "ext-2",
    cwd: "/work",
    options: { serverUrl: "http://127.0.0.1:4096/", serverPassword: "secret" },
  });
  assert.equal((await h.next((f) => f.id === 4)).ok, true);
  assert.equal(makes.length, 1, "reused existing external server connection");
});

test("external server attach: HTTP 401 fails open with kind auth", async () => {
  const h = bootHost(
    opencodeFamily({
      loadSdk: async () => ({ OpenCode: { make: () => ({}) } }),
      fetchImpl: async () => mockResponse(401, "unauthorized", "text/plain"),
    }),
  );
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "create", sessionId: "s", cwd: "/work", options: { serverUrl: "http://127.0.0.1:4096", serverPassword: "wrong" } });
  const res = await h.next((f) => f.id === 2);
  assert.equal(res.ok, false);
  assert.equal(res.error.cause.kind, "auth");
});

// ---- 2. Version-gated capabilities & disableBackgroundCompaction ----

test("serverCapabilities and mergeDisableBackgroundCompactionEnv enforce semver gates and safe JSON merge", () => {
  assert.deepEqual(serverCapabilities("2.2.4", "v2"), { supportsNativeGoals: false, supportsDisableBackgroundCompaction: false });
  assert.deepEqual(serverCapabilities("2.2.5", "v2"), { supportsNativeGoals: true, supportsDisableBackgroundCompaction: false });
  assert.deepEqual(serverCapabilities("2.3.1", "v2"), { supportsNativeGoals: true, supportsDisableBackgroundCompaction: true });
  assert.deepEqual(serverCapabilities("2.3.1", "v1"), { supportsNativeGoals: false, supportsDisableBackgroundCompaction: true });

  const envEmpty = {};
  assert.equal(mergeDisableBackgroundCompactionEnv(envEmpty), true);
  assert.deepEqual(JSON.parse(envEmpty.OPENCODE_CONFIG_CONTENT), { compaction: { background: false } });

  const envExisting = { OPENCODE_CONFIG_CONTENT: JSON.stringify({ theme: "dark", compaction: { auto: true } }) };
  assert.equal(mergeDisableBackgroundCompactionEnv(envExisting), true);
  assert.deepEqual(JSON.parse(envExisting.OPENCODE_CONFIG_CONTENT), { theme: "dark", compaction: { auto: true, background: false } });

  const envInvalid = { OPENCODE_CONFIG_CONTENT: "{not valid json" };
  assert.equal(mergeDisableBackgroundCompactionEnv(envInvalid), false);
  assert.equal(envInvalid.OPENCODE_CONFIG_CONTENT, "{not valid json");

  const envArray = { OPENCODE_CONFIG_CONTENT: "[1,2]" };
  assert.equal(mergeDisableBackgroundCompactionEnv(envArray), false);
  assert.equal(envArray.OPENCODE_CONFIG_CONTENT, "[1,2]");
});

test("disableBackgroundCompaction merges OPENCODE_CONFIG_CONTENT at spawn and goal.changed is version-gated", async () => {
  const spawned = [];
  const makeHost = (version) => {
    const events = new AsyncQueue();
    events.push({ type: "server.connected", data: {} });
    const client = {
      server: { info: async () => ({ version }) },
      session: { create: async () => ({ id: "ses_g" }), prompt: async () => ({ id: "m1" }), interrupt: async () => ({ interrupted: true }) },
      event: { subscribe: () => events },
    };
    const h = bootHost(
      opencodeFamily({
        loadSdk: async () => ({ OpenCode: { make: () => client } }),
        launch: async (spec) => {
          spawned.push(spec);
          return { url: "http://127.0.0.1:1", exited: new Promise(() => {}), stop() {} };
        },
      }),
    );
    return { h, events };
  };

  const v225 = makeHost("2.3.1");
  await handshake(v225.h);
  v225.h.send({
    id: 2,
    type: "open",
    operation: "create",
    sessionId: "s1",
    cwd: "/work",
    confinement: { env: { PATH: "/usr/bin", OPENCODE_CONFIG_CONTENT: JSON.stringify({ model: "x", compaction: { retain: 2 } }) } },
    options: { disableBackgroundCompaction: true },
  });
  const open231 = await v225.h.next((f) => f.id === 2);
  assert.equal(open231.ok, true);
  assert.equal(open231.result.supportsNativeGoals, true);
  assert.deepEqual(JSON.parse(spawned[0].env.OPENCODE_CONFIG_CONTENT), { model: "x", compaction: { retain: 2, background: false } });

  v225.events.push({ type: "rpc.opencode.goal.changed", data: { sessionID: "ses_g", goal: { status: "active", summary: "ship" } } });
  const goalFrame = await v225.h.next((f) => f.type === "goal.changed");
  assert.equal(goalFrame.sessionId, "s1");
  assert.deepEqual(goalFrame.goal, { status: "active", summary: "ship" });

  // Older server (< 2.2.5) ignores rpc.opencode.goal.changed cleanly.
  const v2018 = makeHost("2.0.18");
  await handshake(v2018.h);
  v2018.h.send({ id: 2, type: "open", operation: "create", sessionId: "s2", cwd: "/work", options: {} });
  const open2018 = await v2018.h.next((f) => f.id === 2);
  assert.equal(open2018.result.supportsNativeGoals, false);
  v2018.events.push({ type: "rpc.opencode.goal.changed", data: { sessionID: "ses_g", goal: { status: "active" } } });
  await settle();
  assert.equal(v2018.h.all.some((f) => f.type === "goal.changed"), false);
});

// ---- 3. Usage Limits (/api/experimental/usage/limits) ----

test("limits: parses go.* and per-model/combined budgets[], sends Basic auth & directory, and returns null on 404/405/HTML", async () => {
  const checkedAt = "2026-12-15T12:00:00.000Z";
  const resetMs = Date.UTC(2026, 11, 16, 0, 0, 0);
  const sampleBody = {
    location: { directory: "/work" },
    data: {
      workspace: { id: "ws_1", name: "Team", usageURL: "https://opencode.ai/console/ws_1" },
      go: {
        rolling: { percent: 42.5, limited: false, resetsAt: resetMs },
        weekly: { percent: 80, limited: true, resetsAt: resetMs },
        monthly: { percent: 12, limited: false, resetsAt: resetMs },
      },
      budgets: [
        {
          id: "b1",
          limit: 100,
          spent: 50,
          scope: "each",
          per: "model",
          coverage: "models",
          shared: false,
          resetsAt: resetMs,
          models: [
            { providerID: "anthropic", modelID: "claude-4", name: "Claude 4", spent: 25 },
            { providerID: "openai", modelID: "gpt-5", name: "GPT-5", spent: 75 },
          ],
        },
        {
          id: "b2",
          limit: 200,
          spent: 100,
          scope: "combined",
          per: "set",
          coverage: "all",
          shared: true,
          resetsAt: resetMs,
          models: [],
        },
      ],
    },
  };

  const parsed = parseUsageLimits(sampleBody, checkedAt);
  assert.equal(parsed.checkedAt, checkedAt);
  assert.equal(parsed.windows.length, 6);
  assert.deepEqual(parsed.windows[0], { id: "go_rolling", label: "Go session", usedPercent: 42.5, windowMinutes: 300, resetsAt: new Date(resetMs).toISOString() });
  assert.deepEqual(parsed.windows[1], { id: "go_weekly", label: "Go weekly", usedPercent: 100, windowMinutes: 10080, resetsAt: new Date(resetMs).toISOString() });
  assert.deepEqual(parsed.windows[2], { id: "go_monthly", label: "Go monthly", usedPercent: 12, resetsAt: new Date(resetMs).toISOString() });
  assert.equal(parsed.windows[3].id, "budget_b1_anthropic_claude-4");
  assert.equal(parsed.windows[3].usedPercent, 25);
  assert.equal(parsed.windows[4].id, "budget_b1_openai_gpt-5");
  assert.equal(parsed.windows[4].usedPercent, 75);
  assert.equal(parsed.windows[5].id, "budget_b2");
  assert.equal(parsed.windows[5].usedPercent, 50);

  // Full handler test via opencodeFamily
  const requests = [];
  let mode = "ok";
  const client = {
    server: { info: async () => ({ version: "2.3.1" }) },
    session: { create: async () => ({ id: "ses_l" }) },
    event: {
      subscribe: () => {
        const q = new AsyncQueue();
        q.push({ type: "server.connected", data: {} });
        return q;
      },
    },
  };
  const h = bootHost(
    opencodeFamily({
      loadSdk: async () => ({ OpenCode: { make: () => client } }),
      launch: async () => ({ url: "http://127.0.0.1:4111", exited: new Promise(() => {}), stop() {} }),
      fetchImpl: async (url, init) => {
        requests.push({ url, auth: init?.headers?.Authorization });
        if (mode === "404") return mockResponse(404, "not found", "text/plain");
        if (mode === "405") return mockResponse(405, "method not allowed", "text/plain");
        if (mode === "html") return mockResponse(200, "<!doctype html>", "text/html");
        return mockResponse(200, sampleBody);
      },
    }),
  );
  await handshake(h);
  h.send({ id: 2, type: "limits", cwd: "/work/" });
  const okRes = await h.next((f) => f.id === 2);
  assert.equal(okRes.ok, true);
  assert.equal(okRes.result.windows.length, 6);
  assert.equal(requests[0].url, "http://127.0.0.1:4111/api/experimental/usage/limits?location%5Bdirectory%5D=%2Fwork");
  assert.match(requests[0].auth, /^Basic /);

  for (const [id, m] of [[3, "404"], [4, "405"], [5, "html"]]) {
    mode = m;
    h.send({ id, type: "limits", cwd: "/work" });
    const res = await h.next((f) => f.id === id);
    assert.equal(res.ok, true);
    assert.equal(res.result, null, `expected null on ${m}`);
  }
});
