import { realpath } from "node:fs/promises";
import { parseCompactCommand, resolveWindowsLaunch as museLaunch, withTimeout } from "../shared.mjs";
import {
  ASK_MODE,
  ASK_PROFILE,
  CANCEL_GRACE_MS,
  REQUEST_TIMEOUT_MS,
  SDK_VERSION,
  START_TIMEOUT_MS,
  WAKE_GRACE_MS,
  hostError,
  museError,
  museLimits,
  museModels,
  notFound,
  owned,
  programMissing,
  verbatimPath,
} from "./helpers.mjs";
import { createMuseEvents } from "./events.mjs";

export function museFamily({ loadSdk, startTimeoutMs = START_TIMEOUT_MS, requestTimeoutMs = REQUEST_TIMEOUT_MS, wakeGraceMs = WAKE_GRACE_MS }) {
  return {
    name: "muse",
    sdk: { name: "@muse-code/sdk", version: SDK_VERSION },
    capabilities: ["steer", "models", "usage"],
    create(ctx) {
      const sessions = new Map(); // host sessionId -> session
      const pending = new Map(); // requestId -> {session, kind, native}
      let subscription; // latest account-wide `usage/changed`, shared by every session's process
      let sdkPromise;
      const sdk = () => (sdkPromise ??= loadSdk());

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

      const startProcess = async (request, spawn) => {
        const { cwd, options = {}, confinement } = request;
        const prefix = confinement?.argvPrefix;
        if (prefix !== undefined && !(Array.isArray(prefix) && prefix.length > 0 && prefix.every((p) => typeof p === "string" && p.length > 0))) {
          throw hostError("InvalidConfinement", "confinement.argvPrefix must be a list of non-empty strings.", "invalid_request");
        }
        const fromCore = confinement?.env !== undefined;
        const env = {};
        for (const [k, v] of Object.entries(fromCore ? confinement.env : process.env)) {
          if (typeof v !== "string") continue;
          if (!fromCore && k.toUpperCase() === "META_API_KEY") continue; // the core, not this host, supplies credentials
          env[k] = v;
        }
        if (env.MUSE_NO_AUTO_UPDATE === undefined) {
          env.MUSE_NO_AUTO_UPDATE = "1";
          ctx.log({ type: "envAdded", keys: ["MUSE_NO_AUTO_UPDATE"] });
        }
        const serve = ["serve", "--trust-workspace", ...(options.disableSandbox === true ? ["--disable-sandbox"] : [])];
        // Under a confinement prefix the prefix is the program; the Windows launcher applies to a bare muse.
        const launch = prefix === undefined ? museLaunch(options.musePath ?? "muse", env) : { command: options.musePath ?? "muse", args: [] };
        const [command, ...args] = [...(prefix ?? []), launch.command, ...launch.args, ...serve];
        const handshake = spawn({
          command,
          args,
          cwd: confinement?.cwd ?? cwd,
          env,
          shutdownTimeoutMs: 10_000,
          onStderr: (chunk) => process.stderr.write(chunk),
        });
        try {
          const host = await withTimeout(
            handshake.initialize({ clientInfo: { name: "orbyn", title: "Orbyn", version: "1" }, capabilities: { requestedCapabilities: [] } }),
            startTimeoutMs,
            () => hostError("MuseNotReady", "Timed out waiting for Muse Code to start.", "network"),
          );
          if (host.initializeResult?.schema?.version !== 1) throw hostError("MuseProtocol", "Muse Code speaks a protocol this app does not know. Update Muse Code.", "engine");
          return host;
        } catch (cause) {
          await Promise.resolve(handshake.close()).catch(() => {});
          const explicit = options.musePath !== undefined;
          const binary = options.musePath ?? "muse";
          const spawnGone = cause?.failure?.kind === "spawnFailed" && cause.failure.error?.code === "ENOENT";
          if (!owned.has(cause) && prefix === undefined && (spawnGone || cause?.code === "EPIPE") && (spawnGone || (await programMissing(binary, env)))) {
            throw notFound(binary, explicit);
          }
          throw museError(cause);
        }
      };

      return {
        async handle(request) {
          switch (request.type) {
            case "open": {
              const { sessionId, cwd, options = {}, operation } = request;
              if (sessions.has(sessionId)) throw hostError("SessionOpen", "this session is already open", "invalid_request");
              if (operation === "fork") throw hostError("UnsupportedFork", "Muse Code cannot fork a session yet.", "unsupported");
              if (options.serverUrl !== undefined) throw hostError("UnsupportedServer", "Attaching to a running Muse server is not supported.", "unsupported");
              if (operation === "resume" && typeof request.engineSessionId !== "string") throw hostError("InvalidOpen", "resume needs engineSessionId.", "invalid_request");
              const { spawnMspConnection } = await sdk();
              const host = await startProcess(request, spawnMspConnection);
              const session = { id: sessionId, cwd, options, host, engineSessionId: undefined, run: null, workflows: new Map(), closing: false, broken: false };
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
                if (operation === "resume") {
                  session.engineSessionId = request.engineSessionId;
                  const result = await call(session, "session/resume", { excludeItems: true, permissionProfile: ASK_PROFILE });
                  if (result.session?.sessionId !== session.engineSessionId) throw hostError("MuseSession", "Muse returned a different session.", "engine");
                  await call(session, "session/setApprovalMode", { mode: ASK_MODE });
                } else {
                  session.engineSessionId = host.connection.mintCommandId();
                  const result = await call(session, "session/start", {
                    workspaceRoot,
                    ...(options.model ? { modelId: options.model } : {}),
                    providerId: "meta",
                    approvalMode: ASK_MODE,
                    permissionProfile: ASK_PROFILE,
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
              if (Array.isArray(message?.attachments) && message.attachments.length > 0) {
                if (compact) throw hostError("InvalidAttachment", "/compact takes no attachments.", "invalid_request");
                throw hostError("UnsupportedAttachment", "Attachments are not supported for Muse yet.", "unsupported");
              }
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
                accepted = await call(session, "turn/start", { input: [{ type: "text", text }], workspaceRoots: [process.platform === "win32" ? verbatimPath(session.root) : session.root], ifBusy: "queue", ...(effort ? { reasoningEffort: effort } : {}) }, { maxAttempts: 3 });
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
              // A throwaway `muse serve` with no session: it lists the catalog and is closed.
              const { spawnMspConnection } = await sdk();
              const host = await startProcess({ cwd: request.cwd ?? process.cwd(), options: { musePath: request.musePath }, confinement: request.confinement }, spawnMspConnection);
              try {
                const catalog = await withTimeout(host.connection.request("model/list", {}), requestTimeoutMs, () => hostError("MuseTimeout", "Muse model/list timed out; its process was stopped.", "network"));
                return museModels(catalog);
              } catch (cause) {
                throw museError(cause);
              } finally {
                await Promise.resolve(host.close()).catch(() => {});
              }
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
              await Promise.resolve(session.host.close()).catch(() => {});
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
        },
      };
    },
  };
}
