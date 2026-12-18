import assert from "node:assert/strict";
import { test } from "node:test";
import { AsyncQueue } from "../../src/asyncQueue.mjs";
import { handshake, settle } from "../support/harness.mjs";
import { boot } from "./opencodeHelpers.mjs";

const MODELS = [
  { id: "space-bunny-free", modelID: "space-bunny-free", providerID: "opencode", name: "Space Bunny Free", capabilities: {}, variants: [{ id: "low" }, { id: "high" }, { id: "default" }], limit: { context: 1000, output: 100 }, enabled: true, status: "active" },
  { id: "big-pickle", modelID: "big-pickle", providerID: "opencode", name: "Big Pickle", capabilities: {}, variants: [], limit: { context: 1000, output: 100 }, enabled: true, status: "active" },
];

function clientWithModels(over = {}) {
  const events = new AsyncQueue();
  events.push({ type: "server.connected", data: {} });
  const calls = { creates: [], modelLists: [], prompts: [], switches: [] };
  const client = {
    server: { info: async () => ({ version: "2.5.1" }) },
    session: {
      create: async (input) => { calls.creates.push(input); return { id: "ses_x", model: input.model }; },
      get: async () => ({ id: "ses_x" }),
      prompt: async (input) => { calls.prompts.push(input); return { id: "msg_1" }; },
      interrupt: async () => ({ interrupted: true }),
      fork: async () => ({ id: "ses_f" }),
      update: async () => {},
      switchModel: async (input) => { calls.switches.push(input); },
    },
    permission: { reply: async () => {} },
    model: { list: async (input) => { calls.modelLists.push(input); return { data: MODELS }; }, default: async () => ({ data: null }) },
    message: { list: async () => ({ data: [] }) },
    event: { subscribe: () => events },
  };
  for (const key of Object.keys(over)) client[key] = { ...client[key], ...over[key] };
  return { client, events, calls };
}

async function openWith(h, options, id = 2) {
  h.send({ id, type: "open", operation: "create", sessionId: "s", cwd: "/work", options });
  return h.next((frame) => frame.id === id);
}

test("a native open resolves provider/model and passes the selected variant in the SDK model reference", async () => {
  const { client, calls } = clientWithModels();
  const h = boot({ client });
  await handshake(h);
  const res = await openWith(h, { model: "opencode/space-bunny-free", effort: "high" });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(calls.creates[0].model, { id: "space-bunny-free", providerID: "opencode", variant: "high" });
  assert.deepEqual(calls.modelLists, [{ location: { directory: "/work" } }]);
  await settle();
});

test("no variant is sent for default, and a model alone resolves to its provider reference", async () => {
  const { client, calls } = clientWithModels();
  const h = boot({ client });
  await handshake(h);
  const res = await openWith(h, { model: "opencode/space-bunny-free", effort: "default" });
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(calls.creates[0].model, { id: "space-bunny-free", providerID: "opencode" });
  assert.equal("variant" in calls.creates[0].model, false);
  await settle();
});

test("a variant the chosen model does not offer is refused before session.create, never dropped", async () => {
  const { client, calls } = clientWithModels();
  const h = boot({ client });
  await handshake(h);
  const res = await openWith(h, { model: "opencode/space-bunny-free", effort: "xhigh" });
  assert.equal(res.ok, false, JSON.stringify(res));
  assert.equal(res.error?.cause?.name, "UnsupportedOption");
  assert.match(res.error?.cause?.message ?? "", /xhigh/);
  assert.equal(calls.creates.length, 0, "no session is created without a valid variant");
  await settle();
});

test("a model without variants refuses a named variant and a variant without a model is refused", async () => {
  const { client, calls } = clientWithModels();
  const h = boot({ client });
  await handshake(h);
  const noVariant = await openWith(h, { model: "opencode/big-pickle", effort: "low" });
  assert.equal(noVariant.ok, false, JSON.stringify(noVariant));
  assert.match(noVariant.error?.cause?.message ?? "", /low/);
  const noModel = await openWith(h, { effort: "low" }, 3);
  assert.equal(noModel.ok, false, JSON.stringify(noModel));
  assert.match(noModel.error?.cause?.message ?? "", /model/i);
  assert.equal(calls.creates.length, 0);
  await settle();
});

test("an unknown model is refused instead of guessing its provider", async () => {
  const { client, calls } = clientWithModels();
  const h = boot({ client });
  await handshake(h);
  const res = await openWith(h, { model: "opencode/not-a-model" });
  assert.equal(res.ok, false, JSON.stringify(res));
  assert.match(res.error?.cause?.message ?? "", /not-a-model/);
  assert.equal(calls.creates.length, 0);
  await settle();
});

test("a resumed session switches to the selected model and variant", async () => {
  const { client, calls } = clientWithModels();
  const h = boot({ client });
  await handshake(h);
  h.send({ id: 2, type: "open", operation: "resume", sessionId: "s", cwd: "/work", engineSessionId: "ses_old", options: { model: "opencode/space-bunny-free", effort: "low" } });
  const res = await h.next((frame) => frame.id === 2);
  assert.equal(res.ok, true, JSON.stringify(res));
  assert.deepEqual(calls.creates, [], "a resume does not create a new session");
  assert.deepEqual(calls.switches, [{ sessionID: "ses_old", model: { id: "space-bunny-free", providerID: "opencode", variant: "low" } }]);
  await settle();
});
