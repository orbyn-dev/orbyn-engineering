import { createTtlCache, digestValue, resolveWindowsLaunch as codexLaunch } from "../shared.mjs";
import {
  APP_SERVER_ARGS, ASK_POLICY, CLIENT_NAME, HOLD_LIMIT_MS, READ_ONLY, REQUEST_TIMEOUT_MS,
  SDK_VERSION, START_TIMEOUT_MS, WAKE_GRACE_MS, WORKSPACE_WRITE, codexLimits, codexModels,
  hostError, mapCodexError,
} from "./errorsAndCatalog.mjs";
import {
  CodexAppServerClient, answerFor, beginTurnUsage, defaultSpawn, makeTurnUsageState,
  messageInput, threadParams, turnParams,
} from "./client.mjs";
import { createCodexEvents } from "./events.mjs";

export function codexFamily({ spawn = defaultSpawn, startTimeoutMs = START_TIMEOUT_MS, requestTimeoutMs = REQUEST_TIMEOUT_MS, wakeGraceMs = WAKE_GRACE_MS, holdLimitMs = HOLD_LIMIT_MS, quietMs = 5 * 60_000 } = {}) {
  return {
    name: "codex",
    sdk: { name: "codex app-server", version: SDK_VERSION },
    capabilities: ["steer", "fork", "rollback", "models", "usage", "readHistory", "backgroundReport"],
    create(ctx) {
      const sessions = new Map(); // host sessionId -> session
      const processes = new Map(); // confinement key -> process record
      const live = new Set(); // every app-server this host started, including throwaways
      const turnHistory = new Map(); // engineSessionId -> turn ids this host has seen, across resumes
      const pending = new Map(); // requestId -> {session, method, params, resolve, responded}
      const modelsCache = createTtlCache({ ttlMs: 45_000, maxEntries: 32 });
      const limitsCache = createTtlCache({ ttlMs: 30_000, maxEntries: 16 });

      const {
        mapThread, rememberTurn, stopAgents, finish, cancelledFrame,
        handleServerRequest, handleNotification, handleProcessExit, refusePending,
      } = createCodexEvents({ ctx, sessions, processes, live, turnHistory, pending, wakeGraceMs, holdLimitMs, quietMs });

      const sessionOf = (id) => {
        const session = sessions.get(id);
        if (!session) throw hostError("UnknownSession", "unknown session", "invalid_request");
        return session;
      };
      const usableProcess = (session) => Boolean(session.process && !session.process.exited && !session.process.client.closed);
      const runOf = (sendId) => {
        for (const session of sessions.values()) if (session.run?.sendId === sendId) return session;
        return undefined;
      };

      const confinementKey = (request, options) => {
        const confinement = request.confinement;
        return digestValue({
          prefix: confinement?.argvPrefix ?? null,
          env: confinement?.env ?? null,
          cwd: confinement?.cwd ?? null,
          codexPath: options.codexPath ?? null,
          added: options.env ?? options.envAdditions ?? null,
        });
      };

      const startProcess = async (request, options, { reuse = true } = {}) => {
        const confinement = request.confinement;
        if (confinement !== undefined && (typeof confinement !== "object" || confinement === null || Array.isArray(confinement))) {
          throw hostError("InvalidConfinement", "confinement must be an object.", "invalid_request");
        }
        if (confinement?.env !== undefined && (typeof confinement.env !== "object" || confinement.env === null || Array.isArray(confinement.env))) {
          throw hostError("InvalidConfinement", "confinement.env must be an object.", "invalid_request");
        }
        if (confinement?.cwd !== undefined && typeof confinement.cwd !== "string") {
          throw hostError("InvalidConfinement", "confinement.cwd must be a path.", "invalid_request");
        }
        const prefix = confinement?.argvPrefix;
        if (prefix !== undefined && !(Array.isArray(prefix) && prefix.length > 0 && prefix.every((part) => typeof part === "string" && part.length > 0))) {
          throw hostError("InvalidConfinement", "confinement.argvPrefix must be a list of non-empty strings.", "invalid_request");
        }
        const key = confinementKey(request, options);
        const existing = reuse ? processes.get(key) : undefined;
        if (existing && !existing.exited && !existing.closing) return existing;
        const fromCore = confinement?.env !== undefined;
        const env = {};
        for (const [name, value] of Object.entries(fromCore ? confinement.env : process.env)) {
          if (typeof value === "string") env[name] = value;
        }
        const additions = options.env ?? options.envAdditions;
        const added = [];
        if (additions !== undefined) {
          if (typeof additions !== "object" || additions === null || Array.isArray(additions)) throw hostError("InvalidEnv", "options.env must be an object of strings.", "invalid_request");
          for (const [name, value] of Object.entries(additions)) {
            if (typeof value !== "string") throw hostError("InvalidEnv", "options.env values must be strings.", "invalid_request");
            if (env[name] !== value) added.push(name);
            env[name] = value;
          }
        }
        if (added.length > 0) ctx.log({ type: "envAdded", keys: added });
        const binary = options.codexPath ?? "codex";
        const launch = prefix === undefined ? codexLaunch(binary, env) : { command: binary, args: [] };
        const [command, ...rest] = prefix === undefined ? [launch.command, ...launch.args] : [...prefix, binary];
        const args = [...rest, ...APP_SERVER_ARGS];
        let child;
        try {
          child = spawn({ command, args, cwd: confinement?.cwd ?? request.cwd ?? process.cwd(), env });
        } catch (cause) {
          throw mapCodexError(cause);
        }
        let proc;
        const client = new CodexAppServerClient({
          child,
          onNotification: (notification) => handleNotification(proc, notification),
          onRequest: (message) => handleServerRequest(proc, message),
          onExit: (exit) => handleProcessExit(proc, exit),
          onProtocolError: (message) => ctx.log({ type: "protocolError", message }),
        });
        proc = { key, child, client, sessions: new Set(), threadToSession: new Map(), ready: false, busy: 0, exited: false, closing: false, throwaway: !reuse };
        live.add(proc);
        if (reuse) processes.set(key, proc);
        try {
          await client.request(
            "initialize",
            { clientInfo: { name: CLIENT_NAME, title: CLIENT_NAME, version: "0.1.0" }, capabilities: { experimentalApi: true } },
            startTimeoutMs,
          );
          client.notify("initialized");
          proc.ready = true;
          return proc;
        } catch (cause) {
          proc.closing = true;
          live.delete(proc);
          if (processes.get(key) === proc) processes.delete(key);
          await client.close();
          throw mapCodexError(cause);
        }
      };

      const closeProcess = async (proc) => {
        if (proc.exited || proc.closing) return;
        proc.closing = true;
        live.delete(proc);
        if (processes.get(proc.key) === proc) processes.delete(proc.key);
        await proc.client.close();
      };

      const withThrowaway = async (request, options, run) => {
        const proc = await startProcess({ cwd: request.cwd ?? process.cwd(), confinement: request.confinement }, options, { reuse: false });
        try {
          return await run(proc);
        } finally {
          await closeProcess(proc);
        }
      };

      const withProcess = async (request, options, run) => {
        const existing = processes.get(confinementKey(request, options));
        if (existing && existing.ready && existing.sessions.size > 0 && !existing.exited && !existing.closing && !existing.client.closed) {
          existing.busy += 1;
          try {
            return await run(existing);
          } catch (cause) {
            if (!existing.exited && !existing.closing && !existing.client.closed) throw cause;
          } finally {
            existing.busy -= 1;
            if (existing.sessions.size === 0 && existing.busy === 0) await closeProcess(existing);
          }
        }
        return await withThrowaway(request, options, run);
      };

      return {
        async handle(request) {
          switch (request.type) {
            case "open": {
              const { sessionId, engineSessionId, operation, cwd, options = {} } = request;
              if (typeof sessionId !== "string" || sessionId === "") throw hostError("InvalidOpen", "open needs a sessionId.", "invalid_request");
              if (sessions.has(sessionId)) throw hostError("SessionOpen", "this session is already open", "invalid_request");
              if (typeof operation !== "string") throw hostError("InvalidOpen", "open needs an operation.", "invalid_request");
              if (!["create", "resume", "fork"].includes(operation)) throw hostError("UnsupportedOpen", `Codex cannot ${operation} a session.`, "unsupported");
              if (operation !== "create" && typeof engineSessionId !== "string") throw hostError("InvalidOpen", `${operation} needs engineSessionId.`, "invalid_request");
              if (typeof options !== "object" || options === null || Array.isArray(options)) throw hostError("InvalidOptions", "options must be an object.", "invalid_request");
              const mode = options.mode ?? READ_ONLY;
              if (mode !== READ_ONLY && mode !== WORKSPACE_WRITE) throw hostError("InvalidMode", `options.mode must be "${READ_ONLY}" or "${WORKSPACE_WRITE}".`, "invalid_request");
              const approvalPolicy = options.approvalPolicy ?? ASK_POLICY;
              if (approvalPolicy !== "on-request" && approvalPolicy !== "untrusted") throw hostError("InvalidApprovalPolicy", "options.approvalPolicy may only ask.", "invalid_request");
              const session = {
                id: sessionId,
                engineSessionId,
                cwd: cwd ?? process.cwd(),
                options: { ...options, mode },
                approvalPolicy,
                effort: typeof options.effort === "string" ? options.effort : undefined,
                process: undefined,
                run: null,
                turns: [],
                agents: new Map(),
                lastUsage: null,
                closing: false,
                broken: false,
              };
              const proc = await startProcess(request, options);
              const client = proc.client;
              proc.busy += 1;
              try {
                let result;
                if (operation === "create") {
                  result = await client.request("thread/start", threadParams(session), requestTimeoutMs);
                } else if (operation === "resume") {
                  session.engineSessionId = engineSessionId;
                  result = await client.request("thread/resume", { threadId: engineSessionId, excludeTurns: true, ...threadParams(session) }, requestTimeoutMs);
                } else {
                  session.engineSessionId = engineSessionId;
                  result = await client.request("thread/fork", { threadId: engineSessionId, excludeTurns: true, ...(typeof options.atTurn === "string" ? { lastTurnId: options.atTurn } : {}), ...threadParams(session) }, requestTimeoutMs);
                }
                const threadId = result?.thread?.id;
                if (typeof threadId !== "string" || threadId === "") throw hostError("CodexThread", "Codex returned no thread id.", "engine");
                session.engineSessionId = threadId;
                session.turns = [...(turnHistory.get(threadId) ?? [])];
                session.process = proc;
                proc.sessions.add(session);
                sessions.set(sessionId, session);
                mapThread(proc, threadId, session);
                return { engineSessionId: threadId };
              } catch (cause) {
                session.closing = true;
                throw mapCodexError(cause);
              } finally {
                proc.busy -= 1;
                if (proc.sessions.size === 0 && proc.busy === 0) await closeProcess(proc);
              }
            }
            case "send": {
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("CodexStopped", "Codex stopped. Open the session again.", "session_lost");
              if (session.run) throw hostError("RunInProgress", "a run is already open on this session", "invalid_request");
              if (!usableProcess(session)) throw hostError("CodexStopped", "Codex stopped. Open the session again.", "session_lost");
              const input = messageInput(request.message);
              const effort = typeof request.options?.effort === "string" ? request.options.effort : session.effort;
              const run = {
                sendId: request.id,
                open: false,
                buffer: [],
                done: false,
                turnId: undefined,
                usageState: makeTurnUsageState(),
                held: false,
                heldFrame: undefined,
                heldUsage: undefined,
                grace: undefined,
                holdLimit: undefined,
                messageId: request.messageId,
              };
              session.run = run;
              let accepted;
              try {
                accepted = await session.process.client.request(
                  "turn/start",
                  { ...turnParams(session), ...(typeof effort === "string" ? { effort } : {}), input },
                  requestTimeoutMs,
                );
              } catch (cause) {
                if (session.run === run) session.run = null;
                const error = mapCodexError(cause);
                if (error.kind === "session_lost") session.broken = true;
                throw error;
              }
              const turnId = accepted?.turn?.id;
              if (typeof turnId === "string" && turnId !== "") {
                run.turnId = turnId;
                beginTurnUsage(run.usageState, turnId);
                rememberTurn(session, turnId);
              }
              setImmediate(() => {
                run.open = true;
                for (const frame of run.buffer.splice(0)) ctx.send(frame);
              });
              return {
                runId: `run-${request.id}`,
                engineSessionId: session.engineSessionId,
                ...(typeof run.turnId === "string" ? { turnId: run.turnId } : {}),
                ...(typeof request.messageId === "string" ? { messageId: request.messageId } : {}),
              };
            }
            case "steer": {
              const session = runOf(request.sendId);
              if (!session || session.broken || session.run?.held) return { outcome: "rejected", messageId: request.messageId };
              if (session.run?.turnId === undefined) return { outcome: "rejected", messageId: request.messageId };
              if (typeof request.text !== "string" || request.text === "") throw hostError("InvalidSteer", "steer needs text.", "invalid_request");
              try {
                await session.process.client.request(
                  "turn/steer",
                  { threadId: session.engineSessionId, expectedTurnId: session.run.turnId, input: [{ type: "text", text: request.text }] },
                  requestTimeoutMs,
                );
                return { outcome: "accepted", messageId: request.messageId };
              } catch (cause) {
                ctx.log({ type: "steerRejected", kind: mapCodexError(cause).kind });
                return { outcome: "rejected", messageId: request.messageId };
              }
            }
            case "cancel": {
              const session = runOf(request.sendId);
              if (!session || !session.run) return { cancelled: false };
              const run = session.run;
              refusePending(session, "cancel");
              // Let the client write the refusals before the interrupt, so a reply never follows it.
              await new Promise((resolve) => setImmediate(resolve));
              if (run.held) {
                stopAgents(session, "stopped");
                finish(session, run, cancelledFrame(run));
                return { cancelled: true };
              }
              if (typeof run.turnId === "string" && usableProcess(session)) {
                await session.process.client.request("turn/interrupt", { threadId: session.engineSessionId, turnId: run.turnId }, requestTimeoutMs).catch((cause) => {
                  ctx.log({ type: "interruptFailed", kind: mapCodexError(cause).kind });
                });
              }
              finish(session, run, cancelledFrame(run));
              return { cancelled: true };
            }
            case "respond": {
              const entry = pending.get(request.requestId);
              if (!entry) {
                ctx.log({ type: "lateRespond", requestId: request.requestId });
                return null;
              }
              pending.delete(request.requestId);
              entry.resolve(answerFor(entry, request.decision ?? {}, ctx));
              return null;
            }
            case "models": {
              const opts = { codexPath: request.codexPath, env: request.env };
              const slot = modelsCache.begin(digestValue({ key: confinementKey(request, opts), cwd: request.cwd ?? null }), { bypass: request.refresh === true });
              if (slot.hit) return await slot.promise;
              return await slot.track(withThrowaway(request, opts, async (proc) => {
                let account;
                try {
                  const accountResult = await proc.client.request("account/read", {}, requestTimeoutMs);
                  if (accountResult?.account) {
                    account = {
                      ...(typeof accountResult.account.type === "string" ? { type: accountResult.account.type } : {}),
                      ...(typeof accountResult.account.planType === "string" ? { planType: accountResult.account.planType } : {}),
                      ...(typeof accountResult.account.email === "string" ? { email: accountResult.account.email } : {}),
                    };
                  }
                } catch (cause) {
                  ctx.log({ type: "accountReadFailed", kind: mapCodexError(cause).kind });
                }
                const data = [];
                let cursor;
                do {
                  const page = await proc.client.request("model/list", cursor ? { cursor } : {}, requestTimeoutMs);
                  data.push(...(page?.data ?? []));
                  cursor = page?.nextCursor ?? null;
                } while (cursor);
                return { ...codexModels({ data }), ...(account ? { account } : {}) };
              }));
            }
            case "usage": {
              const session = request.sessionId === undefined ? undefined : sessionOf(request.sessionId);
              const usage = session?.lastUsage ?? null;
              const opts = { codexPath: request.codexPath, env: request.env };
              const slot = limitsCache.begin(digestValue(session && usableProcess(session) ? { procKey: session.process.key } : { key: confinementKey(request, opts) }), { shouldCache: (v) => !v.unavailable, bypass: request.refresh === true });
              if (slot.hit) return { usage, limits: await slot.promise };
              let limits;
              try {
                const read = async (proc) => proc.client.request("account/rateLimits/read", null, requestTimeoutMs);
                const result = session && usableProcess(session)
                  ? await read(session.process)
                  : await withProcess(request, opts, (proc) => read(proc));
                limits = slot.resolve(codexLimits({ checkedAt: new Date().toISOString(), ...result }));
              } catch (cause) {
                ctx.log({ type: "usageReadFailed", kind: mapCodexError(cause).kind });
                limits = slot.resolve({ checkedAt: new Date().toISOString(), windows: [], unavailable: "probeFailed", message: "Codex did not answer the usage request." });
              }
              return { usage, limits };
            }
            case "rollback": {
              const session = sessionOf(request.sessionId);
              if (typeof request.toTurn !== "string" || request.toTurn === "") throw hostError("InvalidRollback", "rollback needs toTurn.", "invalid_request");
              if (!usableProcess(session)) throw hostError("CodexStopped", "Codex stopped. Open the session again.", "session_lost");
              const client = session.process.client;
              let loaded = true;
              try {
                const read = await client.request("thread/read", { threadId: session.engineSessionId, includeTurns: false }, requestTimeoutMs);
                loaded = read?.thread?.status?.type !== "notLoaded";
              } catch (cause) {
                const error = mapCodexError(cause);
                if (error.kind !== "session_lost") throw error;
                loaded = false;
              }
              if (!loaded) {
                await client.request("thread/resume", { threadId: session.engineSessionId, excludeTurns: true, ...threadParams(session) }, requestTimeoutMs);
              }
              // The turn immediately after toTurn is the one to revert before; toTurn itself is kept,
              // as T3's rollback does. The host remembers turns it started, so a resume in this process
              // writes the same one-page list as the recording; after a host restart it pages instead.
              const index = session.turns.indexOf(request.toTurn);
              let beforeTurnId;
              if (index >= 0) {
                beforeTurnId = session.turns[index + 1];
                await client.request(
                  "thread/turns/list",
                  { threadId: session.engineSessionId, cursor: null, limit: 100, sortDirection: "desc", itemsView: "summary" },
                  requestTimeoutMs,
                );
              } else {
                let cursor = null;
                let found = false;
                let laterTurnId;
                const visited = new Set();
                while (!found) {
                  if (visited.has(cursor)) throw hostError("CodexTurns", "Codex repeated a turns cursor.", "engine");
                  visited.add(cursor);
                  const page = await client.request(
                    "thread/turns/list",
                    { threadId: session.engineSessionId, cursor, limit: 100, sortDirection: "desc", itemsView: "summary" },
                    requestTimeoutMs,
                  );
                  for (const turn of page?.data ?? []) {
                    if (turn?.id === request.toTurn) {
                      found = true;
                      break;
                    }
                    laterTurnId = turn?.id;
                  }
                  if (!found && (page?.nextCursor === null || page?.nextCursor === undefined)) break;
                  cursor = page?.nextCursor ?? null;
                }
                if (!found) throw hostError("UnknownTurn", "Codex does not have that turn.", "invalid_request");
                beforeTurnId = laterTurnId;
              }
              if (beforeTurnId !== undefined) {
                await client.request("thread/revert", { threadId: session.engineSessionId, beforeTurnId }, requestTimeoutMs);
                if (!loaded) await client.request("thread/resume", { threadId: session.engineSessionId, excludeTurns: true, ...threadParams(session) }, requestTimeoutMs);
              }
              if (index >= 0) {
                session.turns = session.turns.slice(0, index + 1);
              } else {
                session.turns = [request.toTurn];
              }
              turnHistory.set(session.engineSessionId, [...session.turns]);
              return { ok: true };
            }
            case "fork": {
              const session = sessionOf(request.sessionId);
              if (!usableProcess(session)) throw hostError("CodexStopped", "Codex stopped. Open the session again.", "session_lost");
              const client = session.process.client;
              const result = await client.request(
                "thread/fork",
                { threadId: session.engineSessionId, excludeTurns: true, ...(typeof request.atTurn === "string" ? { lastTurnId: request.atTurn } : {}), ...threadParams(session) },
                requestTimeoutMs,
              );
              const threadId = result?.thread?.id;
              if (typeof threadId !== "string" || threadId === "") throw hostError("CodexThread", "Codex returned no forked thread id.", "engine");
              return { engineSessionId: threadId };
            }
            case "readHistory": {
              const session = sessionOf(request.sessionId);
              if (!usableProcess(session)) throw hostError("CodexStopped", "Codex stopped. Open the session again.", "session_lost");
              const client = session.process.client;
              let result = await client.request("thread/read", { threadId: session.engineSessionId, includeTurns: true }, requestTimeoutMs);
              if (result?.thread?.status?.type === "notLoaded") {
                await client.request("thread/resume", { threadId: session.engineSessionId, excludeTurns: true, ...threadParams(session) }, requestTimeoutMs);
                result = await client.request("thread/read", { threadId: session.engineSessionId, includeTurns: true }, requestTimeoutMs);
              }
              return { turns: Array.isArray(result?.thread?.turns) ? result.thread.turns : [] };
            }
            case "closeSession": {
              const session = sessions.get(request.sessionId);
              if (!session) return null;
              sessions.delete(request.sessionId);
              session.closing = true;
              if (session.process) {
                for (const [threadId, owner] of session.process.threadToSession) if (owner === session) session.process.threadToSession.delete(threadId);
              }
              refusePending(session, "cancel");
              if (session.run) {
                const run = session.run;
                stopAgents(session, "stopped");
                if (!run.held && typeof run.turnId === "string" && usableProcess(session)) {
                  await session.process.client.request("turn/interrupt", { threadId: session.engineSessionId, turnId: run.turnId }, requestTimeoutMs).catch(() => {});
                }
                finish(session, run, cancelledFrame(run));
              }
              if (session.process) {
                session.process.sessions.delete(session);
                if (session.process.sessions.size === 0 && session.process.busy === 0) await closeProcess(session.process);
              }
              return null;
            }
            default:
              throw hostError("UnsupportedRequest", `unsupported request ${request.type}`, "unsupported");
          }
        },
        async close() {
          for (const session of sessions.values()) {
            session.closing = true;
            refusePending(session, "cancel");
            stopAgents(session, "stopped");
            if (session.run) finish(session, session.run, cancelledFrame(session.run));
          }
          sessions.clear();
          modelsCache.clear();
          limitsCache.clear();
          for (const proc of [...live]) await closeProcess(proc);
          processes.clear();
          live.clear();
        },
      };
    },
  };
}
