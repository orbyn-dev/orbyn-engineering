import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { museFamily } from "../../src/families/muse.mjs";
import { replayMuse } from "./replayMuse.mjs";
import { bootHost, handshake } from "../support/harness.mjs";

export const fixture = (n) => fileURLToPath(new URL(`../fixtures/muse/${n}.ndjson`, import.meta.url));
export const MODEL = "muse-spark-1.3-contributor";

export const boot = ({ spawn, ...familyOptions }) =>
  bootHost(museFamily({ loadSdk: async () => ({ spawnMspConnection: spawn }), ...familyOptions }));

export const replayHost = (source, familyOptions = {}) => {
  const replay = replayMuse(source);
  return { replay, h: boot({ spawn: replay.spawn, ...familyOptions }) };
};

export const runs = (h, sendId) => h.all.filter((f) => f.type === "runDone" && f.sendId === sendId);

export async function open(h, extra = {}, id = 2, sessionId = "s") {
  h.send({ id, type: "open", operation: "create", sessionId, cwd: "/work", options: { model: MODEL, ...extra.options }, ...extra.request });
  const res = await h.next((f) => f.id === id);
  assert.equal(res.ok, true, JSON.stringify(res));
  return res;
}

export const ready = async (name, extra) => {
  const { replay, h } = replayHost(fixture(name));
  await handshake(h);
  const opened = await open(h, extra);
  return { replay, h, opened };
};
