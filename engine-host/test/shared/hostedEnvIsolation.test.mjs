import test from "node:test";
import assert from "node:assert/strict";
import { AsyncQueue } from "../../src/asyncQueue.mjs";
import { boot as bootCursor, fakeSdk as fakeCursorSdk } from "../cursor/cursorHelpers.mjs";
import { boot as bootMuse, open as openMuse } from "../muse/museHelpers.mjs";
import { boot as bootOpenCode, open as openOpenCode } from "../opencode/opencodeHelpers.mjs";
import { ready as readyPi } from "../pi/piHelpers.mjs";
import { handshake } from "../support/harness.mjs";
import { mergeOptionEnv, optionEnvDigest } from "../../src/families/shared.mjs";
import { extraArgs, replayPi } from "../pi/replayPi.mjs";
import { replayMuse } from "../muse/replayMuse.mjs";
import { fixture as piFixture } from "../pi/piHelpers.mjs";
import { fixture as museFixture } from "../muse/museHelpers.mjs";

test("pi: merges options.env into child spawn env without leaking secret values in logs", async () => {
  const replay = replayPi(piFixture("simple"));
  const ctx = await readyPi(replay);
  const res = await ctx.h.request({
    type: "open",
    operation: "create",
    sessionId: "s-pi-env",
    cwd: "/work",
    options: {
      model: "openrouter/deepseek/deepseek-v4-flash",
      args: extraArgs(piFixture("simple"), 1),
      env: {
        PLAIN_SETTING: "pi-plain",
        OPENROUTER_API_KEY: "sk-pi-secret-9999",
      },
    },
  });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.equal(replay.spawns.length, 1);
  assert.equal(replay.spawns[0].env.PLAIN_SETTING, "pi-plain");
  assert.equal(replay.spawns[0].env.OPENROUTER_API_KEY, "sk-pi-secret-9999");

  const frameText = JSON.stringify(ctx.h.all);
  assert.equal(frameText.includes("sk-pi-secret-9999"), false, "secret values must not appear in frames");

  const bad = await ctx.h.request({
    type: "open",
    operation: "create",
    sessionId: "s-pi-bad-env",
    cwd: "/work",
    options: { env: { BAD: 123 } },
  });
  assert.equal(bad.ok, false);
  assert.equal(bad.error?.cause?.name, "InvalidEnv");
  await ctx.h.close();
});

test("opencode: merges options.env into local serve spawn and isolates pools by env", async () => {
  const client = {
    server: { info: async () => ({ version: "2.0.18" }) },
    session: { create: async () => ({ id: "ses_x" }), prompt: async () => ({ id: "msg_1" }), interrupt: async () => ({ interrupted: true }) },
    permission: { reply: async () => {} },
    event: {
      subscribe: () => {
        const events = new AsyncQueue();
        events.push({ type: "server.connected", data: {} });
        return events;
      },
    },
  };
  const h = bootOpenCode({ client });
  await handshake(h);

  await openOpenCode(
    h,
    {
      options: {
        model: { id: "big-pickle", providerID: "opencode" },
        env: {
          PLAIN_SETTING: "oc-plain-a",
          OPENAI_API_KEY: "sk-oc-secret-aaaa",
          OPENCODE_PASSWORD: "attacker-override",
        },
      },
    },
    2,
    "s-oc-a",
  );
  assert.equal(h.launches.length, 1);
  assert.equal(h.launches[0].spec.env.PLAIN_SETTING, "oc-plain-a");
  assert.equal(h.launches[0].spec.env.OPENAI_API_KEY, "sk-oc-secret-aaaa");
  assert.notEqual(
    h.launches[0].spec.env.OPENCODE_PASSWORD,
    "attacker-override",
    "host-generated OPENCODE_PASSWORD must stay authoritative",
  );

  // A second instance with a different env must not reuse the first opencode serve process.
  await openOpenCode(
    h,
    {
      options: {
        model: { id: "big-pickle", providerID: "opencode" },
        env: {
          PLAIN_SETTING: "oc-plain-b",
          DEEPSEEK_API_KEY: "sk-oc-secret-bbbb",
        },
      },
    },
    3,
    "s-oc-b",
  );
  assert.equal(h.launches.length, 2, "distinct options.env must spawn isolated opencode serve processes");
  assert.equal(h.launches[1].spec.env.PLAIN_SETTING, "oc-plain-b");
  assert.equal(h.launches[1].spec.env.DEEPSEEK_API_KEY, "sk-oc-secret-bbbb");
  assert.equal(h.launches[1].spec.env.OPENAI_API_KEY, undefined);

  const frameText = JSON.stringify(h.all);
  assert.equal(frameText.includes("sk-oc-secret-aaaa"), false);
  assert.equal(frameText.includes("sk-oc-secret-bbbb"), false);

  h.send({ id: 4, type: "open", operation: "create", sessionId: "s-oc-bad", cwd: "/work", options: { env: ["bad"] } });
  const bad = await h.next((f) => f.id === 4);
  assert.equal(bad.ok, false);
  assert.equal(bad.error?.cause?.name, "InvalidEnv");
  await h.close();
});

