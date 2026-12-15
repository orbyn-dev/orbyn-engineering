import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { KIRO_COMPACT_METHOD } from "../../src/families/acpAgents.mjs";
import { replayAcp } from "./replayAcp.mjs";

// Replays the recorded Kiro 2.32.0 to 2.33.1 ACP sessions (T3 Code, MIT, Copyright (c) 2026 T3
// Tools Inc., commit 9168ca73d02003557725430b515b44e1551544af; see test/fixtures/NOTICE). The
// family runs with `agent.id = "kiro"`, so the Kiro entry supplies the V3 launch args, the
// config ids and the autopilot rule while the generic ACP client does the wire.
//
// What the replay ignores, and why:
// - T3's `<t3_code_instructions>`/`<runtime_info>` prompt wrapper: replayAcp compares only the
//   `<user_request>` body, because this host never sends T3's instructions (acp.mjs header).
// - T3's `initialize` client capabilities (`fs`, `terminal`, session notices/compaction and
//   `_meta.kiro.hooks`): this host advertises only form elicitation, deliberately; replayAcp
//   compares `protocolVersion` and `clientInfo.name` only.
// - T3's `autopilot` config writes: provider-kiro turns autopilot on only for a full-access
//   thread. This host always writes Kiro's supervised value when the option is offered, so the
//   recorded autopilot request (and the response paired with it) is dropped and a host write
//   with no recorded frame is answered with `{}` instead of matching. The Kiro tests assert
//   every real autopilot write is `off`; no replay substitutes an `on`.
const KIRO_AGENT = Object.freeze({ command: "kiro-cli", args: [], env: {}, id: "kiro" });

export function isAutopilotWrite(frame) {
  return frame?.method === "session/set_config_option" && frame?.params?.configId === "autopilot";
}

export function readKiro(source) {
  return (Array.isArray(source) ? source : readFileSync(source, "utf8").trim().split("\n").map((line) => JSON.parse(line))).slice(1);
}

/** The values Kiro sessions wrote for one config id, in recorded order. */
export function kiroConfigWrites(source, configId) {
  return readKiro(source)
    .filter((entry) => entry.type === "expect_outbound" && entry.frame?.method === "session/set_config_option" && entry.frame.params?.configId === configId)
    .map((entry) => entry.frame.params.value);
}

/** The first `session/fork` request and the session id its reply named. */
export function kiroFork(source) {
  const entries = readKiro(source);
  const request = entries.find((entry) => entry.type === "expect_outbound" && entry.frame?.method === "session/fork");
  const response = entries.find((entry) => entry.type === "emit_inbound" && entry.frame?.kind === "response" && entry.frame.method === "session/fork");
  return { request: request?.frame, sessionId: response?.frame.result?.sessionId };
}

/** The text Kiro's `_session/steer` carried. */
export function kiroSteerText(source) {
  const request = readKiro(source).find((entry) => entry.type === "expect_outbound" && entry.frame?.method === "_session/steer");
  return request?.frame.params?.message;
}

/** The first Kiro `userMessageId` a prompt was assigned, for a fork from that turn. */
export function kiroFirstUserMessageId(source) {
  for (const entry of readKiro(source)) {
    if (entry.type !== "emit_inbound" || entry.frame?.kind !== "notification") continue;
    const kiro = entry.frame.params?.update?._meta?.kiro;
    if (kiro?.kind === "user_message_id_assigned" && typeof kiro.userMessageId === "string") return kiro.userMessageId;
  }
  return undefined;
}

export function replayKiro(source) {
  return replayAcp(source, {
    ignoreExpectedOutbound: isAutopilotWrite,
    ignoreActualOutbound: isAutopilotWrite,
    respondToIgnoredRequest: (frame) => (isAutopilotWrite(frame) ? {} : undefined),
  });
}

export function kiroOptions(options = {}) {
  const state = options.map((option) => ({ ...option }));
  return {
    state,
    set(configId, value) {
      const option = state.find((candidate) => candidate.id === configId);
      if (option !== undefined) option.currentValue = value;
    },
    current(id) {
      return state.find((option) => option.id === id);
    },
  };
}

export function kiroAgent({ extensions = [KIRO_COMPACT_METHOD], options } = {}) {
  const config = kiroOptions(
    options ?? [
      {
        id: "mode",
        name: "Mode",
        category: "mode",
        type: "select",
        currentValue: "vibe",
        options: [
          { value: "vibe", name: "Default" },
          { value: "spec", name: "Spec" },
        ],
      },
      {
        id: "effortLevel",
        name: "Effort",
        category: "thought_level",
        type: "select",
        currentValue: "high",
        options: [
          { value: "low", name: "Low" },
          { value: "high", name: "High" },
        ],
      },
      {
        id: "autopilot",
        name: "Autopilot",
        type: "select",
        currentValue: "on",
        options: [
          { value: "on", name: "Autopilot" },
          { value: "off", name: "Supervised" },
        ],
      },
    ],
  );
  const state = { spawned: 0, closed: 0, written: [], promptId: undefined, sessionOptions: undefined };
  let line;
  let exit;
  const api = {
    send: (frame) => line(JSON.stringify(frame)),
    respond: (id, result) => api.send({ jsonrpc: "2.0", id, result }),
    notify: (method, params) => api.send({ jsonrpc: "2.0", method, params }),
    spawn: (options) => {
      state.spawned++;
      state.sessionOptions = options;
      return {
        write(text) {
          const frame = JSON.parse(text);
          state.written.push(frame);
          const { id, method, params } = frame;
          if (id === undefined) return;
          if (method === "initialize") {
            api.respond(id, {
              protocolVersion: 1,
              agentCapabilities: {
                loadSession: true,
                sessionCapabilities: { close: {}, fork: {} },
                _meta: { kiro: { extensionMethods: extensions } },
              },
              authMethods: [],
            });
            return;
          }
          if (method === "session/new") {
            api.respond(id, { sessionId: "s1", configOptions: config.state });
            return;
          }
          if (method === "session/set_config_option") {
            config.set(params.configId, params.value);
            api.respond(id, { configOptions: config.state });
            return;
          }
          if (method === "session/prompt") {
            state.promptId = id;
            return;
          }
          if (method === "_session/steer") {
            api.respond(id, { queued: true, messageId: "steer-from-kiro" });
            return;
          }
          if (method === "_kiro/session/compact") {
            api.respond(id, { success: true });
            return;
          }
          if (method === "session/close") api.respond(id, {});
        },
        onLine(handler) {
          line = handler;
        },
        onStderr() {},
        onError() {},
        exited: new Promise((resolve) => (exit = resolve)),
        async close() {
          state.closed++;
          exit({ code: 0, signal: null });
        },
      };
    },
    state,
    config,
  };
  return api;
}

export async function openKiro(h, agent = kiroAgent(), extra = {}, id = 2) {
  h.send({
    id,
    type: "open",
    operation: "create",
    sessionId: "s",
    cwd: "/work",
    options: { agent: KIRO_AGENT, ...extra },
  });
  const opened = await h.next((frame) => frame.id === id);
  assert.equal(opened.ok, true, JSON.stringify(opened));
  return opened;
}

export { KIRO_AGENT };
