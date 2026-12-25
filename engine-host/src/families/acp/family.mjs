// ACP family assembly: session/run state lifecycle and family dispatch.

import { serializeError } from "../../frame.mjs";
import { acpAgentHooks } from "../acpAgents.mjs";
import {
  ACP_PROTOCOL_VERSION,
  START_TIMEOUT_MS,
  REQUEST_TIMEOUT_MS,
  CANCEL_GRACE_MS,
  STEER_CANCEL_TIMEOUT_MS,
  isRecord,
  hostError,
  spawnAcpAgent,
  acpStderrExcerpt,
  acpError,
  retryFor,
  acpUsage,
  extractRefusalDetail,
} from "./process.mjs";
import { isKiro } from "./protocol.mjs";
import { createSessionConfigOps } from "./sessionConfig.mjs";
import { createEventHandlers, resolveCommandsWaiters } from "./events.mjs";
import { createRequestHandlers } from "./handlers.mjs";
import {
  disposeSessionRegistry,
  initSessionRegistry,
  respondRegistryAsk,
  stopSessionRegistryCalls,
} from "../acpRegistry/dispatch.mjs";

export function acpFamily({
  spawn = spawnAcpAgent,
  startTimeoutMs = START_TIMEOUT_MS,
  requestTimeoutMs = REQUEST_TIMEOUT_MS,
  cancelGraceMs = CANCEL_GRACE_MS,
  steerCancelTimeoutMs = STEER_CANCEL_TIMEOUT_MS,
  kiroCancelHoldMs = undefined,
  platform = process.platform,
} = {}) {
  return {
    name: "acp",
    sdk: { name: "agent-client-protocol", version: String(ACP_PROTOCOL_VERSION) },
    capabilities: ["steer", "models", "listSessions"],
    create(ctx) {
      const sessions = new Map();
      const pending = new Map(); // host requestId -> {session, kind, jsonrpcId, run, form, generation}
      let counter = 0;

      const nextRequestId = (prefix) => `${prefix}-${++counter}`;

      const emit = (run, frame) => {
        if (!run) return ctx.send(frame);
        if (run.done) return; // after runDone the host sends nothing more for that sendId
        if (!run.open) run.buffer.push(frame);
        else ctx.send(frame);
      };
      const forSession = (session, frame) => {
        const run = session.run;
        if (run && !run.done) emit(run, frame);
        else ctx.send(frame);
      };
      const sendIdOf = (session) => (session.run && !session.run.done ? { sendId: session.run.sendId } : {});
      const sessionOf = (id) => {
        const session = sessions.get(id);
        if (!session) throw hostError("UnknownSession", "unknown session", "invalid_request");
        return session;
      };
      const runOf = (sendId) => {
        for (const session of sessions.values()) if (session.run?.sendId === sendId && !session.run.done) return session;
        return undefined;
      };

      const answerAsk = (entry, result) => {
        pending.delete(entry.requestId);
        try {
          entry.session.connection.respond(entry.jsonrpcId, result);
        } catch (cause) {
          ctx.log({ type: "respondFailed", requestId: entry.requestId, message: String(cause?.message ?? cause) });
        }
      };

      const refuseAsks = (session, run) => {
        for (const entry of [...pending.values()]) {
          if (entry.session !== session) continue;
          if (run !== undefined && entry.run !== run) continue;
          const isElicitation = entry.kind === "question" || entry.kind === "elicitationUrl";
          answerAsk(entry, entry.cancelResult ?? (isElicitation ? { action: "cancel" } : { outcome: { outcome: "cancelled" } }));
        }
      };

      const finish = (session, run, frame) => {
        if (!run || run.done) return;
        run.done = true;
        refuseAsks(session, run);
        if (session.run === run) session.run = null;
        if (!run.open) {
          run.buffer.push({ type: "runDone", sendId: run.sendId, ...frame });
        } else {
          ctx.send({ type: "runDone", sendId: run.sendId, ...frame });
        }
        run.settledResolve?.();
      };

      const failureFrame = (error, { broken = false } = {}) => {
        const cause = serializeError(error);
        return {
          ok: false,
          result: {
            reason: "failed",
            threadDisposition: broken ? "broken" : "reusable",
            ...(retryFor(error) ? { retry: retryFor(error) } : {}),
          },
          error: { method: "send", cause: { ...cause, ...(typeof error.code === "number" ? { code: error.code } : {}), ...(typeof error.status === "number" ? { status: error.status } : {}) } },
        };
      };

      /**
       * Kiro answers a prompt error with -32000 (normally ACP's auth-required code), e.g. "The
       * model 'x' is not available". A prompt failure is the engine's, not a sign-in: keep the
       * message Kiro meant for the person and do not send the core to the sign-in path.
       */
      const promptError = (session, cause) => {
        const error = acpError(cause, "engine");
        return isKiro(session) && error.kind === "auth"
          ? hostError("KiroPromptError", error.message, "engine")
          : error;
      };

      const settleRun = (session, run, result) => {
        if (run.done || session.run !== run) return;
        const usage = acpUsage(result?.usage);
        const stopReason = result?.stopReason;
        const delegated = { end_turn: { ok: true, reason: "completed" }, cancelled: { ok: true, reason: "cancelled" } }[stopReason];
        const failed = stopReason === "max_tokens" || stopReason === "max_turn_requests" ? "maxTurns" : stopReason === "refusal" ? "refused" : undefined;
        if (delegated) {
          if (run.compact && delegated.reason === "completed" && !run.sawCompactionCompleted && !run.sawCompactionFailed) {
            emit(run, {
              type: "delta",
              sendId: run.sendId,
              update: {
                sessionUpdate: "compaction_update",
                ...(run.compactId === undefined ? {} : { compactionId: run.compactId }),
                status: "completed",
                _meta: { trigger: "manual" },
              },
            });
          }
          finish(session, run, { ok: true, result: { reason: delegated.reason, threadDisposition: "reusable", ...(usage ? { usage } : {}) } });
          return;
        }
        if (stopReason === "refusal") {
          const detail = extractRefusalDetail(result) ?? run.lastErrorDetail;
          const message =
            detail !== undefined
              ? `The agent refused to continue: ${detail}`
              : "The agent refused to continue (content filter or policy refusal). Try modifying your prompt or compacting the conversation.";
          const error = hostError("AcpStopReason", message, "engine");
          finish(session, run, {
            ...failureFrame(error),
            result: { reason: "refused", threadDisposition: "reusable", ...(usage ? { usage } : {}) },
          });
          return;
        }
        if (failed) {
          const error = hostError("AcpStopReason", `The agent stopped before finishing (${stopReason}).`, "engine");
          finish(session, run, {
            ...failureFrame(error),
            result: { reason: failed, threadDisposition: "reusable", ...(usage ? { usage } : {}) },
          });
          return;
        }
        if (stopReason === "error") {
          const error = promptError(session, {
            name: "AcpPromptError",
            message: typeof result?.error?.message === "string" ? result.error.message : "The agent ended the turn with an error.",
            ...(isRecord(result?.error?.data) ? { data: result.error.data } : {}),
          });
          finish(session, run, { ...failureFrame(error), result: { reason: "failed", threadDisposition: "reusable", ...(usage ? { usage } : {}) } });
          return;
        }
        const error = hostError("AcpStopReason", `The agent ended the turn without a stop reason${stopReason ? ` (${stopReason})` : ""}.`, "engine");
        finish(session, run, { ...failureFrame(error), result: { reason: "failed", threadDisposition: "reusable", ...(usage ? { usage } : {}) } });
      };

      const failRun = (session, run, cause) => {
        if (run.done || session.run !== run) return;
        let error = promptError(session, cause);
        // The prompt's pending request fails with the transport error first; add the sanitized
        // stderr excerpt here, where the run ends, so it is in the run's error and nowhere else.
        if (error.name === "AcpExited" && session.stderrTail.trim() !== "") {
          const excerpt = acpStderrExcerpt(session.stderrTail);
          if (excerpt !== "") error = hostError("AcpExited", `${error.message} ${excerpt}`, "engine");
        }
        const broken = error.kind === "session_lost" || session.broken || session.processGone;
        if (error.kind === "session_lost" || session.processGone) {
          session.broken = true;
          resolveCommandsWaiters(session);
        }
        finish(session, run, failureFrame(error, { broken }));
      };

      const trackPrompt = (session, run, promise, generation) => {
        promise.then(
          (result) => {
            if (run.generation !== generation) return;
            run.promptSettled = true;
            settleRun(session, run, result);
          },
          (cause) => {
            if (run.generation !== generation) return;
            run.promptSettled = true;
            failRun(session, run, cause);
          },
        );
      };

      const makeSessionState = (id, request, agent, spawnConfig) => {
        const session = {
          id,
          cwd: spawnConfig.cwd,
          options: request.options ?? {},
          confinement: request.confinement,
          agent,
          hooks: acpAgentHooks(agent.id),
          spawn: spawnConfig,
          child: undefined,
          connection: undefined,
          engineSessionId: undefined,
          init: undefined,
          caps: {},
          generation: 1,
          modelState: null,
          configOptions: [],
          configWaiters: new Map(),
          availableCommands: null,
          commandsWaiters: new Set(),
          autopilotWrite: false,
          modelEfforts: new Map(),
          models: { models: [] },
          modes: undefined,
          logicalMode: undefined,
          permissionModes: undefined,
          inFlightRuntimeRequests: 0,
          run: null,
          tools: new Map(),
          stderrTail: "",
          closing: false,
          broken: false,
          processGone: false,
        };
        initSessionRegistry(session);
        return session;
      };

      const beginRun = (session, request) => {
        const run = {
          sendId: request.id,
          open: false,
          buffer: [],
          done: false,
          generation: 0,
          prompt: undefined,
          promptSettled: false,
          steering: false,
          hasAssistantReply: false,
          pendingSteers: [],
          completedPreSteerReply: false,
          steerBoundary: session.hooks.createPromptSteerBoundary?.(),
          lastErrorDetail: undefined,
          compact: false,
          compactId: undefined,
          sawCompactionCompleted: false,
          sawCompactionFailed: false,
          promptStarted: false,
          promptStartedResolve: undefined,
          promptStartedPromise: undefined,
          settledResolve: undefined,
          settled: undefined,
        };
        run.promptStartedPromise = new Promise((resolve) => (run.promptStartedResolve = resolve));
        run.settled = new Promise((resolve) => (run.settledResolve = resolve));
        session.run = run;
        return run;
      };

      const openRun = (run) => {
        setImmediate(() => {
          run.open = true;
          for (const frame of run.buffer.splice(0)) ctx.send(frame);
        });
      };

      const acceptedRun = (session, request) => ({
        runId: `run-${request.id}`,
        engineSessionId: session.engineSessionId,
        ...(request.messageId === undefined ? {} : { messageId: request.messageId }),
      });

      let events;
      const sessionConfig = createSessionConfigOps({
        ctx,
        spawn,
        startTimeoutMs,
        requestTimeoutMs,
        platform,
        onAgentRequest: (session, message) => events.onAgentRequest(session, message),
        onAgentNotification: (session, method, params) => events.onAgentNotification(session, method, params),
        finish,
        failRun,
      });

      events = createEventHandlers({
        ctx,
        pending,
        nextRequestId,
        emit,
        forSession,
        sendIdOf,
        refreshConfig: sessionConfig.refreshConfig,
        enforceKiroAutopilot: sessionConfig.enforceKiroAutopilot,
      });

      const handlers = createRequestHandlers({
        ctx,
        sessions,
        pending,
        requestTimeoutMs,
        cancelGraceMs,
        steerCancelTimeoutMs,
        kiroCancelHoldMs,
        sessionOf,
        runOf,
        emit,
        answerAsk,
        refuseAsks,
        finish,
        failRun,
        trackPrompt,
        makeSessionState,
        beginRun,
        openRun,
        acceptedRun,
        validateAgent: sessionConfig.validateAgent,
        spawnSession: sessionConfig.spawnSession,
        startSession: sessionConfig.startSession,
        openSessionSetup: sessionConfig.openSessionSetup,
        applySelection: sessionConfig.applySelection,
        enforceKiroAutopilot: sessionConfig.enforceKiroAutopilot,
      });

      return {
        async handle(request) {
          switch (request.type) {
            case "open":
              return handlers.open(request);
            case "send":
              return handlers.send(request);
            case "steer":
              return handlers.steer(request);
            case "cancel": {
              const target = runOf(request.sendId);
              if (target) stopSessionRegistryCalls(target);
              return handlers.cancel(request);
            }
            case "respond": {
              const entry = pending.get(request.requestId);
              if (entry && respondRegistryAsk(entry, request.decision, answerAsk)) return null;
              return handlers.respond(request);
            }
            case "closeSession": {
              const session = sessions.get(request.sessionId);
              const res = await handlers.closeSession(request);
              if (session) await disposeSessionRegistry(session);
              return res;
            }
            case "models":
              return handlers.models(request);
            case "listSessions":
              return handlers.listSessions(request);
            default:
              throw hostError("UnsupportedRequest", `unsupported request ${request.type}`, "unsupported");
          }
        },
        async close() {
          for (const session of sessions.values()) {
            session.closing = true;
            resolveCommandsWaiters(session);
            session.connection?.failAll(hostError("AcpClosed", "The host is closing.", "engine"));
            if (session.run && !session.run.done) {
              const run = session.run;
              refuseAsks(session, run);
              finish(session, run, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
            }
            refuseAsks(session);
            await disposeSessionRegistry(session);
            await Promise.resolve(session.child?.close()).catch(() => {});
          }
          sessions.clear();
          handlers.clearCaches?.();
        },
      };
    },
  };
}
