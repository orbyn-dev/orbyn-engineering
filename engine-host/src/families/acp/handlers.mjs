// Request handlers for the ACP family: open, send, steer, cancel, respond, closeSession, models, listSessions.

import { KIRO_COMPACT_METHOD, KIRO_STEER_METHOD } from "../acpAgents.mjs";
import { createTtlCache, digestValue, parseCompactCommand } from "../shared.mjs";
import { CLOSE_REQUEST_TIMEOUT_MS, isRecord, text, hostError, acpError } from "./process.mjs";
import { acpModelCatalog, normalizeConfigOptions } from "./catalog.mjs";
import { formAnswers } from "./forms.mjs";
import { withInitializeMetadata, mergeSessionMeta, isKiro, isFx, kiroAdvertises } from "./protocol.mjs";
import { resolveCommandsWaiters, waitForAvailableCommands, messageText, attachmentList, promptBlocks } from "./events.mjs";

export function createRequestHandlers({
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
  validateAgent,
  spawnSession,
  startSession,
  openSessionSetup,
  applySelection,
  enforceKiroAutopilot,
}) {
  const modelsCache = createTtlCache({ ttlMs: 45_000, maxEntries: 32 });
  const open = async (request) => {
    if (sessions.has(request.sessionId)) throw hostError("SessionOpen", "this session is already open", "invalid_request");
    const operation = request.operation;
    if (operation !== "create" && operation !== "resume" && operation !== "fork") {
      throw hostError("InvalidOpen", "open.operation must be create, resume or fork.", "invalid_request");
    }
    const agent = validateAgent(request.options?.agent);
    if (operation !== "create" && (typeof request.engineSessionId !== "string" || request.engineSessionId.length === 0)) {
      throw hostError("InvalidOpen", `${operation} needs engineSessionId.`, "invalid_request");
    }
    const spawn = spawnSession(request, agent);
    const session = makeSessionState(request.sessionId, request, agent, spawn);
    try {
      await startSession(request, session);
      if (operation === "resume" && session.caps?.loadSession !== true && !isRecord(session.caps?.sessionCapabilities?.resume)) {
        throw hostError("AcpResume", "The agent cannot load or resume a saved session.", "unsupported");
      }
      if (operation === "fork" && session.caps?.sessionCapabilities?.fork == null) {
        throw hostError("AcpFork", "The agent cannot fork a session.", "unsupported");
      }
      await openSessionSetup(session, request, operation);
      await applySelection(
        session,
        { model: request.options?.model, effort: request.options?.effort, mode: request.options?.mode },
        { applyDefaultEffort: true },
      );
      await enforceKiroAutopilot(session);
    } catch (cause) {
      session.closing = true;
      resolveCommandsWaiters(session);
      session.connection?.failAll(acpError(cause));
      await Promise.resolve(session.child?.close()).catch(() => {});
      throw acpError(cause);
    }
    sessions.set(session.id, session);
    return {
      engineSessionId: session.engineSessionId,
      ...(session.permissionModes === undefined ? {} : { permissionModes: session.permissionModes }),
    };
  };

  /**
   * Kiro's `/compact` is its `_kiro/session/compact` extension, not a prompt: T3 answers a
   * `/compact` turn from that request (packages/provider-kiro/src/server/adapter.ts). It runs
   * as one completed run with no prompt and is used only when Kiro advertised the method;
   * otherwise `/compact` travels as an ordinary message.
   */
  const sendKiroCompact = async (session, request) => {
    const run = beginRun(session, request);
    run.compact = true;
    run.compactId = `compact-${request.id}`;
    let promise;
    try {
      promise = session.connection.request(KIRO_COMPACT_METHOD, { sessionId: session.engineSessionId }, { timeoutMs: 0 });
    } catch (cause) {
      if (session.run === run) session.run = null;
      throw acpError(cause);
    }
    run.prompt = promise;
    promise.then(
      (result) => {
        if (run.done) return;
        if (result?.success !== true) {
          failRun(session, run, hostError("KiroCompact", "Kiro could not compact the conversation.", "engine"));
          return;
        }
        if (!run.sawCompactionCompleted && !run.sawCompactionFailed) {
          emit(run, {
            type: "delta",
            sendId: run.sendId,
            update: {
              sessionUpdate: "compaction_update",
              compactionId: run.compactId,
              status: "completed",
              _meta: { trigger: "manual" },
            },
          });
        }
        finish(session, run, { ok: true, result: { reason: "completed", threadDisposition: "reusable" } });
      },
      (cause) => failRun(session, run, cause),
    );
    openRun(run);
    emit(run, {
      type: "delta",
      sendId: run.sendId,
      update: {
        sessionUpdate: "compaction_update",
        compactionId: run.compactId,
        status: "in_progress",
        _meta: { trigger: "manual" },
      },
    });
    return acceptedRun(session, request);
  };

  const startPromptRun = (session, request, blocks, { compact = false } = {}) => {
    const run = beginRun(session, request);
    run.compact = compact;
    let promise;
    try {
      run.generation += 1;
      const generation = run.generation;
      promise = session.connection.request("session/prompt", { sessionId: session.engineSessionId, prompt: blocks }, { timeoutMs: 0 });
      run.prompt = promise;
      trackPrompt(session, run, promise, generation);
    } catch (cause) {
      if (session.run === run) session.run = null;
      throw acpError(cause);
    }
    openRun(run);
    return acceptedRun(session, request);
  };

  const send = async (request) => {
    const session = sessionOf(request.sessionId);
    if (session.broken || session.processGone) throw hostError("AcpSessionLost", "The agent lost this conversation.", "session_lost");
    if (session.run) throw hostError("RunInProgress", "a run is already open on this session", "invalid_request");
    const textValue = messageText(request.message);
    const compact = parseCompactCommand(textValue);
    if (compact !== null) {
      if (attachmentList(request.message).length > 0) {
        throw hostError("InvalidAttachment", "/compact takes no attachments.", "invalid_request");
      }
      if (isFx(session)) {
        throw hostError("UnsupportedCompact", "Fx does not support /compact. Start a new thread to continue with a fresh context.", "unsupported");
      }
      if (isKiro(session)) {
        if (!kiroAdvertises(session, KIRO_COMPACT_METHOD)) {
          throw hostError("UnsupportedCompact", "This version of Kiro does not support /compact. Start a new thread to continue with a fresh context.", "unsupported");
        }
        await enforceKiroAutopilot(session);
        return sendKiroCompact(session, request);
      }
      if (session.availableCommands === null) {
        await waitForAvailableCommands(session, session.options.commandsWaitMs ?? 2000);
        if (session.closing || session.broken || session.processGone) {
          throw hostError("AcpSessionLost", "The agent lost this conversation.", "session_lost");
        }
        if (session.run) throw hostError("RunInProgress", "a run is already open on this session", "invalid_request");
      }
      if (!session.availableCommands?.has("compact")) {
        throw hostError("UnsupportedCompact", "This provider does not support /compact. Start a new thread to continue with a fresh context.", "unsupported");
      }
      await applySelection(session, request.options ?? {});
      const blocks = await promptBlocks(session, textValue, undefined);
      return startPromptRun(session, request, blocks, { compact: true });
    }
    await applySelection(session, request.options ?? {});
    await enforceKiroAutopilot(session);
    const blocks = await promptBlocks(session, textValue, request.message);
    return startPromptRun(session, request, blocks);
  };

  const steer = async (request) => {
    const session = runOf(request.sendId);
    if (!session || session.broken || session.processGone || session.closing || session.run?.done) {
      return { outcome: "rejected", messageId: request.messageId };
    }
    if (typeof request.text !== "string") throw hostError("InvalidMessage", "steer.text must be text.", "invalid_request");
    const run = session.run;
    if (run.compact === true || run.steering) return { outcome: "rejected", messageId: request.messageId };
    if (isKiro(session)) {
      // Kiro's native steer queues the message for the running turn; it waits for the tool
      // in flight and never cancels it (T3's KiroSteering). The prompt's own reply ends the run.
      try {
        const result = await session.connection.request(
          KIRO_STEER_METHOD,
          { sessionId: session.engineSessionId, message: request.text },
          { timeoutMs: requestTimeoutMs },
        );
        if (result?.queued !== true) {
          ctx.log({ type: "steerRejected", kind: "engine" });
          return { outcome: "rejected", messageId: request.messageId };
        }
        return { outcome: "queued", messageId: request.messageId };
      } catch (cause) {
        ctx.log({ type: "steerRejected", kind: acpError(cause).kind });
        return { outcome: "rejected", messageId: request.messageId };
      }
    }
    const hasPendingRequest = () => {
      if ((session.inFlightRuntimeRequests ?? 0) > 0) return true;
      for (const entry of pending.values()) {
        if (entry.session === session) return true;
      }
      return false;
    };
    const promptSteer = session.hooks.steersWithPrompt?.(session.init) === true;
    if (promptSteer && hasPendingRequest()) {
      return { outcome: "rejected", messageId: request.messageId };
    }
    let blocks;
    try {
      blocks = await promptBlocks(session, request.text, undefined);
    } catch (cause) {
      ctx.log({ type: "steerRejected", kind: acpError(cause).kind });
      return { outcome: "rejected", messageId: request.messageId };
    }
    if (run.done || session.broken || session.processGone || session.closing || session.run !== run || run.steering) {
      return { outcome: "rejected", messageId: request.messageId };
    }
    if (promptSteer) {
      if (hasPendingRequest()) return { outcome: "rejected", messageId: request.messageId };
      run.steering = true;
      try {
        const decision = run.steerBoundary?.onSteerQueued({
          previousPromptSettled: run.promptSettled === true,
          hasPendingSteers: (run.pendingSteers?.length ?? 0) > 0,
          hasAssistantReply: run.hasAssistantReply === true,
        });
        if (decision === "defer") (run.pendingSteers ??= []).push(request.messageId);
        else if (decision === "finalize_prior_reply") {
          run.hasAssistantReply = false;
          run.completedPreSteerReply = false;
        }
        run.generation += 1;
        const generation = run.generation;
        run.promptSettled = false;
        run.lastErrorDetail = undefined;
        const payload = session.hooks.steerPromptMeta !== undefined
          ? { sessionId: session.engineSessionId, prompt: blocks, _meta: session.hooks.steerPromptMeta }
          : { sessionId: session.engineSessionId, prompt: blocks };
        const steerPromise = session.connection
          .request("session/prompt", payload, { timeoutMs: 0 })
          .catch((cause) => {
            if (
              session.hooks.steerPromptMeta !== undefined &&
              cause?.code === -32600 &&
              !run.done &&
              !session.closing &&
              !session.broken &&
              !session.processGone &&
              session.run === run &&
              run.generation === generation
            ) {
              const fallback = session.connection.request(
                "session/prompt",
                { sessionId: session.engineSessionId, prompt: blocks },
                { timeoutMs: 0 },
              );
              run.prompt = fallback;
              return fallback;
            }
            throw cause;
          });
        run.prompt = steerPromise;
        trackPrompt(session, run, steerPromise, generation);
        return { outcome: "accepted", messageId: request.messageId };
      } catch (cause) {
        ctx.log({ type: "steerRejected", kind: acpError(cause).kind });
        failRun(session, run, cause);
        return { outcome: "rejected", messageId: request.messageId };
      } finally {
        run.steering = false;
      }
    }
    run.steering = true;
    try {
      refuseAsks(session, run);
      const previousPrompt = run.prompt;
      const previousGeneration = run.generation;
      run.generation += 1;
      const generation = run.generation;
      try {
        session.connection.notify("session/cancel", { sessionId: session.engineSessionId });
      } catch (cause) {
        run.generation = previousGeneration;
        ctx.log({ type: "steerCancelFailed", kind: acpError(cause).kind });
        return { outcome: "rejected", messageId: request.messageId };
      }
      if (previousPrompt !== undefined) {
        let timer;
        const settled = await Promise.race([
          previousPrompt.then(
            () => true,
            () => true,
          ),
          new Promise((resolve) => {
            timer = setTimeout(() => resolve(false), steerCancelTimeoutMs);
            timer.unref?.();
          }),
        ]);
        if (timer !== undefined) clearTimeout(timer);
        if (!settled) {
          // The previous prompt is still active; sending a replacement now would trigger
          // overlapping-prompt errors. Restore its generation so the run still settles cleanly
          // when the old prompt completes, and reject so the core requeues the user's message.
          run.generation = previousGeneration;
          ctx.log({ type: "steerCancelTimeout" });
          return { outcome: "rejected", messageId: request.messageId };
        }
      }
      if (run.done || session.broken || session.processGone || session.closing || session.run !== run) {
        ctx.log({ type: "steerRejected", kind: "cancelled" });
        return { outcome: "rejected", messageId: request.messageId };
      }
      try {
        run.lastErrorDetail = undefined;
        const promise = session.connection.request("session/prompt", { sessionId: session.engineSessionId, prompt: blocks }, { timeoutMs: 0 });
        run.prompt = promise;
        trackPrompt(session, run, promise, generation);
        return { outcome: "accepted", messageId: request.messageId };
      } catch (cause) {
        ctx.log({ type: "steerRejected", kind: acpError(cause).kind });
        failRun(session, run, cause);
        return { outcome: "rejected", messageId: request.messageId };
      }
    } finally {
      run.steering = false;
    }
  };

  const cancel = async (request) => {
    const session = runOf(request.sendId);
    if (!session) return { cancelled: false };
    const run = session.run;
    if (!run || run.done) return { cancelled: false };
    refuseAsks(session, run);
    if (session.hooks.waitForPromptActivity !== undefined) {
      const holdMs = kiroCancelHoldMs ?? session.hooks.cancelHoldMs;
      await session.hooks.waitForPromptActivity(run, holdMs);
      if (run.done || session.run !== run) return { cancelled: true };
    }
    try {
      session.connection.notify("session/cancel", { sessionId: session.engineSessionId });
    } catch (cause) {
      ctx.log({ type: "cancelFailed", kind: acpError(cause).kind });
    }
    await Promise.race([run.settled, new Promise((resolve) => setTimeout(resolve, cancelGraceMs).unref?.())]);
    finish(session, run, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
    return { cancelled: true };
  };

  const respond = async (request) => {
    const entry = pending.get(request.requestId);
    if (!entry) {
      ctx.log({ type: "lateRespond", requestId: request.requestId });
      return null;
    }
    const decision = isRecord(request.decision) ? request.decision : {};
    if (entry.kind === "permission") {
      const options = Array.isArray(entry.params.options) ? entry.params.options : [];
      const selected = entry.session.hooks.selectPermissionOption
        ? entry.session.hooks.selectPermissionOption(options, decision.behavior)
        : (() => {
            const allow = options.find((option) => option?.kind === "allow_once");
            const reject = options.find((option) => option?.kind === "reject_once");
            return decision.behavior === "allow" && allow ? allow : reject;
          })();
      answerAsk(entry, selected === undefined ? { outcome: { outcome: "cancelled" } } : { outcome: { outcome: "selected", optionId: selected.optionId } });
      return null;
    }
    if (decision.behavior === "deny" || !isRecord(decision.answers)) {
      answerAsk(entry, entry.cancelResult ?? { action: "cancel" });
      return null;
    }
    const answers = formAnswers(entry.form, decision);
    let result;
    try {
      result = entry.form.respond(answers);
    } catch (cause) {
      throw acpError(cause, "invalid_request");
    }
    answerAsk(entry, result);
    return null;
  };

  const closeSession = async (request) => {
    const session = sessions.get(request.sessionId);
    if (!session) return null;
    session.closing = true;
    resolveCommandsWaiters(session);
    const run = session.run;
    if (run) {
      refuseAsks(session, run);
      try {
        session.connection.notify("session/cancel", { sessionId: session.engineSessionId });
      } catch {
        // ignore
      }
      await Promise.race([run.settled, new Promise((resolve) => setTimeout(resolve, cancelGraceMs).unref?.())]);
      finish(session, run, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
    }
    refuseAsks(session);
    if (session.engineSessionId !== undefined && session.caps?.sessionCapabilities?.close != null) {
      await session.connection.request("session/close", { sessionId: session.engineSessionId }, { timeoutMs: CLOSE_REQUEST_TIMEOUT_MS }).catch(() => {});
    }
    sessions.delete(request.sessionId);
    session.connection.failAll(hostError("AcpClosed", "The session is closed.", "engine"));
    await Promise.resolve(session.child?.close()).catch(() => {});
    return null;
  };

  const teardownThrowaway = async (session) => {
    session.closing = true;
    if (session.engineSessionId !== undefined && session.caps?.sessionCapabilities?.close != null) {
      await session.connection?.request("session/close", { sessionId: session.engineSessionId }, { timeoutMs: CLOSE_REQUEST_TIMEOUT_MS }).catch(() => {});
    }
    session.connection?.failAll(hostError("AcpClosed", "The session is closed.", "engine"));
    await Promise.resolve(session.child?.close()).catch(() => {});
  };

  const models = async (request) => {
    if (request.sessionId !== undefined) {
      const session = sessionOf(request.sessionId);
      return withInitializeMetadata(session.models, session.init);
    }
    if (request.agent === undefined) throw hostError("InvalidModels", "models needs an agent or an open session.", "invalid_request");
    const agent = validateAgent(request.agent);
    return await modelsCache.get(
      digestValue({ agent, cwd: request.cwd ?? null, confinement: request.confinement ?? null, options: request.options ?? null }),
      async () => {
        const spawn = spawnSession({ cwd: request.cwd ?? process.cwd(), options: {}, confinement: request.confinement }, agent);
        const session = makeSessionState(`models-${request.id}`, {}, agent, spawn);
        try {
          await startSession(request, session);
          const hookMeta = typeof session.hooks.sessionMetaFor === "function"
            ? session.hooks.sessionMetaFor(session.init, request.options, [])
            : session.hooks.sessionMeta;
          const sessionNewMeta = mergeSessionMeta(request.options?._meta, hookMeta);
          const result = await session.connection.request(
            "session/new",
            { cwd: session.spawn.cwd, mcpServers: [], ...(sessionNewMeta === undefined ? {} : { _meta: sessionNewMeta }) },
            { timeoutMs: requestTimeoutMs },
          );
          session.engineSessionId = text(result?.sessionId);
          const configOptions = normalizeConfigOptions(result?.configOptions) ?? [];
          return withInitializeMetadata(acpModelCatalog({ configOptions, models: result?.models, modes: result?.modes }, agent.id), session.init);
        } catch (cause) {
          throw acpError(cause);
        } finally {
          await teardownThrowaway(session);
        }
      },
      { bypass: request.refresh === true },
    );
  };

  const listSessionsFor = async (session, request) => {
    if (!isRecord(session.caps?.sessionCapabilities?.list)) {
      throw hostError("AcpSessionList", "The agent cannot list saved sessions.", "unsupported");
    }
    const result = await session.connection.request(
      "session/list",
      {
        cwd: request.cwd ?? session.spawn.cwd,
        ...(typeof request.cursor === "string" && request.cursor.length > 0 ? { cursor: request.cursor } : {}),
      },
      { timeoutMs: requestTimeoutMs },
    );
    return {
      sessions: Array.isArray(result?.sessions) ? result.sessions : [],
      ...(typeof result?.nextCursor === "string" ? { nextCursor: result.nextCursor } : {}),
    };
  };

  const listSessions = async (request) => {
    if (request.sessionId !== undefined) {
      return listSessionsFor(sessionOf(request.sessionId), request);
    }
    if (request.agent === undefined) {
      throw hostError("InvalidListSessions", "listSessions needs an agent or an open session.", "invalid_request");
    }
    const agent = validateAgent(request.agent);
    const spawn = spawnSession({ cwd: request.cwd ?? process.cwd(), options: {}, confinement: request.confinement }, agent);
    const session = makeSessionState(`listSessions-${request.id}`, {}, agent, spawn);
    try {
      await startSession(request, session);
      return await listSessionsFor(session, request);
    } catch (cause) {
      throw acpError(cause);
    } finally {
      await teardownThrowaway(session);
    }
  };

  return { open, send, steer, cancel, respond, closeSession, models, listSessions, clearCaches: () => modelsCache.clear() };
}
