import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { cursorFamily } from "../../src/families/cursor.mjs";
import { bootHost, handshake } from "../support/harness.mjs";

export const fixture = (n) => fileURLToPath(new URL(`../fixtures/cursor/${n}.ndjson`, import.meta.url));
export const transcript = (n) => readFileSync(fixture(n), "utf8").trim().split("\n").map((l) => JSON.parse(l));
export const promptOf = (n) => transcript(n).find((l) => l.frame?.type === "run.start").frame.message;
export const recordedOptions = (n) => transcript(n).find((l) => l.frame?.type === "agent.open").frame.options;

/** Boots the host in process around a fake SDK. `all` keeps every frame in order. */
export function boot(sdk, { env = {}, fetch } = {}) {
  const h = bootHost(cursorFamily({ loadSdk: async () => sdk, env, ...(fetch ? { fetch } : {}) }));
  return { ...h, ready: handshake(h) };
}

export function openOptions(name, extra = {}) {
  const o = recordedOptions(name);
  return {
    model: o.model,
    mode: o.mode,
    local: { autoReview: o.local.autoReview, settingSources: o.local.settingSources, sandboxOptions: { enabled: o.local.sandboxEnabled } },
    ...extra,
  };
}

export async function openSession(h, name, sessionId = "s", extra = {}) {
  await h.ready;
  const { response } = await h.call("open", { operation: "create", sessionId, cwd: "/tmp/cursor-work", options: openOptions(name, extra) });
  assert.equal(response.ok, true, JSON.stringify(response));
  return response.result;
}

// A hand-written fake for the cases no transcript covers (errors, pooling, confinement, the key).
export function fakeSdk(behaviour = {}) {
  const calls = { creates: [], resumes: [], sends: [], closes: 0 };
  let agents = 0;
  const makeAgent = (agentId) => ({
    agentId,
    async send(message, options) {
      calls.sends.push({ agentId, message, options });
      if (behaviour.sendError) throw behaviour.sendError;
      let resolveWait;
      const wait = new Promise((r) => (resolveWait = r));
      const run = {
        id: `run-${agentId}-${calls.sends.length}`,
        wait: () => behaviour.wait?.(resolveWait, options, run) ?? wait,
        steer: async () => behaviour.steer ?? "revert_to_followup",
        cancel: async () => {
          behaviour.onCancel?.(resolveWait);
          resolveWait({ status: "cancelled" });
        },
        finish: (result) => resolveWait(result),
        emit: (update) => options.onDelta({ update }),
      };
      behaviour.onRun?.(run);
      return run;
    },
    async close() {
      calls.closes++;
    },
  });
  return {
    calls,
    sdk: {
      Agent: {
        create: async (o) => {
          calls.creates.push(o);
          if (behaviour.createError) throw behaviour.createError;
          return makeAgent(`agent-${++agents}`);
        },
        resume: async (id, o) => {
          calls.resumes.push({ id, o });
          if (behaviour.resumeError) throw behaviour.resumeError;
          return makeAgent(id);
        },
      },
    },
  };
}

export const named = (name, message, extra = {}) => Object.assign(new Error(message), { name }, extra);
export const basicOptions = { model: { id: "composer-2.5" }, mode: "agent", local: {} };