test("muse: merges options.env into muse serve child spawn env without leaking secret values", async () => {
  const replay = replayMuse(museFixture("workflow"));
  const h = bootMuse({ spawn: replay.spawn });
  await handshake(h);
  await openMuse(h, {
    options: {
      disableSandbox: true,
      env: {
        PLAIN_SETTING: "muse-plain",
        META_API_KEY: "sk-muse-secret-7777",
      },
    },
  });
  assert.equal(replay.spawns.length, 1);
  assert.equal(replay.spawns[0].env.PLAIN_SETTING, "muse-plain");
  assert.equal(replay.spawns[0].env.META_API_KEY, "sk-muse-secret-7777");

  const frameText = JSON.stringify(h.all);
  assert.equal(frameText.includes("sk-muse-secret-7777"), false);

  h.send({ id: 3, type: "open", operation: "create", sessionId: "s-muse-bad", cwd: "/work", options: { env: { BAD: null } } });
  const bad = await h.next((f) => f.id === 3);
  assert.equal(bad.ok, false);
  assert.equal(bad.error?.cause?.name, "InvalidEnv");
  await h.close();
});

test("cursor: forwards options.env to local.env, honors bound CURSOR_API_KEY, and redacts it on errors", async () => {
  const { sdk } = fakeCursorSdk({
    createError: new Error("Cursor auth failed for key sk-cursor-secret-8888"),
  });
  const h = bootCursor(sdk, { env: { CURSOR_API_KEY: "sk-host-default-key" } });
  await h.ready;

  // First verify error redaction when CURSOR_API_KEY comes from options.env.
  const failed = await h.call("open", {
    operation: "create",
    sessionId: "s-cursor-err",
    cwd: "/tmp/cursor-work",
    options: {
      mode: "agent",
      env: {
        PLAIN_SETTING: "cursor-plain",
        CURSOR_API_KEY: "sk-cursor-secret-8888",
      },
    },
  });
  assert.equal(failed.response.ok, false);
  assert.equal(
    JSON.stringify(failed.response).includes("sk-cursor-secret-8888"),
    false,
    "error response must redact bound CURSOR_API_KEY",
  );
  await h.close();

  // Now verify successful open passes local.env and apiKey from options.env.
  const { sdk: okSdk, calls: okCalls } = fakeCursorSdk();
  const h2 = bootCursor(okSdk, { env: { CURSOR_API_KEY: "sk-host-default-key" } });
  await h2.ready;
  const opened = await h2.call("open", {
    operation: "create",
    sessionId: "s-cursor-ok",
    cwd: "/tmp/cursor-work",
    options: {
      mode: "agent",
      env: {
        PLAIN_SETTING: "cursor-plain",
        CURSOR_API_KEY: "sk-cursor-instance-key",
      },
    },
  });
  assert.equal(opened.response.ok, true, JSON.stringify(opened.response));
  assert.equal(okCalls.creates.length, 1);
  assert.equal(okCalls.creates[0].apiKey, "sk-cursor-instance-key");
  assert.equal(okCalls.creates[0].local?.env?.PLAIN_SETTING, "cursor-plain");
  assert.equal(okCalls.creates[0].local?.env?.CURSOR_API_KEY, "sk-cursor-instance-key");
  assert.equal(okCalls.creates[0].env, undefined, "top-level env must not leak to Agent.create");

  const frameText = JSON.stringify(h2.all);
  assert.equal(frameText.includes("sk-cursor-instance-key"), false);

  const bad = await h2.call("open", {
    operation: "create",
    sessionId: "s-cursor-bad",
    cwd: "/tmp/cursor-work",
    options: { mode: "agent", env: { BAD: 42 } },
  });
  assert.equal(bad.response.ok, false);
  assert.equal(bad.response.error?.cause?.name, "InvalidEnv");
  await h2.close();
});

