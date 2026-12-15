import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { opencodeFamily } from "../../src/families/opencode.mjs";
import { AsyncQueue } from "../../src/asyncQueue.mjs";
import { replayOpenCode } from "./replayOpenCode.mjs";
import { bootHost } from "../support/harness.mjs";

export const fixture = (n) => fileURLToPath(new URL(`../fixtures/opencode/${n}.ndjson`, import.meta.url));

export function boot({ client, launch, grace = 25 }) {
  const launches = [];
  const stops = { count: 0 };
  const h = bootHost(
    opencodeFamily({
      wakeGraceMs: grace,
      loadSdk: async () => ({ OpenCode: { make: (opts) => { launches.at(-1).make = opts; return client; } } }),
      launch: launch ?? (async (spec) => {
        launches.push({ spec });
        return { url: "http://127.0.0.1:1", password: "pw", exited: new Promise(() => {}), stop: () => stops.count++ };
      }),
    }),
  );
  return { ...h, launches, stops };
}

export async function open(h, extra = {}, id = 2, sessionId = "s") {
  h.send({ id, type: "open", operation: "create", sessionId, cwd: "/work", options: { model: { id: "big-pickle", providerID: "opencode" } }, ...extra });
  const res = await h.next((f) => f.id === id);
  assert.equal(res.ok, true, JSON.stringify(res));
  return res;
}

export const replayHost = (name) => {
  const replay = replayOpenCode(fixture(name));
  const h = boot({ client: replay.client });
  return { replay, h };
};

export const runs = (h, sendId) => h.all.filter((f) => f.type === "runDone" && f.sendId === sendId);

export function scripted(script) {
  const events = new AsyncQueue();
  events.push({ type: "server.connected", data: {} });
  const client = {
    server: { info: async () => ({ version: "2.0.18" }) },
    session: {
      create: async () => ({ id: "ses_x" }),
      prompt: async () => {
        queueMicrotask(() => script.forEach((e) => events.push(e)));
        return { id: "msg_1" };
      },
      interrupt: async () => ({ interrupted: true }),
    },
    permission: { reply: async () => {} },
    event: { subscribe: () => events },
  };
  return { client, events };
}
