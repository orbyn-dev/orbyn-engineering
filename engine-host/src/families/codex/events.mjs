import { APPROVAL_METHODS, codexTurnError, hostError, mapCodexError, retryFor } from "./errorsAndCatalog.mjs";
import { accumulateTurnUsage, beginTurnUsage, cancellationResponse, completeTurnUsage, mergeUsage } from "./client.mjs";

export function createCodexEvents({ ctx, sessions, processes, live, turnHistory, pending, wakeGraceMs, holdLimitMs, quietMs }) {
  let counter = 0;

  const emit = (run, frame) => (run?.open ? ctx.send(frame) : run?.buffer.push(frame));
  const sendIdOf = (session) => (session.run ? { sendId: session.run.sendId } : {});

  const mapThread = (proc, threadId, session) => {
    if (typeof threadId === "string" && threadId !== "") proc.threadToSession.set(threadId, session);
  };

  const sessionForThread = (proc, threadId) => {
    if (typeof threadId === "string" && proc.threadToSession.has(threadId)) return proc.threadToSession.get(threadId);
    for (const session of sessions.values()) if (session.process === proc && session.engineSessionId === threadId) return session;
    const owners = [...sessions.values()].filter((session) => session.process === proc && !session.closing);
    return owners.length === 1 ? owners[0] : undefined;
  };

  const rememberTurn = (session, turnId) => {
    if (typeof turnId !== "string" || turnId === "") return;
    if (!session.turns.includes(turnId)) session.turns.push(turnId);
    turnHistory.set(session.engineSessionId, [...session.turns]);
  };

  const background = (session, event) => {
    const frame = { type: "background", sessionId: session.id, event };
    if (session.run) emit(session.run, frame);
    else ctx.send(frame);
  };

  const agentsRunning = (session) => [...session.agents.values()].some((agent) => agent.running);

  const startAgent = (session, id, extra = {}) => {
    if (typeof id !== "string" || id === "") return;
    const known = session.agents.get(id);
    if (known?.running) return;
    session.agents.set(id, { running: true });
    background(session, { type: "started", id, kind: "agent", ...(extra.toolCallId ? { toolCallId: extra.toolCallId } : {}), ...(extra.description ? { description: extra.description } : {}) });
  };

  const endAgent = (session, id, status) => {
    const known = session.agents.get(id);
    if (!known?.running) return;
    session.agents.delete(id);
    background(session, { type: "ended", id, kind: "agent", status: status ?? "completed" });
    onAgentsSettled(session);
  };

  const stopAgents = (session, status) => {
    for (const id of [...session.agents.keys()]) {
      session.agents.delete(id);
      background(session, { type: "ended", id, kind: "agent", status });
    }
  };

  const finish = (session, run, frame) => {
    if (!run || run.done) return;
    run.done = true;
    clearTimeout(run.grace);
    clearTimeout(run.holdLimit);
    clearTimeout(run.quiet);
    if (session.run === run) session.run = null;
    if (frame.result?.usage) session.lastUsage = frame.result.usage;
    for (const [id, entry] of pending) {
      if (entry.session !== session) continue;
      pending.delete(id);
      entry.resolve(cancellationResponse(entry, "decline"));
    }
    emit(run, { type: "runDone", sendId: run.sendId, ...frame });
    run.ended?.();
  };

  const failure = (error, { usage, threadDisposition = "reusable" } = {}) => {
    const retry = retryFor(error);
    return {
      ok: false,
      result: {
        reason: error.reason ?? "failed",
        threadDisposition,
        ...(retry ? { retry } : {}),
        ...(usage ? { usage } : {}),
      },
      error: {
        method: "send",
        cause: {
          name: error.name ?? "Error",
          message: error.message ?? String(error),
          ...(error.kind ? { kind: error.kind } : {}),
          ...(typeof error.code === "number" ? { code: error.code } : {}),
        },
      },
    };
  };

  const turnResult = (session, run, turn, usage) => {
    const status = turn?.status;
    if (status === "completed") return { ok: true, result: { reason: "completed", threadDisposition: "reusable", ...(usage ? { usage } : {}) } };
    if (status === "interrupted") return { ok: true, result: { reason: "cancelled", threadDisposition: "reusable", ...(usage ? { usage } : {}) } };
    const error = codexTurnError(turn?.error);
    return failure(error, { usage, ...(error.kind === "session_lost" ? { threadDisposition: "broken" } : {}) });
  };

  const cancelledFrame = (run) => {
    const usage = run.turnId === undefined ? undefined : completeTurnUsage(run.usageState, run.turnId);
    return { ok: true, result: { reason: "cancelled", threadDisposition: "reusable", ...(usage ? { usage } : {}) } };
  };

  const onAgentsSettled = (session) => {
    const run = session.run;
    if (!run?.held || agentsRunning(session)) return;
    clearTimeout(run.grace);
    run.grace = setTimeout(() => {
      if (session.run !== run || !run.held) return;
      finish(session, run, run.heldFrame ?? { ok: true, result: { reason: "completed", threadDisposition: "reusable" } });
    }, wakeGraceMs);
  };

  const settleTurn = (session, run, turn) => {
    let usage = turn?.id === undefined ? undefined : completeTurnUsage(run.usageState, turn.id);
    if (run.heldUsage) {
      usage = mergeUsage(run.heldUsage, usage);
      run.heldUsage = undefined;
    }
    const frame = turnResult(session, run, turn, usage);
    if (agentsRunning(session) && frame.result.reason !== "cancelled") {
      if (!run.held) ctx.log({ type: "runHeld", why: "agent" });
      run.held = true;
      run.heldFrame = frame;
      run.heldUsage = usage;
      clearTimeout(run.quiet);
      run.quiet = setTimeout(() => {
        if (session.run !== run || !run.held) return;
        ctx.log({ type: "runQuiet", minutes: Math.round(quietMs / 60_000) });
        stopAgents(session, "stopped");
        finish(session, run, frame);
      }, quietMs);
      run.quiet.unref?.();
      clearTimeout(run.holdLimit);
      run.holdLimit = setTimeout(() => {
        if (session.run !== run || !run.held) return;
        ctx.log({ type: "runHoldLimit", minutes: Math.round(holdLimitMs / 60_000) });
        stopAgents(session, "stopped");
        finish(session, run, frame);
      }, holdLimitMs);
      run.holdLimit.unref?.();
      return;
    }
    finish(session, run, frame);
  };

  const emitDelta = (session, notification) => {
    const run = session.run;
    if (!run) {
      ctx.log({ type: "engineNotification", method: notification.method });
      return;
    }
    emit(run, { type: "delta", sendId: run.sendId, update: { method: notification.method, params: notification.params } });
  };

  const toolName = (method, params = {}) => {
    switch (method) {
      case "item/commandExecution/requestApproval":
        return "command";
      case "item/fileChange/requestApproval":
        return "fileChange";
      case "item/permissions/requestApproval":
        return "permissions";
      case "item/tool/requestUserInput":
        return "request_user_input";
      case "mcpServer/elicitation/request":
        return typeof params.serverName === "string" && params.serverName !== "" ? params.serverName : "mcpServer";
      case "applyPatchApproval":
        return "applyPatch";
      case "execCommandApproval":
        return "execCommand";
      default:
        return method;
    }
  };

  const publish = (session, entry) => {
    const kind = entry.question ? "question" : "permission";
    const frame = {
      type: kind,
      ...sendIdOf(session),
      requestId: entry.requestId,
      tool: toolName(entry.method, entry.params),
      input: entry.params,
      ...(entry.question ? {} : { options: entry.options }),
    };
    if (session.run) emit(session.run, frame);
    else ctx.send(frame);
  };

  const ask = (session, message, definition) => {
    const requestId = `${definition.question ? "q" : "p"}-${++counter}`;
    return new Promise((resolve) => {
      const entry = {
        session,
        method: message.method,
        params: message.params ?? {},
        engineRequestId: message.id,
        requestId,
        question: definition.question === true,
        options: definition.options ?? [],
        resolve,
      };
      pending.set(requestId, entry);
      publish(session, entry);
    });
  };

  const handleServerRequest = async (proc, message) => {
    const method = message.method;
    const params = message.params ?? {};
    const session = sessionForThread(proc, params.threadId ?? params.conversationId);
    if (!session) return cancellationResponse({ method, params, question: method === "item/tool/requestUserInput" }, "cancel");
    if (!APPROVAL_METHODS.has(method) && method !== "item/tool/requestUserInput") {
      throw hostError("UnsupportedServerRequest", `Codex sent an unsupported request: ${method}`, "unsupported");
    }
    const options =
      method === "item/commandExecution/requestApproval" && Array.isArray(params.availableDecisions) && params.availableDecisions.length > 0
        ? params.availableDecisions
        : method === "item/fileChange/requestApproval"
          ? ["accept", "decline", "cancel"]
          : method === "item/permissions/requestApproval"
            ? ["accept", "decline"]
            : method === "mcpServer/elicitation/request"
              ? ["accept", "decline", "cancel"]
              : ["accept", "decline"];
    const question = method === "item/tool/requestUserInput" || (method === "mcpServer/elicitation/request" && params.mode === "form" && params.requestedSchema?.properties);
    return ask(session, message, { question, options });
  };

  const handleRootTurnCompleted = (session, notification) => {
    const turn = notification.params?.turn;
    const run = session.run;
    if (!run || run.done) return;
    if (run.held) {
      if (turn?.id !== undefined && turn.id === run.turnId) return; // a duplicate of the turn that put the run on hold
      // The follow-up turn the agents' result starts is the prompt's answer; adopt it even when
      // its turn/started was missed.
      run.held = false;
      run.heldFrame = undefined;
      clearTimeout(run.grace);
      clearTimeout(run.quiet);
      if (turn?.id !== undefined) {
        run.turnId = turn.id;
        beginTurnUsage(run.usageState, turn.id);
        rememberTurn(session, turn.id);
        emit(run, { type: "session", sendId: run.sendId, engineSessionId: session.engineSessionId, turnId: turn.id });
      }
      settleTurn(session, run, turn);
      return;
    }
    // A completed turn with no id ends the run, whatever turn was expected.
    if (turn?.id !== undefined) {
      if (run.turnId === undefined) {
        run.turnId = turn.id;
        beginTurnUsage(run.usageState, turn.id);
        rememberTurn(session, turn.id);
      } else if (run.turnId !== turn.id) {
        return; // a leftover turn the engine started for itself: shown, never the end
      }
    }
    settleTurn(session, run, turn);
  };

  const resetQuiet = (session, run) => {
    clearTimeout(run.quiet);
    run.quiet = setTimeout(() => {
      if (session.run !== run || !run.held) return;
      ctx.log({ type: "runQuiet", minutes: Math.round(quietMs / 60_000) });
      stopAgents(session, "stopped");
      finish(session, run, run.heldFrame);
    }, quietMs);
    run.quiet.unref?.();
  };

  const lose = (session, cause) => {
    if (session.closing || session.broken) return;
    session.broken = true;
    const error = mapCodexError(cause, "session_lost");
    ctx.log({ type: "codexLost", kind: error.kind });
    if (session.run) {
      stopAgents(session, "stopped");
      finish(session, session.run, failure(error, { threadDisposition: "broken" }));
    }
    for (const [id, entry] of pending) {
      if (entry.session !== session) continue;
      pending.delete(id);
      entry.resolve(undefined);
    }
  };

  const handleNotification = (proc, notification) => {
    const { method, params = {} } = notification;
    const threadId = params.threadId ?? params.thread?.id;
    // Any notification while a run is held restarts the quiet window.
    const heldSessions = threadId === undefined
      ? [...sessions.values()].filter((candidate) => candidate.process === proc && candidate.run?.held)
      : [sessionForThread(proc, threadId)].filter((candidate) => candidate?.run?.held);
    for (const heldSession of heldSessions) resetQuiet(heldSession, heldSession.run);
    if (method === "serverRequest/resolved") {
      // Codex settled the request itself (its turn ended); the handler must not wait or reply.
      for (const [id, entry] of pending) {
        if (String(entry.engineRequestId) !== String(params.requestId)) continue;
        pending.delete(id);
        entry.resolve(undefined);
      }
    }
    if (method === "thread/started" && params.thread?.parentThreadId) {
      const parent = sessionForThread(proc, params.thread.parentThreadId);
      if (parent) {
        mapThread(proc, params.thread.id, parent);
        startAgent(parent, params.thread.id, { description: params.thread.agentRole ?? undefined });
        emitDelta(parent, notification);
      }
      return;
    }
    let session = sessionForThread(proc, threadId);
    if (!session) {
      // Account and warning notifications carry no thread: show them on every run in the process.
      const owners = [...sessions.values()].filter((candidate) => candidate.process === proc && candidate.run && !candidate.closing);
      if (owners.length > 0) {
        for (const owner of owners) emitDelta(owner, notification);
      } else {
        ctx.log({ type: "engineNotification", method });
      }
      return;
    }
    if (method === "thread/started") {
      const thread = params.thread ?? {};
      if (thread.parentThreadId) {
        const parent = sessionForThread(proc, thread.parentThreadId);
        if (parent) {
          mapThread(proc, thread.id, parent);
          startAgent(parent, thread.id, { description: thread.agentRole ?? undefined });
          session = parent;
        }
      } else if (session.engineSessionId === undefined) {
        session.engineSessionId = thread.id;
        mapThread(proc, thread.id, session);
        if (session.run) emit(session.run, { type: "session", sendId: session.run.sendId, engineSessionId: thread.id });
      } else {
        mapThread(proc, thread.id, session);
      }
    } else if (method === "thread/status/changed") {
      if (threadId !== session.engineSessionId) {
        mapThread(proc, threadId, session);
        const status = params.status?.type;
        if (status === "active") startAgent(session, threadId);
        else if (status === "idle") endAgent(session, threadId, "completed");
        else if (status === "systemError") endAgent(session, threadId, "failed");
      }
    } else if (method === "thread/closed") {
      emitDelta(session, notification);
      if (threadId === session.engineSessionId) {
        lose(session, hostError("CodexThreadClosed", "Codex closed this thread.", "session_lost"));
      } else {
        endAgent(session, threadId, "closed");
      }
      return;
    } else if (method === "turn/started") {
      const turn = params.turn ?? {};
      if (threadId === session.engineSessionId && session.run) {
        const run = session.run;
        let own = false;
        if (run.turnId === undefined) {
          run.turnId = turn.id;
          own = true;
        } else if (run.held && turn.id !== run.turnId) {
          run.held = false;
          run.heldFrame = undefined;
          clearTimeout(run.grace);
          clearTimeout(run.quiet);
          run.turnId = turn.id;
          own = true;
        } else if (run.turnId === turn.id) {
          own = true;
        }
        if (own) {
          beginTurnUsage(run.usageState, turn.id);
          rememberTurn(session, turn.id);
          emit(run, { type: "session", sendId: run.sendId, engineSessionId: session.engineSessionId, turnId: run.turnId });
        }
      }
    } else if (method === "turn/completed") {
      emitDelta(session, notification);
      if (threadId === session.engineSessionId) handleRootTurnCompleted(session, notification);
      return;
    } else if (method === "thread/tokenUsage/updated") {
      const run = session.run;
      if (run && (run.turnId === undefined || run.turnId === params.turnId || params.turnId === undefined)) {
        accumulateTurnUsage(run.usageState, params.turnId ?? run.turnId, params.tokenUsage);
      }
    } else if (method === "item/started" || method === "item/completed") {
      const item = params.item ?? {};
      if (item.type === "subAgentActivity") {
        mapThread(proc, item.agentThreadId, session);
        if (item.kind === "started") startAgent(session, item.agentThreadId, { toolCallId: item.id, description: item.agentPath });
        else endAgent(session, item.agentThreadId, item.kind === "completed" ? "completed" : "failed");
      } else if (item.type === "collabAgentToolCall") {
        for (const id of item.receiverThreadIds ?? []) mapThread(proc, id, session);
        for (const [id, agent] of Object.entries(item.agentsStates ?? {})) {
          mapThread(proc, id, session);
          const status = agent?.status ?? "";
          if (/complete|error|shutdown|failed/i.test(status)) endAgent(session, id, /error|fail/i.test(status) ? "failed" : "completed");
          else startAgent(session, id, { toolCallId: item.id });
        }
      }
    } else if (method === "error") {
      emitDelta(session, notification);
      const run = session.run;
      if (run && !params.willRetry && (run.turnId === undefined || run.turnId === params.turnId)) {
        const usage = run.turnId === undefined ? undefined : completeTurnUsage(run.usageState, run.turnId);
        const error = codexTurnError(params.error);
        finish(session, run, failure(error, { usage, ...(error.kind === "session_lost" ? { threadDisposition: "broken" } : {}) }));
      }
      return;
    }
    emitDelta(session, notification);
  };

  const handleProcessExit = (proc, exit) => {
    proc.exited = true;
    live.delete(proc);
    if (processes.get(proc.key) === proc) processes.delete(proc.key);
    if (proc.closing) return;
    for (const session of [...sessions.values()]) {
      if (session.process !== proc) continue;
      for (const [id, entry] of pending) {
        if (entry.session !== session) continue;
        pending.delete(id);
        entry.resolve(undefined);
      }
      if (session.run) {
        session.broken = true;
        stopAgents(session, "stopped");
        const error = hostError("CodexStopped", "Codex stopped. Your work in the project is kept; send your message again.", "engine");
        finish(session, session.run, failure(error, { threadDisposition: "broken" }));
      }
    }
  };

  const refusePending = (session, mode) => {
    for (const [id, entry] of pending) {
      if (entry.session !== session) continue;
      pending.delete(id);
      entry.resolve(cancellationResponse(entry, mode));
    }
  };

  return {
    mapThread, rememberTurn, stopAgents, finish, cancelledFrame,
    handleServerRequest, handleNotification, handleProcessExit, refusePending,
  };
}