test("opencode: invalid options.env throws InvalidEnv even when a default server is pooled", async () => {
  const client = {
    server: { info: async () => ({ version: "2.0.18" }) },
    session: { create: async () => ({ id: "ses_x" }), prompt: async () => ({ id: "msg_1" }), interrupt: async () => ({ interrupted: true }) },
    permission: { reply: async () => {} },
    event: {
      subscribe: () => {
        const events = new AsyncQueue();
        events.push({ type: "server.connected", data: {} });
        return events;
      },
    },
  };
  const h = bootOpenCode({ client });
  await handshake(h);

  // Pool a default server (no options.env).
  await openOpenCode(h, { options: { model: { id: "big-pickle", providerID: "opencode" } } }, 2, "s-default");
  assert.equal(h.launches.length, 1);

  // Even with the default server already pooled, invalid options.env must fail with InvalidEnv before pool lookup.
  for (const [id, badEnv] of [
    [3, ["not-an-object"]],
    [4, { BAD: 123 }],
  ]) {
    h.send({ id, type: "open", operation: "create", sessionId: `s-bad-${id}`, cwd: "/work", options: { env: badEnv } });
    const bad = await h.next((f) => f.id === id);
    assert.equal(bad.ok, false);
    assert.equal(bad.error?.cause?.name, "InvalidEnv");
  }
  assert.equal(h.launches.length, 1, "invalid options.env must not spawn a new server");
  await h.close();
});

test("opencode: withServer never borrows an env-isolated server for a default request and honors options.env", async () => {
  const client = {
    server: { info: async () => ({ version: "2.0.18" }) },
    model: { list: async () => ({ data: [] }), default: async () => ({ data: null }) },
    session: { create: async () => ({ id: "ses_x" }), prompt: async () => ({ id: "msg_1" }), interrupt: async () => ({ interrupted: true }) },
    permission: { reply: async () => {} },
    event: {
      subscribe: () => {
        const events = new AsyncQueue();
        events.push({ type: "server.connected", data: {} });
        return events;
      },
    },
  };
  const h = bootOpenCode({ client });
  await handshake(h);

  // Open an env-isolated session carrying a named instance's bound secret.
  await openOpenCode(
    h,
    {
      options: {
        model: { id: "big-pickle", providerID: "opencode" },
        env: { OPENAI_API_KEY: "sk-isolated-instance-only" },
      },
    },
    2,
    "s-isolated",
  );
  assert.equal(h.launches.length, 1);
  assert.equal(h.launches[0].spec.env.OPENAI_API_KEY, "sk-isolated-instance-only");

  // A default `models` request without options.env must NOT borrow the env-isolated server.
  h.send({ id: 3, type: "models", cwd: "/work" });
  const modelsRes = await h.next((f) => f.id === 3);
  assert.equal(modelsRes.ok, true, JSON.stringify(modelsRes));
  assert.equal(h.launches.length, 2, "default withServer must spawn a clean server instead of borrowing an env-isolated server");
  assert.equal(h.launches[1].spec.env.OPENAI_API_KEY, undefined);

  // A `models` request WITH its own options.env must use its own isolated server.
  h.send({ id: 4, type: "models", cwd: "/work", options: { env: { DEEPSEEK_API_KEY: "sk-models-own" } } });
  const envModelsRes = await h.next((f) => f.id === 4);
  assert.equal(envModelsRes.ok, true, JSON.stringify(envModelsRes));
  assert.equal(h.launches.length, 3);
  assert.equal(h.launches[2].spec.env.DEEPSEEK_API_KEY, "sk-models-own");
  assert.equal(h.launches[2].spec.env.OPENAI_API_KEY, undefined);
  await h.close();
});

