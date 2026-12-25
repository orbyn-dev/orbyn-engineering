// Cursor on the host: the public surface of @cursor/sdk 1.5.5 (Agent.create / Agent.resume,
// agent.send with onDelta + SDKUserMessage images, run.wait / steer / cancel, checkpoint rewind,
// background shells, one_shot text generation, skills discovery, workspace MCP expansion,
// limits reader, and Option B per-instance browser sign-in).
// Shape follows T3 Code packages/provider-cursor (MIT); see test/fixtures/NOTICE.

import { createCursorAuthManager } from "./cursorAuth.mjs";
import { createCatalogReader, createLimitsReader } from "./cursorReaders.mjs";
import {
  buildCursorSendPayload,
  discoverCursorSkills,
  loadWorkspaceMcpServers,
  resolveCursorAgentPolicy,
} from "./cursor/helpers.mjs";
import {
  attachSessionBackgroundShells,
  cleanupSessionBackgroundShells,
  extractGeneratedImageEvent,
  projectTaskBackgroundEvent,
  rewindSessionAfterRun,
  runCursorOneShot,
  sanitizeDeltaUpdate,
} from "./cursor/runtime.mjs";
import { envValue, mergeOptionEnv, parseCompactCommand, stripEndpointEnv } from "./shared.mjs";
export { parseCompactCommand };

const CLOSE_GRACE_MS = 3000;
const MAX_CAUSE_DEPTH = 8;
const NO_PROGRESS = "Agent turn stopped after repeated resume attempts made no progress";
const NETWORK_CODES = new Set(["ECONNRESET", "ETIMEDOUT", "ECONNREFUSED", "ENOTFOUND", "EAI_AGAIN", "EPIPE"]);
const CAPABILITIES = [
  "steer",
  "models",
  "usage",
  "limits",
  "rollback",
  "stopTask",
  "backgroundReport",
  "one_shot",
  "skills",
  "auth/login",
  "auth/status",
  "auth/logout",
  "auth/cancel",
];

function get(target, key) {
  try {
    return target?.[key];
  } catch {
    return undefined;
  }
}

function chain(cause) {
  const out = [];
  const seen = new Set();
  let current = cause;
  while (typeof current === "object" && current !== null && !seen.has(current) && out.length <= MAX_CAUSE_DEPTH) {
    seen.add(current);
    out.push(current);
    current = get(current, "cause");
  }
  return out;
}

/** Maps an SDK error to the closed `kind` set of the protocol. Names are the SDK's public error classes. */
export function errorKind(cause) {
  const links = chain(cause);
  if (links.some((c) => get(c, "name") === "AbortError")) return "cancelled";
  for (const c of links) {
    const name = String(get(c, "name") ?? "");
    const message = String(get(c, "message") ?? "");
    const status = get(c, "status");
    const code = get(c, "code");
    if (name === "AuthenticationError" || status === 401 || status === 403 || /api key|unauthenticated|unauthorized|not logged in|authentication/i.test(message)) return "auth";
    if (name === "RateLimitError" || status === 429 || /rate.?limit|usage limit|too many requests/i.test(message)) return "rate_limit";
    if (name === "ConfigurationError") return "invalid_request";
    if (NETWORK_CODES.has(code) || /ConnectError: \[(unavailable|deadline_exceeded|aborted)\]|RetriableError/.test(message)) return "network";
  }
  return "engine";
}

/** SDK promises that nothing awaits reject after a run or agent closes; they must not stop the host. */
export function isBenignSdkRejection(reason) {
  if (!(reason instanceof Error)) return false;
  if (reason.name === "WriteIterableClosedError") return true;
  if (reason.name === "ConnectError" && get(reason.cause, "code") === "ERR_STREAM_WRITE_AFTER_END") return true;
  if (reason.name === "AbortError" && typeof reason.stack === "string" && /^\s+at (?:\S+\.)?onStall\b/m.test(reason.stack)) return true;
  const syscall = get(reason, "syscall");
  const args = get(reason, "spawnargs");
  return typeof syscall === "string" && syscall.startsWith("spawn") && Array.isArray(args) &&
    args.some((a) => typeof a === "string" && /dump_zsh_state|dump_bash_state|__CURSOR_SANDBOX_ENV_RESTORE/.test(a));
}

const USAGE_KEYS = ["inputTokens", "outputTokens", "cacheReadTokens", "cacheWriteTokens", "reasoningTokens"];

