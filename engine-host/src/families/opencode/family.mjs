import { randomBytes } from "node:crypto";
import { createTtlCache, digestValue, mergeOptionEnv, optionEnvDigest, parseCompactCommand, withTimeout } from "../shared.mjs";
import {
  ASK_EVERYTHING,
  HISTORY_BUDGET_BYTES,
  HISTORY_MAX_PAGES,
  HISTORY_PAGE,
  MAX_HOLD_MS,
  MODELS_TIMEOUT_MS,
  SDK_VERSION,
  WAKE_GRACE_MS,
  clientError,
  compactModelParams,
  contextUsed,
  fieldAnswer,
  hostError,
  mergeDisableBackgroundCompactionEnv,
  modelEntry,
  serverCapabilities,
  spawnServer,
  tokensOf,
} from "./server.mjs";
import { createOpenCodeEvents } from "./events.mjs";
import { connectServerStream, probeExternalServer } from "./external.mjs";
import { readUsageLimits } from "./limits.mjs";
import { buildSessionPermissions, listCommands, listSkills, registerSessionMcp, removeSessionMcp } from "./mcpSkills.mjs";
import { runOneShot } from "./textGen.mjs";
import { resolveModelRef } from "./variants.mjs";

export function opencodeFamily({ loadSdk, launch = spawnServer, wakeGraceMs = WAKE_GRACE_MS, maxHoldMs = MAX_HOLD_MS, fetchImpl = globalThis.fetch }) {
  return {
    name: "opencode",
    sdk: { name: "@opencode/client", version: SDK_VERSION },
    capabilities: ["steer", "fork", "models", "usage", "limits", "skills", "commands", "oneShot", "readHistory", "stopTask", "background", "backgroundReport", "backgroundHold"],
    create(ctx) {
      const sessions = new Map(); // host sessionId -> session
      const servers = new Map(); // server key -> Promise<server>
      const pending = new Map(); // requestId -> {kind: "permission" | "question", sessionId, engineSessionId, ...}
      const modelsCache = createTtlCache({ ttlMs: 45_000, maxEntries: 64 });
      let sdkPromise;
      const sdk = () => (sdkPromise ??= loadSdk());

      const { finish, lose, stopServer, hasOpenTasks, finalizeCloseSession, onEvent } = createOpenCodeEvents({
        ctx,
        sessions,
        servers,
        pending,
        wakeGraceMs,
        maxHoldMs,
      });

      const connectStream = (server, opts) => connectServerStream(server, { sdk, onEvent, lose, ...opts });

      const startServer = async (key, confinement, options, cwd) => {
        const prefix = confinement?.argvPrefix;
        if (prefix !== undefined && !(Array.isArray(prefix) && prefix.every((p) => typeof p === "string" && p.length > 0))) {
          throw hostError("InvalidConfinement", "confinement.argvPrefix must be a list of non-empty strings.", "invalid_request");
        }
        const password = randomBytes(32).toString("base64url");
        const base = confinement?.env ?? process.env;
        const env = {};
        const skipPasswordKeys = new Set(["OPENCODE_SERVER_PASSWORD", "OPENCODE_PASSWORD"]);
        for (const [k, v] of Object.entries(base)) if (typeof v === "string" && !skipPasswordKeys.has(k.toUpperCase())) env[k] = v;
        const addedKeys = mergeOptionEnv(env, options.env, { skipKeys: skipPasswordKeys, makeError: hostError });
        env.OPENCODE_PASSWORD = password;
        addedKeys.push("OPENCODE_PASSWORD");
        if (options.disableBackgroundCompaction && mergeDisableBackgroundCompactionEnv(env)) {
          addedKeys.push("OPENCODE_CONFIG_CONTENT");
        }
        ctx.log({ type: "envAdded", keys: addedKeys });
        const [command, ...args] = [...(prefix ?? []), options.opencodePath ?? "opencode", "serve", "--hostname=127.0.0.1", "--port=0"];
        let handle;
        try {
          handle = await launch({ command, args, env, cwd: confinement?.cwd ?? cwd });
        } catch (cause) {
          if (cause?.code === "ENOENT") throw hostError("OpenCodeNotFound", "OpenCode is not installed or not on PATH.", "engine", cause);
          throw clientError(cause);
        }
        const server = {
          key,
          external: false,
          url: handle.url,
          password,
          handle,
          sessions: new Map(),
          tree: new Map(),
          shells: new Map(),
          links: new Map(),
          toolInputs: new Map(),
          listeners: new Set(),
          busy: 0,
          abort: new AbortController(),
          closing: false,
          stopped: false,
        };
        try {
          void Promise.resolve(handle.exited).then(() => lose(server, new Error("The OpenCode process exited.")));
          await connectStream(server, { baseUrl: handle.url, password });
        } catch (cause) {
          stopServer(server);
          throw clientError(cause);
        }
        return server;
      };

      const attachExternalServer = async (key, options) => {
        const serverUrl = String(options.serverUrl ?? "").trim();
        const serverPassword = typeof options.serverPassword === "string" ? options.serverPassword : "";
        const probed = await probeExternalServer(serverUrl, serverPassword, { fetchImpl });
        if (probed === "unauthorized") {
          throw hostError("UnauthorizedError", "The OpenCode server rejected the server password.", "auth");
        }
        if (!probed) {
          throw hostError("OpenCodeNotReady", "The server did not identify itself as OpenCode.", "engine");
        }
        const baseUrl = serverUrl.replace(/\/+$/, "");
        const server = {
          key,
          external: true,
          url: baseUrl,
          password: serverPassword,
          version: probed.version,
          generation: probed.generation,
          capabilities: serverCapabilities(probed.version, probed.generation),
          handle: { url: baseUrl, exited: new Promise(() => {}), stop() {} },
          sessions: new Map(),
          tree: new Map(),
          shells: new Map(),
          links: new Map(),
          toolInputs: new Map(),
          listeners: new Set(),
          busy: 0,
          abort: new AbortController(),
          closing: false,
          stopped: false,
        };
        try {
          await connectStream(server, { baseUrl, password: serverPassword, generation: probed.generation });
        } catch (cause) {
          stopServer(server);
          throw clientError(cause);
        }
        return server;
      };

      const skipPasswordKeys = new Set(["OPENCODE_SERVER_PASSWORD", "OPENCODE_PASSWORD"]);
      const serverKeyFor = (confinement, options) =>
        options.serverUrl !== undefined
          ? JSON.stringify(["external", String(options.serverUrl).trim(), options.serverPassword ?? ""])
          : JSON.stringify([confinement?.argvPrefix, confinement?.env, confinement?.cwd, options.opencodePath, Boolean(options.disableBackgroundCompaction), optionEnvDigest(options.env, { skipKeys: skipPasswordKeys, makeError: hostError })]);

      const serverFor = (confinement, options = {}, cwd) => {
        if (options.serverUrl !== undefined && confinement?.argvPrefix !== undefined) {
          throw hostError("UnsupportedServer", "Attaching to a running OpenCode server cannot carry a confinement prefix.", "unsupported");
        }
        // Validate options.env on every path before a pooled or external server can be reused;
        // an external server has no child environment to merge it into.
        const envDigest = optionEnvDigest(options.env, { skipKeys: skipPasswordKeys, makeError: hostError });
        const key = serverKeyFor(confinement, options);
        let promise = servers.get(key);
        if (!promise) {
          promise = options.serverUrl !== undefined ? attachExternalServer(key, options) : startServer(key, confinement, options, cwd);
          promise.envIsolated = options.serverUrl === undefined && envDigest !== undefined;
          servers.set(key, promise);
          promise.catch(() => servers.delete(key));
        }
        return promise;
      };

      const requestOptions = (request) => ({
        ...(request.options ?? {}),
        ...(request.opencodePath !== undefined ? { opencodePath: request.opencodePath } : {}),
        ...(request.serverUrl !== undefined ? { serverUrl: request.serverUrl } : {}),
        ...(request.serverPassword !== undefined ? { serverPassword: request.serverPassword } : {}),
      });
      const modelsCacheKey = (request) => {
        if (request.sessionId === undefined) {
          const options = requestOptions(request);
          if (options.serverUrl !== undefined && request.confinement?.argvPrefix !== undefined) throw hostError("UnsupportedServer", "Attaching to a running OpenCode server cannot carry a confinement prefix.", "unsupported");
          optionEnvDigest(options.env, { skipKeys: skipPasswordKeys, makeError: hostError });
          return `m:${digestValue({ serverKey: serverKeyFor(request.confinement, options), cwd: request.cwd ?? null })}`;
        }
        const session = sessionOf(request.sessionId);
        if (!session.server) throw hostError("OpenCodeServerLost", "OpenCode stopped. Open the session again.", "session_lost");
        return `m:${digestValue({ sessionServerKey: session.server.key, cwd: request.cwd ?? null })}`;
      };

      const withServer = async (request, fn) => {
        if (request.sessionId !== undefined) {
          const session = sessionOf(request.sessionId);
          if (!session.server) throw hostError("OpenCodeServerLost", "OpenCode stopped. Open the session again.", "session_lost");
          session.server.busy++;
          try {
            return await fn(session.server);
          } catch (cause) {
            throw clientError(cause);
          } finally {
            session.server.busy--;
          }
        }
        const options = requestOptions(request);
        const own = request.confinement !== undefined || options.opencodePath !== undefined || options.serverUrl !== undefined || options.env !== undefined;
        let server;
        let temporary = false;
        if (own) {
          const key = serverKeyFor(request.confinement, options);
          temporary = !servers.has(key) && options.serverUrl === undefined;
          server = await serverFor(request.confinement, options, request.cwd);
        } else {
          const live = [...servers.values()].find((p) => !p.envIsolated);
          temporary = live === undefined;
          server = await (live ?? serverFor(undefined, options, request.cwd));
        }
        server.busy++;
        try {
          return await fn(server);
        } catch (cause) {
          throw clientError(cause);
        } finally {
          server.busy--;
          if (temporary && !server.external && server.sessions.size === 0 && server.busy === 0) {
            servers.delete(server.key);
            stopServer(server);
          }
        }
      };

      const forkEngineSession = async (server, engineSessionId, before, permissions = ASK_EVERYTHING) => {
        const info = await server.client.session.fork({ sessionID: engineSessionId, ...(before ? { before } : {}) });
        // A fork inherits nothing the core decided: ask for everything again.
        await server.client.session.update({ sessionID: info.id, permissions });
        return info.id;
      };

      const sessionOf = (id) => {
        const session = sessions.get(id);
        if (!session) throw hostError("UnknownSession", "unknown session", "invalid_request");
        return session;
      };
      const runOf = (sendId) => [...sessions.values()].find((s) => s.run?.sendId === sendId);

      return {
        async handle(request) {
          switch (request.type) {
            case "open": {
              const { sessionId, cwd, options = {}, confinement } = request;
              const server = await serverFor(confinement, options, cwd);
              server.busy++;
              let engineSessionId;
              let model;
              let mcpRegistered = [];
              try {
                const mcpInput = options.mcpServers ?? (typeof options.mcpUrl === "string" && options.mcpUrl.trim().length > 0
                  ? [{
                      name: typeof options.mcpServerName === "string" && options.mcpServerName.trim() ? options.mcpServerName.trim() : "orbyn",
                      type: "remote",
                      url: options.mcpUrl.trim(),
                      ...(options.mcpHeaders ? { headers: options.mcpHeaders } : {}),
                    }]
                  : undefined);
                const { registered, names } = await registerSessionMcp(server.client, sessionId, cwd, mcpInput, ctx);
                mcpRegistered = registered;
                const permissions = buildSessionPermissions({
                  basePermissions: options.permissions,
                  mcpNames: names,
                  disabledSkills: options.disabledSkills,
                });
                if (request.operation === "resume") {
                  engineSessionId = request.engineSessionId;
                  await server.client.session.get({ sessionID: engineSessionId });
                  model = await resolveModelRef(server, options, cwd);
                } else if (request.operation === "fork") {
                  engineSessionId = await forkEngineSession(server, request.engineSessionId, options.before, permissions);
                  model = await resolveModelRef(server, options, cwd);
                } else {
                  model = await resolveModelRef(server, options, cwd);
                  const info = await server.client.session.create({
                    location: { directory: cwd },
                    permissions,
                    ...(model ? { model } : {}),
                    ...(options.agent ? { agent: options.agent } : {}),
                    ...(options.title ? { title: options.title } : {}),
                  });
                  engineSessionId = info.id;
                }
                if (request.operation !== "create" && model && typeof server.client.session.switchModel === "function") {
                  await server.client.session.switchModel({ sessionID: engineSessionId, model });
                }
              } catch (cause) {
                if (mcpRegistered.length > 0) await removeSessionMcp(server.client, mcpRegistered, ctx);
                throw clientError(cause);
              } finally {
                server.busy--;
              }
              const session = { id: sessionId, cwd, options, server, engineSessionId, mcpRegistered, run: null, tasks: new Map(), lastStep: undefined };
              sessions.set(sessionId, session);
              server.sessions.set(engineSessionId, session);
              return {
                engineSessionId,
                supportsNativeGoals: server.capabilities?.supportsNativeGoals ?? false,
                supportsDisableBackgroundCompaction: server.capabilities?.supportsDisableBackgroundCompaction ?? false,
                ...(server.version ? { serverVersion: server.version } : {}),
              };
            }
            case "send": {
              const session = sessionOf(request.sessionId);
              if (session.run) throw hostError("RunInProgress", "a run is already open on this session", "invalid_request");
              if (!session.server) throw hostError("OpenCodeServerLost", "OpenCode stopped. Open the session again.", "session_lost");
              const text = typeof request.message === "string" ? request.message : request.message?.text;
              if (typeof text !== "string") throw hostError("InvalidMessage", "message must be text.", "invalid_request");
              const compact = parseCompactCommand(text);
              if (compact !== null && Array.isArray(request.message?.attachments) && request.message.attachments.length > 0) {
                throw hostError("InvalidAttachment", "/compact takes no attachments.", "invalid_request");
              }
              const run = { sendId: request.id, open: false, buffer: [], done: false, compact: compact !== null, sawExecutionStarted: false };
              session.run = run;
              let accepted;
              try {
                if (compact !== null) {
                  const api = session.server.client.session;
                  const model = compactModelParams(request.options?.model ?? session.options?.model);
                  if (typeof api.summarize === "function") {
                    accepted = await api.summarize({ sessionID: session.engineSessionId, ...(model ?? {}), auto: false });
                  } else if (typeof api.compact === "function") {
                    accepted = await api.compact({ sessionID: session.engineSessionId });
                  } else {
                    throw hostError("UnsupportedCompact", "This version of OpenCode does not support /compact.", "unsupported");
                  }
                } else {
                  accepted = await session.server.client.session.prompt({ sessionID: session.engineSessionId, text });
                }
              } catch (cause) {
                if (session.run === run) session.run = null;
                throw clientError(cause);
              }
              run.turnId = accepted?.id;
              setImmediate(() => {
                run.open = true;
                for (const frame of run.buffer.splice(0)) ctx.send(frame);
              });
              return { runId: `run-${request.id}`, engineSessionId: session.engineSessionId, ...(run.turnId ? { turnId: run.turnId } : {}) };
            }
            case "steer": {
              const session = runOf(request.sendId);
              if (!session?.server || session.run?.compact) return { outcome: "rejected", messageId: request.messageId };
              try {
                await session.server.client.session.prompt({ sessionID: session.engineSessionId, text: request.text, delivery: "steer" });
                return { outcome: "queued", messageId: request.messageId };
              } catch (cause) {
                ctx.log({ type: "steerRejected", kind: clientError(cause).kind });
                return { outcome: "rejected", messageId: request.messageId };
              }
            }
            case "cancel": {
              const session = runOf(request.sendId);
              if (!session?.server) return { cancelled: false };
              const run = session.run;
              if (run.held) {
                const ids = [session.engineSessionId, ...[...session.server.tree.values()].filter((n) => n.root === session && n.running).map((n) => n.id)];
                await Promise.allSettled(ids.map((sessionID) => session.server.client.session.interrupt({ sessionID })));
                finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
                return { cancelled: true };
              }
              const ended = new Promise((resolve) => (run.ended = resolve));
              try {
                await session.server.client.session.interrupt({ sessionID: session.engineSessionId });
              } catch (cause) {
                throw clientError(cause);
              }
              let grace;
              await Promise.race([ended, new Promise((r) => (grace = setTimeout(r, session.options.cancelGraceMs ?? 5000)).unref?.())]).finally(() => clearTimeout(grace));
              finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
              return { cancelled: true };
            }
            case "respond": {
              const entry = pending.get(request.requestId);
              if (!entry) {
                ctx.log({ type: "lateRespond", requestId: request.requestId });
                return null;
              }
              const session = sessions.get(entry.sessionId);
              if (!session?.server) {
                pending.delete(request.requestId);
                return null;
              }
              const d = request.decision ?? {};
              const { client } = session.server;
              if (entry.kind === "question") {
                if (d.behavior === "deny") {
                  pending.delete(request.requestId);
                  try {
                    await client.session.form.cancel({ sessionID: entry.engineSessionId, formID: entry.formId });
                  } catch (cause) {
                    throw clientError(cause);
                  }
                  return null;
                }
                if (typeof d.answers !== "object" || d.answers === null) throw hostError("InvalidAnswer", "Answer the question, or skip it.", "invalid_request");
                const answer = {};
                entry.fields.forEach((field, i) => {
                  if (field.hidden || field.type === "external") return;
                  const raw = d.answers[entry.texts[i]];
                  if (raw === undefined || (typeof raw === "string" && raw.trim() === "")) {
                    if (field.required === true) throw hostError("InvalidAnswer", `Answer the question: ${entry.texts[i]}`, "invalid_request");
                    return;
                  }
                  const value = fieldAnswer(field, raw);
                  if (value === undefined) throw hostError("InvalidAnswer", `That is not a valid answer to: ${entry.texts[i]}`, "invalid_request");
                  answer[field.key] = value;
                });
                if (Object.keys(answer).length === 0) throw hostError("InvalidAnswer", "Answer the question, or skip it.", "invalid_request");
                pending.delete(request.requestId);
                try {
                  await client.session.form.reply({ sessionID: entry.engineSessionId, formID: entry.formId, answer });
                } catch (cause) {
                  throw clientError(cause);
                }
                return null;
              }
              pending.delete(request.requestId);
              // Once-only: the reply is never "always", so the server never saves a rule.
              const reply = d.behavior === "allow" ? { decision: "once" } : { decision: "reject", message: d.message ?? "Denied." };
              try {
                await client.permission.reply({ sessionID: entry.engineSessionId, requestID: entry.engineRequestId, ...reply });
              } catch (cause) {
                throw clientError(cause);
              }
              return null;
            }
            case "fork": {
              const session = sessionOf(request.sessionId);
              if (!session.server) throw hostError("OpenCodeServerLost", "OpenCode stopped. Open the session again.", "session_lost");
              try {
                return { engineSessionId: await forkEngineSession(session.server, session.engineSessionId, request.atTurn) };
              } catch (cause) {
                throw clientError(cause);
              }
            }
            case "closeSession": {
              const session = sessions.get(request.sessionId);
              if (!session) return null;
              const server = session.server;
              const force = request.force === true;
              if (session.run && server) {
                await server.client.session.interrupt({ sessionID: session.engineSessionId }).catch(() => {});
                finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
              }
              if (force) {
                if (server) {
                  const stops = [];
                  for (const shell of server.shells.values()) {
                    if (shell.root === session && !shell.ended) {
                      stops.push(Promise.resolve().then(() => server.client.shell.remove({ id: shell.id, location: { directory: shell.cwd ?? session.cwd } })).catch(() => {}));
                    }
                  }
                  for (const node of server.tree.values()) {
                    if (node.root === session && !node.ended) {
                      stops.push(Promise.resolve().then(() => server.client.session.interrupt({ sessionID: node.id })).catch(() => {}));
                    }
                  }
                  if (stops.length > 0) await Promise.allSettled(stops);
                }
                finalizeCloseSession(session);
                return null;
              }
              if (hasOpenTasks(session)) {
                session.closing = true;
                return null;
              }
              finalizeCloseSession(session);
              return null;
            }
            case "models":
              return modelsCache.get(modelsCacheKey(request), () => withServer(request, async (server) => {
                const input = request.cwd ? { location: { directory: request.cwd } } : {};
                const [list, fallback] = await Promise.all([
                  withTimeout(server.client.model.list(input), MODELS_TIMEOUT_MS, () => hostError("OpenCodeTimeout", "Timed out reading OpenCode's models.", "network")),
                  withTimeout(Promise.resolve().then(() => server.client.model.default(input)), MODELS_TIMEOUT_MS, () => new Error("timeout")).catch(() => null),
                ]);
                const chosen = fallback?.data;
                return list.data.map((m) => modelEntry(m, chosen != null && chosen.id === m.id && chosen.providerID === m.providerID));
              }), { bypass: request.refresh === true });
            case "skills":
              return withServer(request, (server) => listSkills(server.client, request.cwd ?? request.directory));
            case "commands":
              return withServer(request, (server) => listCommands(server.client, request.cwd ?? request.directory));
            case "limits":
              return withServer(request, (server) =>
                readUsageLimits({ baseUrl: server.url, password: server.password, directory: request.cwd ?? request.directory, fetchImpl }),
              );
            case "oneShot":
              return withServer(request, (server) =>
                runOneShot({
                  client: server.client,
                  subscribe: (fn) => {
                    server.listeners.add(fn);
                    return () => server.listeners.delete(fn);
                  },
                  cwd: request.cwd,
                  prompt: request.prompt ?? request.text,
                  model: request.model ?? request.options?.model,
                  title: request.title,
                  timeoutMs: request.timeoutMs,
                }),
              );
            case "usage": {
              const session = sessionOf(request.sessionId);
              if (!session.server) throw hostError("OpenCodeServerLost", "OpenCode stopped. Open the session again.", "session_lost");
              const { client } = session.server;
              try {
                const info = await client.session.get({ sessionID: session.engineSessionId });
                let lastStep = session.lastStep;
                if (!lastStep) {
                  const page = await client.message.list({ sessionID: session.engineSessionId, order: "desc", limit: 1, type: "assistant" }).catch(() => null);
                  if (page?.data?.[0]?.tokens) lastStep = tokensOf(page.data[0].tokens);
                }
                let maxTokens = null;
                if (info.model) {
                  const list = await modelsCache.get(`l:${digestValue({ serverKey: session.server.key, cwd: session.cwd ?? null })}`, () => withTimeout(client.model.list({ location: { directory: session.cwd } }), MODELS_TIMEOUT_MS, () => new Error("timeout")).catch(() => null), { shouldCache: (v) => v !== null });
                  const m = list?.data?.find((x) => x.id === info.model.id && x.providerID === info.model.providerID);
                  if (m) maxTokens = m.limit?.input ?? m.limit?.context ?? null;
                }
                return {
                  ...tokensOf(info.tokens),
                  costUsd: info.cost ?? 0,
                  ...(info.model ? { model: { ...info.model } } : {}),
                  context: lastStep ? { usedTokens: contextUsed(lastStep), maxTokens } : null,
                };
              } catch (cause) {
                throw clientError(cause);
              }
            }
            case "readHistory": {
              const session = sessionOf(request.sessionId);
              if (!session.server) throw hostError("OpenCodeServerLost", "OpenCode stopped. Open the session again.", "session_lost");
              const messages = [];
              let bytes = 0;
              let input = { sessionID: session.engineSessionId, order: "asc", limit: HISTORY_PAGE };
              try {
                for (let page = 0; page < HISTORY_MAX_PAGES; page++) {
                  const res = await session.server.client.message.list(input);
                  for (const message of res.data) {
                    bytes += JSON.stringify(message).length;
                    if (bytes > HISTORY_BUDGET_BYTES) throw hostError("HistoryTooLarge", "This conversation is too large to read in one piece.", "host");
                    messages.push(message);
                  }
                  if (res.data.length === 0 || res.cursor?.next == null) break;
                  // Cursor pages must omit `order` or OpenCode rejects them (T3 Code's note).
                  input = { sessionID: session.engineSessionId, limit: HISTORY_PAGE, cursor: res.cursor.next };
                }
              } catch (cause) {
                throw clientError(cause);
              }
              return messages;
            }
            case "stopTask": {
              const session = sessionOf(request.sessionId);
              const task = session.tasks.get(request.taskId);
              if (!task || !session.server) return { stopped: false };
              try {
                if (task.kind === "shell") {
                  await session.server.client.shell.remove({ id: request.taskId, location: { directory: task.cwd ?? session.cwd } });
                  return { stopped: true };
                }
                const res = await session.server.client.session.interrupt({ sessionID: request.taskId });
                return { stopped: res?.interrupted === true };
              } catch (cause) {
                throw clientError(cause);
              }
            }
            case "background": {
              const session = runOf(request.sendId);
              if (!session?.server) return { backgrounded: false };
              try {
                await session.server.client.session.background({ sessionID: session.engineSessionId });
              } catch (cause) {
                throw clientError(cause);
              }
              return { backgrounded: true };
            }
            default:
              throw hostError("UnsupportedRequest", `unsupported request ${request.type}`, "unsupported");
          }
        },
        async close() {
          modelsCache.clear();
          for (const session of [...sessions.values()]) {
            if (session.mcpRegistered?.length && session.server?.client) {
              await removeSessionMcp(session.server.client, session.mcpRegistered.splice(0), ctx);
            }
          }
          for (const promise of servers.values()) {
            const server = await promise.catch(() => null);
            if (server) stopServer(server);
          }
        },
      };
    },
  };
}