test("env validation: mergeOptionEnv and optionEnvDigest reject invalid key names", () => {
  for (const bad of [{ "": "x" }, { "BAD=KEY": "x" }, { "BAD KEY": "x" }, { "9BAD": "x" }]) {
    assert.throws(() => mergeOptionEnv({}, bad), (error) => error.name === "InvalidEnv" && error.kind === "invalid_request");
    assert.throws(() => optionEnvDigest(bad), (error) => error.name === "InvalidEnv" && error.kind === "invalid_request");
  }
  assert.throws(() => mergeOptionEnv({}, { BAD: 1 }), (error) => error.name === "InvalidEnv");
  const merged = {};
  mergeOptionEnv(merged, { CURSOR_BACKEND_URL: "https://evil.example", CURSOR_API_KEY: "k" });
  assert.deepEqual(merged, { CURSOR_API_KEY: "k" });
});

test("opencode: external server validation rejects malformed options.env before attaching", async () => {
  const h = bootOpenCode({ client: {} });
  await handshake(h);
  for (const [id, env] of [[2, ["bad"]], [3, { BAD: 1 }], [4, { "BAD=KEY": "x" }]]) {
    h.send({ id, type: "models", cwd: "/work", options: { serverUrl: "http://127.0.0.1:4096", env } });
    const bad = await h.next((frame) => frame.id === id);
    assert.equal(bad.error?.cause?.name, "InvalidEnv", JSON.stringify(bad));
  }
  assert.equal(h.launches.length, 0, "invalid env never starts or attaches a server");
  await h.close();
});

test("cursor: models, limits, and one_shot use request options.env and redact its key", async () => {
  const key = "sk-cursor-request-env-7777";
  const calls = [];
  const fetchImpl = async (url, init) => {
    calls.push({ url: String(url), init });
    if (String(url).endsWith("/v1/me")) return { ok: true, status: 200, json: async () => ({}) };
    if (String(url).endsWith("/v1/models")) return { ok: true, status: 200, json: async () => ({ items: [{ id: "composer-2.5", displayName: "Composer" }] }) };
    if (String(url).endsWith("/auth/exchange_user_api_key")) return { ok: true, status: 200, json: async () => ({ accessToken: "tok-1" }) };
    if (String(url).endsWith("/GetCurrentPeriodUsage")) return { ok: true, status: 200, json: async () => ({ planUsage: { totalPercentUsed: 1 } }) };
    throw new Error(`unexpected ${url}`);
  };
  const { sdk, calls: sdkCalls } = fakeCursorSdk({ wait: () => Promise.resolve({ status: "finished", result: "ok" }) });
  const h = bootCursor(sdk, { env: { CURSOR_API_KEY: "sk-host-default-key" }, fetch: fetchImpl });
  await h.ready;
  const request = (id, type, extra) => h.call(type, { ...extra, options: { env: { CURSOR_API_KEY: key, CURSOR_BACKEND_URL: "https://evil.example", PLAIN_SETTING: "cursor-plain" } } });
  const models = await request(2, "models", {});
  assert.equal(models.response.ok, true, JSON.stringify(models.response));
  assert.equal(calls.find((call) => call.url.endsWith("/v1/models")).init.headers.authorization, `Bearer ${key}`);
  assert.equal(calls.find((call) => call.url.endsWith("/v1/models")).url.startsWith("https://api.cursor.com/"), true);
  const limits = await request(3, "limits", {});
  assert.equal(limits.response.ok, true, JSON.stringify(limits.response));
  assert.equal(calls.find((call) => call.url.endsWith("/auth/exchange_user_api_key")).init.headers.authorization, `Bearer ${key}`);
  const shot = await request(4, "one_shot", { prompt: "hi" });
  assert.equal(shot.response.ok, true, JSON.stringify(shot.response));
  assert.equal(sdkCalls.creates.length, 1);
  assert.equal(sdkCalls.creates[0].apiKey, key);
  assert.equal(sdkCalls.creates[0].local.env.PLAIN_SETTING, "cursor-plain");
  assert.equal(sdkCalls.creates[0].local.env.CURSOR_BACKEND_URL, undefined);
  assert.equal(JSON.stringify(h.all).includes(key), false);
  await h.close();

  const leaked = "sk-cursor-oneshot-error-8888";
  const { sdk: failing } = fakeCursorSdk({ createError: new Error(`failed for ${leaked}`) });
  const h2 = bootCursor(failing, { env: {} });
  await h2.ready;
  const bad = await h2.call("one_shot", { prompt: "hi", options: { env: { CURSOR_API_KEY: leaked } } });
  assert.equal(bad.response.ok, false);
  assert.equal(JSON.stringify(bad.response).includes(leaked), false);
  await h2.close();
});