/** Adds one turn-ended usage to the run's total (T3 sums them); undefined when nothing was reported. */
function addUsage(total, usage) {
  if (typeof usage !== "object" || usage === null) return total;
  const out = { ...(total ?? {}) };
  for (const key of USAGE_KEYS) if (typeof usage[key] === "number") out[key] = (out[key] ?? 0) + usage[key];
  out.totalTokens = ["inputTokens", "outputTokens", "cacheReadTokens", "cacheWriteTokens"].reduce((n, k) => n + (out[k] ?? 0), 0);
  return out;
}

function protocolError(name, message, kind) {
  return Object.assign(new Error(message), { name, kind });
}

export function cursorFamily({
  loadSdk,
  probeSdk: probeSdkImpl,
  env = process.env,
  fetch: fetchImpl = globalThis.fetch,
  platform = process.platform,
  homeDir,
  readFile,
  now = Date.now,
}) {
  let sdkPromise;
  const load = () => (sdkPromise ??= Promise.resolve().then(loadSdk));
  return {
    name: "cursor",
    sdk: { name: "@cursor/sdk", version: env.ORBYN_CURSOR_SDK_VERSION ?? "1.5.5" },
    capabilities: CAPABILITIES,
    probeSdk: typeof probeSdkImpl === "function" ? () => probeSdkImpl() : () => load().then(() => true, () => false),
    create(ctx) {
      const sessions = new Map(); // sessionId -> {id, agent, cwd, run, backgroundShells, lastUsage, store, checkpointStore}
      const runs = new Map(); // sendId -> session
      const starting = new Set();
      const pendingCancel = new Set();
      const secrets = new Set();
      const trackSecret = (key) => {
        if (typeof key === "string" && key.length >= 8) secrets.add(key);
        return key;
      };
      const envKey = typeof env.CURSOR_API_KEY === "string" && env.CURSOR_API_KEY !== "" ? trackSecret(env.CURSOR_API_KEY) : undefined;
      if (typeof env.CURSOR_AUTH_TOKEN === "string" && env.CURSOR_AUTH_TOKEN !== "") trackSecret(env.CURSOR_AUTH_TOKEN);
      const auth = createCursorAuthManager({ loadSdk: load, env, now, homeDir });
      const resolveKey = async (opts) => trackSecret(await auth.resolveApiKey(opts));
      const readerOptions = { fetch: fetchImpl, env, apiKey: envKey, resolveApiKey: resolveKey, now };
      const readCatalog = createCatalogReader(readerOptions);
      const readLimits = createLimitsReader(readerOptions);
      const invalidateReaders = () => (readCatalog.invalidate?.(), readLimits.invalidate?.());

      const redact = (text) => {
        let out = String(text);
        for (const s of secrets) out = out.split(s).join("[redacted]");
        return out;
      };
      const sanitize = (cause, depth = 0) => {
        if (typeof cause !== "object" || cause === null) return Object.assign(new Error(redact(cause)), { name: "Error" });
        const inner = depth < MAX_CAUSE_DEPTH ? get(cause, "cause") : undefined;
        const out = new Error(redact(get(cause, "message") ?? String(cause)), inner === undefined ? undefined : { cause: sanitize(inner, depth + 1) });
        out.name = typeof get(cause, "name") === "string" && get(cause, "name") !== "" ? get(cause, "name") : "Error";
        const stack = get(cause, "stack");
        out.stack = typeof stack === "string" ? redact(stack) : undefined;
        if (typeof get(cause, "code") === "string") out.code = get(cause, "code");
        if (typeof get(cause, "status") === "number") out.status = get(cause, "status");
        out.kind = typeof get(cause, "kind") === "string" ? get(cause, "kind") : errorKind(cause);
        return out;
      };
      const fail = (cause) => {
        throw sanitize(cause);
      };
      // A request's `options.env` overrides the host environment for this call only; values
      // are validated and never logged, and Cursor credentials are tracked for redaction.
      const requestEnv = (request) => {
        const additions = stripEndpointEnv(request.options?.env ?? request.env);
        const merged = { ...env };
        if (additions !== undefined) {
          mergeOptionEnv(merged, additions, { makeError: protocolError });
          for (const key of ["CURSOR_API_KEY", "CURSOR_AUTH_TOKEN"]) {
            const raw = envValue(additions, key);
            if (typeof raw === "string" && raw.trim() !== "") trackSecret(raw.trim());
          }
        }
        return { env: merged, additions };
      };

      const finish = (session, run, frame) => {
        if (run.done) return;
        run.done = true;
        if (session.run === run) session.run = null;
        runs.delete(run.sendId);
        if (frame.result?.usage) session.lastUsage = frame.result.usage;
        ctx.send({ type: "runDone", sendId: run.sendId, ...frame });
      };

      const cancelRun = async (run) => {
        try {
          await run.handle?.cancel?.();
        } catch (cause) {
          if (errorKind(cause) !== "cancelled") throw cause;
        }
      };

      const emitDelta = (run, update) => {
        if (run.ready) ctx.send({ type: "delta", sendId: run.sendId, update });
        else run.pending.push(update);
      };

      const settle = (session, run, result) => {
        const status = result?.status;
        result = { ...result, usage: result?.usage ?? run.usage };
        if (status === "finished") {
          if (run.compact && !run.sawSummaryCompleted) {
            run.sawSummaryCompleted = true;
            emitDelta(run, { type: "summary-completed", trigger: "manual" });
          }
          return finish(session, run, { ok: true, result: { reason: "completed", threadDisposition: "reusable", usage: result.usage } });
        }
        if (status === "cancelled") {
          return finish(session, run, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable", usage: result.usage } });
        }
        const text = String(get(result?.error, "message") ?? "");
        if (status === "error" && run.turnEnded && text === NO_PROGRESS) {
          if (run.compact && !run.sawSummaryCompleted) {
            run.sawSummaryCompleted = true;
            emitDelta(run, { type: "summary-completed", trigger: "manual" });
          }
          return finish(session, run, { ok: true, result: { reason: "completed", threadDisposition: "reusable", usage: result.usage } });
        }
        return failRun(session, run, result?.error ?? new Error(`Cursor ended the run with status ${status ?? "unknown"}.`));
      };

      const failRun = (session, run, cause) => {
        const clean = sanitize(cause);
        const kind = clean.kind;
        if (kind === "cancelled") {
          return finish(session, run, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable", ...(run.usage ? { usage: run.usage } : {}) } });
        }
        const retry = kind === "rate_limit" || kind === "network" ? { retry: { why: kind } } : {};
        finish(session, run, {
          ok: false,
          error: { method: "send", cause: { name: clean.name, message: clean.message, kind, ...(clean.code ? { code: clean.code } : {}), ...(clean.status ? { status: clean.status } : {}) } },
          result: { reason: "failed", threadDisposition: kind === "session_lost" ? "broken" : "reusable", ...(run.usage ? { usage: run.usage } : {}), ...retry },
        });
      };

      const closeAgent = async (agent) => {
        let timer;
        try {
          await Promise.race([
            Promise.resolve(agent?.close?.()),
            new Promise((resolve) => (timer = setTimeout(resolve, CLOSE_GRACE_MS))),
          ]);
        } catch {
          // best effort
        } finally {
          clearTimeout(timer);
        }
      };

      const attachBackgroundShells = (session) => attachSessionBackgroundShells(session, { sessions, send: ctx.send });
      const cleanupBackgroundShells = (session) => cleanupSessionBackgroundShells(session, { send: ctx.send });

      return {
        async handle(request) {
          switch (request.type) {
            case "open": {
              const { sessionId, cwd, options = {}, confinement } = request;
              if (confinement?.argvPrefix !== undefined) {
                throw protocolError("UnsupportedConfinement", "Cursor runs in one shared host and cannot take a per-run argv prefix; start the host under the prefix instead.", "unsupported");
              }
              if (request.operation === "fork") throw protocolError("UnsupportedRequest", "Cursor sessions cannot be forked.", "unsupported");
              if (!["create", "resume"].includes(request.operation)) throw protocolError("InvalidRequest", `unknown open operation ${request.operation}`, "invalid_request");
              if (options.apiKey !== undefined || options.local?.apiKey !== undefined) {
                throw protocolError("InvalidRequest", "The API key is set with CURSOR_API_KEY or browser sign-in, never in a request.", "invalid_request");
              }
              if (sessions.has(sessionId)) throw protocolError("InvalidRequest", "this session is already open", "invalid_request");
              if (confinement?.env && Object.keys(confinement.env).length > 0) {
                ctx.log({ type: "confinementEnvNotApplied", keys: Object.keys(confinement.env), reason: "pooled host" });
              }
              if (request.operation === "resume" && !request.engineSessionId) throw protocolError("InvalidRequest", "resume needs engineSessionId", "invalid_request");

              const policy = resolveCursorAgentPolicy(options, platform);
              const {
                runtimeMode: _rm,
                autoReview: _ar,
                instanceId: _iid,
                stateDir: _sd,
                expandWorkspaceMcp,
                env: rawOptionEnv,
                ...sdkOptions
              } = options;
              const optionEnv = stripEndpointEnv(rawOptionEnv);

              const sessionEnv = { ...env };
              const addedEnv = mergeOptionEnv(sessionEnv, optionEnv, { makeError: protocolError });
              const rawOptionKey = optionEnv ? envValue(optionEnv, "CURSOR_API_KEY") : undefined;
              const rawOptionToken = optionEnv ? envValue(optionEnv, "CURSOR_AUTH_TOKEN") : undefined;
              if (typeof rawOptionKey === "string" && rawOptionKey !== "") trackSecret(rawOptionKey);
              if (typeof rawOptionToken === "string" && rawOptionToken !== "") trackSecret(rawOptionToken);
              if (addedEnv.length > 0) ctx.log({ type: "envAdded", keys: addedEnv });

              const optionApiKey =
                typeof rawOptionKey === "string" && rawOptionKey.trim() !== ""
                  ? trackSecret(rawOptionKey.trim())
                  : undefined;
              const activeKey = optionApiKey ?? (await resolveKey({ instanceId: options.instanceId, stateDir: options.stateDir }));

              let mergedMcp = sdkOptions.mcpServers;
              if (expandWorkspaceMcp !== false && cwd) {
                const expanded = await loadWorkspaceMcpServers({
                  cwd,
                  env: sessionEnv,
                  includeProject: policy.includeProjectConfig,
                  homeDir,
                });
                if (Object.keys(expanded).length > 0) {
                  mergedMcp = { ...expanded, ...(mergedMcp ?? {}) };
                }
              }

              const mergedLocalEnv =
                optionEnv !== undefined ? { ...(sdkOptions.local?.env ?? {}), ...optionEnv } : sdkOptions.local?.env;
              const localOptions = {
                enableAgentRetries: true,
                ...sdkOptions.local,
                ...(mergedLocalEnv !== undefined ? { env: mergedLocalEnv } : {}),
                ...(policy.autoReview !== undefined ? { autoReview: policy.autoReview } : {}),
                sandboxOptions: { ...(sdkOptions.local?.sandboxOptions ?? {}), enabled: policy.sandboxEnabled },
                ...(cwd ? { cwd } : {}),
              };
              const agentOptions = {
                ...sdkOptions,
                ...(policy.mode !== undefined ? { mode: policy.mode } : {}),
                ...(mergedMcp !== undefined ? { mcpServers: mergedMcp } : {}),
                ...(activeKey ? { apiKey: activeKey } : {}),
                local: localOptions,
              };

              const sdkModule = await load().catch(fail);
              const { Agent } = sdkModule;
              let agent;
              try {
                agent = request.operation === "resume"
                  ? await Agent.resume(request.engineSessionId, agentOptions)
                  : await Agent.create(agentOptions);
              } catch (cause) {
                const clean = sanitize(cause);
                if (request.operation === "resume" && clean.kind === "engine" && /not found|no such agent|unknown agent|does not exist/i.test(clean.message)) clean.kind = "session_lost";
                throw clean;
              }
              const session = {
                id: sessionId,
                agent,
                cwd,
                run: null,
                backgroundShells: new Map(),
                store: localOptions.store,
                checkpointStore: localOptions.store?.checkpoints,
              };
              sessions.set(sessionId, session);
              attachBackgroundShells(session);
              return { engineSessionId: agent.agentId };
            }
            case "send": {
              const session = sessions.get(request.sessionId);
              if (!session) throw protocolError("UnknownSession", "unknown session", "invalid_request");
              if (session.run) throw protocolError("RunInProgress", "a run is already open on this session", "invalid_request");
              const message = request.message;
              const rawText = typeof message === "string" ? message : message?.text;
              const compact = typeof rawText === "string" ? parseCompactCommand(rawText) : null;
              if (compact !== null) {
                if (typeof message === "object" && message !== null && (message.attachments?.length ?? 0) > 0) {
                  throw protocolError("InvalidAttachment", "/compact takes no attachments.", "invalid_request");
                }
                if (typeof session.agent.summarize !== "function") {
                  throw protocolError("UnsupportedRequest", "This Cursor SDK version does not support /compact. Start a new thread to continue with a fresh context.", "unsupported");
                }
              }
              const payload = compact !== null ? rawText : await buildCursorSendPayload(message, { ...(readFile ? { readFile } : {}) });
              const rawSendOptions = request.options ?? {};
              const sendOptions = {
                ...(rawSendOptions.model !== undefined ? { model: rawSendOptions.model } : {}),
                ...(rawSendOptions.mode !== undefined ? { mode: rawSendOptions.mode } : {}),
              };
              if (sendOptions.mode !== undefined && sendOptions.mode !== "agent" && sendOptions.mode !== "plan") {
                throw protocolError("InvalidRequest", `Cursor mode must be "agent" or "plan", got "${sendOptions.mode}".`, "invalid_request");
              }
              const sendId = request.id;
              const run = { sendId, done: false, ready: false, pending: [], handle: null, turnEnded: false, usage: undefined, compact: compact !== null, sawSummaryCompleted: false };
              const emit = (update) => ctx.send({ type: "delta", sendId, update });
              session.run = run;
              runs.set(sendId, session);
              starting.add(sendId);
              let waitPromise;
              try {
                if (compact !== null) {
                  run.pending.push({ type: "summary-started", trigger: "manual" });
                  const returned = await session.agent.summarize();
                  if (returned && typeof returned.wait === "function") {
                    run.handle = returned;
                    waitPromise = Promise.resolve(returned.wait()).then((res) =>
                      res && typeof res === "object" && typeof res.status === "string" ? res : { status: "finished" },
                    );
                  } else {
                    waitPromise = Promise.resolve(
                      returned && typeof returned === "object" && typeof returned.status === "string" ? returned : { status: "finished" },
                    );
                  }
                } else {
                  run.handle = await session.agent.send(payload, {
                    ...sendOptions,
                    onDelta: async ({ update }) => {
                      if (run.done) return;
                      if (update?.type === "turn-ended") {
                        run.turnEnded = true;
                        run.usage = addUsage(run.usage, update.usage);
                      }
                      if (update?.type === "summary-completed") {
                        run.sawSummaryCompleted = true;
                      }
                      const cleanUpdate = sanitizeDeltaUpdate(update);
                      emitDelta(run, cleanUpdate);
                      const generatedImage = extractGeneratedImageEvent(update);
                      if (generatedImage) emitDelta(run, generatedImage);
                      const taskBg = projectTaskBackgroundEvent(update);
                      if (taskBg) ctx.send({ type: "background", sessionId: session.id, event: taskBg });
                    },
                  });
                  waitPromise = Promise.resolve(run.handle.wait());
                }
              } catch (cause) {
                if (session.run === run) session.run = null;
                runs.delete(sendId);
                pendingCancel.delete(sendId);
                return fail(cause);
              } finally {
                starting.delete(sendId);
              }
              if (pendingCancel.delete(sendId) || run.done) {
                waitPromise?.catch(() => {});
                await cancelRun(run).catch(() => {});
                if (session.run === run) session.run = null;
                runs.delete(sendId);
                throw protocolError("AbortError", "The run was cancelled while starting.", "cancelled");
              }
              const ready = new Promise((resolve) =>
                setImmediate(() => {
                  run.ready = true;
                  for (const update of run.pending.splice(0)) emit(update);
                  resolve();
                }),
              );
              waitPromise.then(
                (result) => ready.then(() => settle(session, run, result)),
                (cause) => ready.then(() => failRun(session, run, cause)),
              );
              const runId = run.handle?.id ?? run.handle?.runId ?? `run-${sendId}`;
              return { runId, engineSessionId: session.agent.agentId, turnId: runId };
            }
            case "steer": {
              const session = runs.get(request.sendId);
              const run = session?.run;
              if (!run?.handle?.steer || run.compact) return { outcome: "rejected", messageId: request.messageId };
              if (typeof request.text !== "string" || request.text.trim() === "") throw protocolError("InvalidRequest", "steer needs text", "invalid_request");
              const outcome = await run.handle.steer(request.text).catch(fail);
              return { outcome: outcome === "complete_delivered" ? "accepted" : "rejected", messageId: request.messageId };
            }
            case "cancel": {
              const session = runs.get(request.sendId);
              const run = session?.run;
              if (!run) {
                if (starting.has(request.sendId)) {
                  pendingCancel.add(request.sendId);
                  return { cancelled: true };
                }
                return { cancelled: false };
              }
              if (run.handle) await cancelRun(run).catch(fail);
              else pendingCancel.add(request.sendId);
              return { cancelled: true };
            }
            case "rollback": {
              const session = sessions.get(request.sessionId);
              if (!session) throw protocolError("UnknownSession", "unknown session", "invalid_request");
              if (session.run) throw protocolError("RunInProgress", "cannot rollback while a run is in progress", "invalid_request");
              const sdkModule = await load().catch(fail);
              return await rewindSessionAfterRun({
                agent: session.agent,
                agentId: session.agent.agentId,
                toTurn: request.toTurn ?? request.runId,
                store: session.store,
                checkpointStore: session.checkpointStore,
                sdkModule,
                cwd: session.cwd,
              }).catch(fail);
            }
            case "stopTask": {
              const session = sessions.get(request.sessionId);
              if (!session) throw protocolError("UnknownSession", "unknown session", "invalid_request");
              const shell = session.backgroundShells.get(request.taskId);
              if (!shell) return { stopped: false };
              shell.stop?.();
              if (request.wait === true) {
                await Promise.race([shell.ended, new Promise((r) => setTimeout(r, CLOSE_GRACE_MS))]);
              }
              return { stopped: true };
            }
            case "respond": {
              ctx.log({ type: "lateRespond", requestId: request.requestId });
              return null;
            }
            case "models": {
              const call = requestEnv(request);
              return await readCatalog({ instanceId: request.instanceId, stateDir: request.stateDir, env: call.env, refresh: request.refresh === true }).catch(fail);
            }
            case "usage": {
              let session;
              if (request.sessionId !== undefined) {
                session = sessions.get(request.sessionId);
                if (!session) throw protocolError("UnknownSession", "unknown session", "invalid_request");
              }
              const call = requestEnv(request);
              return { usage: session?.lastUsage ?? null, limits: await readLimits({ instanceId: request.instanceId, stateDir: request.stateDir, env: call.env, refresh: request.refresh === true }) };
            }
            case "limits": {
              const call = requestEnv(request);
              return await readLimits({ instanceId: request.instanceId, stateDir: request.stateDir, env: call.env, refresh: request.refresh === true });
            }
            case "skills":
              return { skills: await discoverCursorSkills({ cwd: request.cwd, env, homeDir }) };
            case "one_shot": {
              const sdkModule = await load().catch(fail);
              const call = requestEnv(request);
              const activeKey = await resolveKey({ instanceId: request.instanceId, stateDir: request.stateDir, env: call.env });
              return await runCursorOneShot({
                sdkModule,
                apiKey: activeKey,
                prompt: request.prompt,
                model: request.model,
                cwd: request.cwd,
                env: call.additions,
                platform,
              }).catch(fail);
            }
            case "auth/status":
              return await auth.authStatus({ instanceId: request.instanceId, stateDir: request.stateDir }).catch(fail);
            case "auth/login":
              return await auth.authLogin({
                instanceId: request.instanceId,
                stateDir: request.stateDir,
                openBrowser: request.openBrowser,
                apiKeyName: request.apiKeyName,
                apiKeyTtlMs: request.apiKeyTtlMs,
                backendUrl: request.backendUrl,
                websiteUrl: request.websiteUrl,
                requestId: request.id,
                onLoginUrl: (url) => {
                  ctx.send({
                    type: "auth",
                    requestId: request.id,
                    event: "loginUrl",
                    url,
                    ...(request.instanceId ? { instanceId: request.instanceId } : {}),
                  });
                },
              }).then((res) => (invalidateReaders(), res), fail);
            case "auth/logout":
              return await auth.authLogout({ instanceId: request.instanceId, stateDir: request.stateDir }).then((res) => (invalidateReaders(), res), fail);
            case "auth/cancel":
              return auth.authCancel({ instanceId: request.instanceId, stateDir: request.stateDir, requestId: request.requestId });
            case "closeSession": {
              const session = sessions.get(request.sessionId);
              if (!session) return null;
              sessions.delete(request.sessionId);
              const run = session.run;
              if (run && starting.has(run.sendId)) run.done = true;
              else if (run) {
                await cancelRun(run).catch(() => {});
                finish(session, run, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
              }
              cleanupBackgroundShells(session);
              await closeAgent(session.agent);
              return null;
            }
            default:
              throw protocolError("UnsupportedRequest", `unsupported request ${request.type}`, "unsupported");
          }
        },
        async close() {
          auth.close();
          invalidateReaders();
          const all = [...sessions.values()];
          sessions.clear();
          await Promise.all(all.map(async (s) => {
            if (s.run) await cancelRun(s.run).catch(() => {});
            s.run = null;
            cleanupBackgroundShells(s);
            await closeAgent(s.agent);
          }));
        },
      };
    },
  };
}
