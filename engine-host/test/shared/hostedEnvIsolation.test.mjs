import test from "node:test";
import assert from "node:assert/strict";
import { AsyncQueue } from "../../src/asyncQueue.mjs";
import { boot as bootCursor, fakeSdk as fakeCursorSdk } from "../cursor/cursorHelpers.mjs";
import { boot as bootMuse, open as openMuse } from "../muse/museHelpers.mjs";
import { boot as bootOpenCode, open as openOpenCode } from "../opencode/opencodeHelpers.mjs";
import { ready as readyPi } from "../pi/piHelpers.mjs";
import { handshake } from "../support/harness.mjs";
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
