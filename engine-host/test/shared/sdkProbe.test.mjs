import assert from "node:assert/strict";
import { PassThrough } from "node:stream";
import { test } from "node:test";
import { cursorFamily } from "../../src/families/cursor.mjs";
import { decodeFrame } from "../../src/frame.mjs";
import { runHost } from "../../src/host.mjs";
import { sdkPresent } from "../../src/sdkLocation.mjs";
import { bootHost, handshake } from "../support/harness.mjs";

/** Runs a host over streams, sends `init`, and returns init's answer. */
async function initAnswer(family) {
  const input = new PassThrough();
  const output = new PassThrough();
  const frames = [];
  output.on("data", (chunk) => {
    for (const line of String(chunk).split("\n")) if (line.trim() !== "") frames.push(decodeFrame(line));
  });
  runHost({ family, input, output, onExit: () => {} });
  input.write(`${JSON.stringify({ id: 1, type: "init", protocol: 1 })}\n`);
  for (let tries = 0; tries < 100; tries += 1) {
    const answer = frames.find((frame) => frame.type === "response" && frame.id === 1);
    if (answer) {
      input.end();
      return answer.result;
    }
    await new Promise((resolve) => setTimeout(resolve, 10));
  }
  throw new Error("init was not answered");
}

test("init says the SDK is missing for the Cursor family too", async () => {
  const family = cursorFamily({ loadSdk: () => Promise.reject(new Error("no such package")), env: {} });
  assert.deepEqual(await initAnswer(family), { ready: true, sdkMissing: true });
});

test("non-importing sdkPresent reports sdkMissing on init without loading @cursor/sdk until first real SDK call", async () => {
  let loads = 0;
  const family = cursorFamily({
    probeSdk: () => sdkPresent(undefined, "@cursor/sdk"),
    loadSdk: () => (++loads, Promise.reject(Object.assign(new Error("The Cursor SDK is not available in this build."), { kind: "unsupported" }))),
    env: { CURSOR_API_KEY: "crsr_test_probe_012345" },
  });
  const h = bootHost(family);
  assert.deepEqual((await handshake(h)).result, { ready: true, sdkMissing: false });
  assert.equal((await h.call("auth/status")).response.result.status, "api_key");
  assert.equal(loads, 0, "init and auth/status with CURSOR_API_KEY never load the SDK");
  assert.equal((await h.call("open", { operation: "create", sessionId: "s", cwd: "/w", options: { model: { id: "m" } } })).response.error.cause.kind, "unsupported");
  assert.equal(loads, 1);
  assert.equal((await h.call("one_shot", { prompt: "hi" })).response.ok, false);
  assert.equal(loads, 1);
  assert.equal(sdkPresent("/nonexistent/cursor-sdk.mjs", "@cursor/sdk"), false);
});

test("a family with no SDK probe leaves the field out", async () => {
  const family = { name: "plain", capabilities: [], create: () => ({ handle: async () => null }) };
  assert.deepEqual(await initAnswer(family), { ready: true });
});

test("a probe that throws leaves the field out and init still answers", async () => {
  const family = {
    name: "odd",
    capabilities: [],
    probeSdk: () => {
      throw new Error("boom");
    },
    create: () => ({ handle: async () => null }),
  };
  assert.deepEqual(await initAnswer(family), { ready: true });
});
