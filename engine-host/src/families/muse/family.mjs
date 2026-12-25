import { realpath } from "node:fs/promises";
import { createTtlCache, digestValue, parseCompactCommand, withTimeout } from "../shared.mjs";
import {
  CANCEL_GRACE_MS,
  ONE_SHOT_TIMEOUT_MS,
  REQUEST_TIMEOUT_MS,
  SDK_VERSION,
  START_TIMEOUT_MS,
  WAKE_GRACE_MS,
  buildMuseMcpConfig,
  buildMuseTurnInput,
  hostError,
  museApprovalMode,
  museError,
  museLimits,
  museModels,
  musePermissionProfile,
  verbatimPath,
} from "./helpers.mjs";
import { createMuseEvents } from "./events.mjs";
import { startMuseProcess } from "./lifecycle.mjs";
import { runMuseOneShot } from "./textGen.mjs";

export function museFamily({
  loadSdk,
  startTimeoutMs = START_TIMEOUT_MS,
  requestTimeoutMs = REQUEST_TIMEOUT_MS,
  oneShotTimeoutMs = ONE_SHOT_TIMEOUT_MS,
  wakeGraceMs = WAKE_GRACE_MS,
  onProcessSpawn,
  onProcessExit,
}) {
  return {
    name: "muse",
    sdk: { name: "@muse-code/sdk", version: SDK_VERSION },
    capabilities: ["steer", "models", "usage", "oneShot"],
    create(ctx) {
      const sessions = new Map(); // host sessionId -> session
      const pending = new Map(); // requestId -> {session, kind, native}
      const modelsCache = createTtlCache({ ttlMs: 45_000, maxEntries: 32 });
      let subscription; // latest account-wide `usage/changed`, shared by every session's process
      let sdkPromise;
      const sdk = () => (sdkPromise ??= Promise.resolve().then(loadSdk));
      const launchKeyFor = (confinement, musePath, env) =>
        digestValue({ prefix: confinement?.argvPrefix ?? null, env: confinement?.env ?? null, cwd: confinement?.cwd ?? null, musePath: musePath ?? null, added: env ?? null });

      const { forget, finish, lose, handleNotification, onNotification } = createMuseEvents({
        ctx,
        pending,
        wakeGraceMs,
        onSubscription: (report) => {
          subscription = report;
        },
      });

      const call = async (session, method, params, options) => {
        try {
          return await withTimeout(
            session.host.connection.command(method, { sessionId: session.engineSessionId, ...params }, { maxAttempts: 1, ...options }),
            requestTimeoutMs,
            () => hostError("MuseTimeout", `Muse ${method} timed out; its process was stopped.`, "network"),
          );
        } catch (cause) {
          const error = museError(cause);
          if (error.name === "MuseTimeout") lose(session, error);
          throw error;
        }
      };

      const sessionOf = (id) => {
        const session = sessions.get(id);
        if (!session) throw hostError("UnknownSession", "unknown session", "invalid_request");
        return session;
      };
      const runOf = (id) => [...sessions.values()].find((s) => s.run?.sendId === id);

      return {
        async handle(request) {
          switch (request.type) {
            case "open": {
              const { sessionId, cwd, options = {}, operation } = request;
              if (sessions.has(sessionId)) throw hostError("SessionOpen", "this session is already open", "invalid_request");
              if (operation === "fork") throw hostError("UnsupportedFork", "Muse Code cannot fork a session yet.", "unsupported");
              if (options.serverUrl !== undefined) throw hostError("UnsupportedServer", "Attaching to a running Muse server is not supported.", "unsupported");
              if (operation === "resume" && typeof request.engineSessionId !== "string") throw hostError("InvalidOpen", "resume needs engineSessionId.", "invalid_request");
              const requestedMcpConfig = buildMuseMcpConfig(options);
              const sdkModule = await sdk();
              let session;
              const host = await startMuseProcess({
                sdkModule,
                request,
                ctx,
                readOnly: false,
                startTimeoutMs,
                onProcessSpawn: (pid) => {
                  ctx.log({ type: "museSpawned", sessionId, pid });
                  onProcessSpawn?.(pid);
                },
                onProcessExit: (exit) => {
                  onProcessExit?.(exit);
                  if (session) lose(session, new Error(`Muse exited (${exit?.code ?? exit?.signal}).`));
                },
              });
              session = { id: sessionId, cwd, options, host, launchKey: launchKeyFor(request.confinement, options.musePath, options.env), busy: 0, engineSessionId: undefined, run: null, workflows: new Map(), closing: false, broken: false };
              host.connection.onNotification((n) => onNotification(session, n));
              host.connection.onProtocolError((e) => ctx.log({ type: "protocolError", message: String(e?.message) }));
              host.connection.onServerRequest(async (r) => {
                if (r.method === "approval/request" || r.method === "userInput/request") return {};
                throw new Error(`Unsupported Muse server request: ${r.method}`);
              });
              void host.connection.closed.then(() => lose(session, new Error("The Muse connection closed.")));
              void Promise.resolve(host.exited).then((exit) => lose(session, new Error(`Muse exited (${exit?.code ?? exit?.signal}).`)));
              try {
                const workspaceRoot = await realpath(cwd).catch(() => cwd);
                session.root = workspaceRoot;
                const granted = Array.isArray(host.initializeResult?.grantedCapabilities) ? host.initializeResult.grantedCapabilities : [];
                const config = requestedMcpConfig && granted.includes("sessionMcp") ? requestedMcpConfig : undefined;
                if (requestedMcpConfig && !config) ctx.log({ type: "mcpCapabilityMissing", sessionId });
                const approvalMode = museApprovalMode(options.mode);
                const permissionProfile = musePermissionProfile(options.mode);
                if (operation === "resume") {
                  session.engineSessionId = request.engineSessionId;
                  const result = await call(session, "session/resume", {
                    excludeItems: true,
                    ...(config ? { config } : {}),
                    permissionProfile,
                  });
                  if (result.session?.sessionId !== session.engineSessionId) throw hostError("MuseSession", "Muse returned a different session.", "engine");
                  await call(session, "session/setApprovalMode", { mode: approvalMode });
                } else {
                  session.engineSessionId = host.connection.mintCommandId();
                  const result = await call(session, "session/start", {
                    workspaceRoot,
                    ...(config ? { config } : {}),
                    ...(options.model ? { modelId: options.model } : {}),
                    providerId: "meta",
                    approvalMode,
                    permissionProfile,
                  });
                  if (result.session?.sessionId !== session.engineSessionId) throw hostError("MuseSession", "Muse returned a different session.", "engine");
                }
              } catch (cause) {
                session.closing = true;
                await Promise.resolve(host.close()).catch(() => {});
                throw museError(cause);
              }
              sessions.set(sessionId, session);
              return { engineSessionId: session.engineSessionId };
            }
            case "send": {
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("MuseServerLost", "Muse stopped. Open the session again.", "session_lost");
              if (session.run) throw hostError("RunInProgress", "a run is already open on this session", "invalid_request");
              const message = request.message;
              const text = typeof message === "string" ? message : message?.text;
              if (typeof text !== "string") throw hostError("InvalidMessage", "message must be text.", "invalid_request");
              const compact = parseCompactCommand(text);
              const attachments = typeof message === "object" && message !== null ? message.attachments : undefined;
              if (compact !== null && Array.isArray(attachments) && attachments.length > 0) {
                throw hostError("InvalidAttachment", "/compact takes no attachments.", "invalid_request");
              }
              const input = compact === null ? await buildMuseTurnInput(text, attachments) : undefined;
              const run = { sendId: request.id, open: false, buffer: [], early: [], done: false, admitted: false, turnId: undefined, held: false, compact: compact !== null };
              session.run = run;
              if (compact !== null) {
                try {
                  const result = await call(session, "session/compact", {}, { maxAttempts: 1 });
                  if (result?.status === "noop") {
                    throw hostError("MuseCompactNoop", result.reason ?? "Muse has no context to compact.", "engine");
                  }
                  if (result?.status !== "accepted") {
                    throw hostError("MuseCompact", `Muse returned an unexpected compaction status: ${String(result?.status ?? "unknown")}.`, "engine");
                  }
                } catch (cause) {
                  if (session.run === run) session.run = null;
                  throw museError(cause);
                }
                run.admitted = true;
                for (const n of run.early.splice(0)) handleNotification(session, n);
                setImmediate(() => {
                  run.open = true;
                  for (const frame of run.buffer.splice(0)) ctx.send(frame);
                });
                return { runId: `run-${request.id}`, engineSessionId: session.engineSessionId };
              }
              const effort = request.options?.effort ?? session.options.effort;
              let accepted;
              try {
                accepted = await call(
                  session,
                  "turn/start",
                  {
                    input,
                    workspaceRoots: [process.platform === "win32" ? verbatimPath(session.root) : session.root],
                    ifBusy: "queue",
                    ...(effort ? { reasoningEffort: effort } : {}),
                  },
                  { maxAttempts: 3 },
                );
              } catch (cause) {
                if (session.run === run) session.run = null;
                throw museError(cause);
              }
              run.admitted = true;
              run.turnId = accepted.turnId;
              for (const n of run.early.splice(0)) handleNotification(session, n);
              setImmediate(() => {
                run.open = true;
                for (const frame of run.buffer.splice(0)) ctx.send(frame);
              });
              return { runId: `run-${request.id}`, engineSessionId: session.engineSessionId, turnId: run.turnId };
            }
            case "steer": {
              const session = runOf(request.sendId);
              if (!session || session.broken || session.run.held || session.run.compact) return { outcome: "rejected", messageId: request.messageId };
              try {
                await call(session, "turn/steer", { expectedTurnId: session.run.turnId, input: [{ type: "text", text: request.text }] });
                return { outcome: "accepted", messageId: request.messageId };
              } catch (cause) {
                ctx.log({ type: "steerRejected", kind: museError(cause).kind });
                return { outcome: "rejected", messageId: request.messageId };
              }
            }
            case "cancel": {
              const session = runOf(request.sendId);
              if (!session || session.broken) return { cancelled: false };
              const run = session.run;
              if (run.held) {
                // The turn is over; a running workflow is not stopped by an interrupt (stopTask is Planned).
                ctx.log({ type: "cancelHeld", workflows: [...session.workflows].filter(([, w]) => w.running).map(([id]) => id) });
                finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
                return { cancelled: true };
              }
              if (run.turnId === undefined) {
                finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
                return { cancelled: true };
              }
              const ended = new Promise((resolve) => (run.ended = resolve));
              try {
                await call(session, "turn/interrupt", { turnId: run.turnId });
              } catch (cause) {
                throw museError(cause);
              }
              await Promise.race([ended, new Promise((r) => setTimeout(r, session.options.cancelGraceMs ?? CANCEL_GRACE_MS).unref?.())]);
              finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
              return { cancelled: true };
            }
            case "respond": {
              const entry = pending.get(request.requestId);
              if (!entry) {
                ctx.log({ type: "lateRespond", requestId: request.requestId });
                return null;
              }
              const { session } = entry;
              const d = request.decision ?? {};
              if (entry.kind === "question") {
                if (!d.answers) throw hostError("UnsupportedSkip", "Muse cannot skip a question; answer it or cancel the run.", "unsupported");
                const answers = [];
                for (const q of entry.native.questions) {
                  const raw = d.answers[q.question];
                  if (typeof raw !== "string" || raw.trim() === "") throw hostError("InvalidAnswer", `Answer the question: ${q.question}`, "invalid_request");
                  const labels = q.options.map((o) => o.label);
                  const values = labels.includes(raw) ? [raw] : q.selection?.mode === "multiple" ? raw.split(",").map((v) => v.trim()).filter(Boolean) : [raw];
                  const selected = values.filter((v) => labels.includes(v));
                  const free = values.filter((v) => !labels.includes(v)).join("\n");
                  answers.push({ questionId: q.id, ...(selected.length ? (q.selection?.mode === "multiple" ? { selectedLabels: selected } : { selectedLabel: selected[0] }) : {}), ...(free ? (selected.length ? { note: free } : { freeText: free }) : {}) });
                }
                pending.delete(request.requestId);
                await call(session, "userInput/answer", { userInputId: entry.native.userInputId, answers });
                return null;
              }
              const choices = entry.native.availableChoices ?? [];
              // Once-only: allow is the "approved" choice with scope "once". An engine that offers only a wider
              // allow gets a refusal, and a persistent deny rule is never picked.
              const allow = choices.find((c) => c.decision === "approved" && c.scope === "once");
              const deny = choices.find((c) => c.decision === "denied" && c.scope === "once") ?? choices.find((c) => c.decision === "abort" && c.scope === "once");
              const choice = d.behavior === "allow" && allow ? allow : deny;
              if (!choice) {
                // No way to refuse: stop the turn that asked.
                pending.delete(request.requestId);
                if (entry.native.turnId) await call(session, "turn/interrupt", { turnId: entry.native.turnId });
                return null;
              }
              entry.answered = true;
              try {
                await call(session, "approval/decide", { approvalId: entry.native.approvalId, requirementId: entry.native.currentRequirementId, choiceId: choice.choiceId });
              } catch (cause) {
                entry.answered = false;
                throw museError(cause);
              }
              return null;
            }
            case "models": {
              const env = request.options?.env ?? request.env;
              const launchKey = launchKeyFor(request.confinement, request.musePath, env);
              const reqCwd = request.cwd ?? null;
              return await modelsCache.get(
                digestValue({ launchKey, cwd: reqCwd }),
                async () => {
                  const reusable = [...sessions.values()].find((s) => !s.broken && !s.closing && s.launchKey === launchKey && (s.cwd ?? null) === reqCwd);
                  if (reusable) {
                    reusable.busy += 1;
                    try {
                      const catalog = await withTimeout(reusable.host.connection.request("model/list", {}), requestTimeoutMs, () => hostError("MuseTimeout", "Muse model/list timed out.", "network"));
                      return museModels(catalog);
                    } catch (cause) {
                      if (!reusable.broken && !reusable.closing) throw museError(cause);
                    } finally {
                      reusable.busy -= 1;
                      if (reusable.closing && reusable.busy === 0) await Promise.resolve(reusable.host.close()).catch(() => {});
                    }
                  }
                  const sdkModule = await sdk();
                  const host = await startMuseProcess({
                    sdkModule,
                    request: {
                      cwd: request.cwd ?? process.cwd(),
                      options: { ...(request.musePath !== undefined ? { musePath: request.musePath } : {}), ...(env !== undefined ? { env } : {}) },
                      confinement: request.confinement,
                    },
                    ctx,
                    readOnly: true,
                    sessionLogging: false,
                    startTimeoutMs,
                    onProcessSpawn,
                    onProcessExit,
                  });
                  try {
                    const catalog = await withTimeout(host.connection.request("model/list", {}), requestTimeoutMs, () => hostError("MuseTimeout", "Muse model/list timed out; its process was stopped.", "network"));
                    return museModels(catalog);
                  } catch (cause) {
                    throw museError(cause);
                  } finally {
                    await Promise.resolve(host.close()).catch(() => {});
                  }
                },
                { bypass: request.refresh === true },
              );
            }
            case "oneShot": {
              return runMuseOneShot({
                sdkModule: await sdk(),
                request,
                ctx,
                startTimeoutMs,
                oneShotTimeoutMs,
                onProcessSpawn,
                onProcessExit,
              });
            }
            case "usage": {
              // Limits are the latest account-wide report (none until Muse sends one); tokens are the named session's last run.
              const session = request.sessionId === undefined ? undefined : sessionOf(request.sessionId);
              return { usage: session?.lastUsage ?? null, limits: subscription ? museLimits(subscription) : null };
            }
            case "closeSession": {
              const session = sessions.get(request.sessionId);
              if (!session) return null;
              sessions.delete(request.sessionId);
              if (session.run && !session.broken) {
                const run = session.run;
                if (!run.held && run.turnId !== undefined) await call(session, "turn/interrupt", { turnId: run.turnId }).catch(() => {});
                finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
              }
              session.closing = true;
              forget(session);
              if ((session.busy ?? 0) === 0) await Promise.resolve(session.host.close()).catch(() => {});
              return null;
            }
            default:
              throw hostError("UnsupportedRequest", `unsupported request ${request.type}`, "unsupported");
          }
        },
        async close() {
          for (const session of sessions.values()) {
            session.closing = true;
            clearTimeout(session.run?.grace);
            await Promise.resolve(session.host.close()).catch(() => {});
          }
          sessions.clear();
          modelsCache.clear();
        },
      };
    },
  };
}
