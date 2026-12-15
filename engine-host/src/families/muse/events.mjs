import { AUTH, LIMIT, hostError, museSubscription, requirementKey, retryFor, usageOf } from "./helpers.mjs";

export function createMuseEvents({ ctx, pending, wakeGraceMs, onSubscription }) {
  let counter = 0;

  // Frames for a run wait until the send response is written, so a fast engine never lets a delta or
  // runDone overtake the response that announces the run.
  const emit = (run, frame) => (run.open ? ctx.send(frame) : run.buffer.push(frame));
  const sendId = (session) => (session.run ? { sendId: session.run.sendId } : {});

  const forget = (session, { keepChildren = false } = {}) => {
    for (const [id, p] of pending) {
      if (p.session !== session) continue;
      if (keepChildren && p.native.subagentOrigin !== undefined) continue;
      pending.delete(id);
    }
  };

  const finish = (session, frame) => {
    const run = session.run;
    if (!run || run.done) return;
    run.done = true;
    clearTimeout(run.grace);
    session.run = null;
    if (frame.result?.usage) session.lastUsage = frame.result.usage;
    forget(session, { keepChildren: true });
    emit(run, { type: "runDone", sendId: run.sendId, ...frame });
    run.ended?.();
  };

  const failFrame = (error, extra = {}, resetsAt) => ({
    ok: false,
    result: { reason: "failed", threadDisposition: "reusable", ...(retryFor(error.kind, resetsAt) ? { retry: retryFor(error.kind, resetsAt) } : {}), ...extra },
    error: { method: "send", cause: { name: error.name ?? "Error", message: error.message ?? String(error), kind: error.kind, ...(error.code ? { code: error.code } : {}) } },
  });

  const resultFrame = (turn, run) => {
    const usage = usageOf(turn.usage) ?? run.usage;
    if (turn.terminal === "completed") return { ok: true, result: { reason: "completed", threadDisposition: "reusable", ...(usage ? { usage } : {}) } };
    if (turn.terminal === "cancelled") return { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } };
    const message = turn.error?.message ?? turn.reason ?? "Muse ended the run with an error.";
    const resetsMs = turn.error?.quota?.resetsAtMs;
    const kind = resetsMs !== undefined || LIMIT.test(message) ? "rate_limit" : AUTH.test(message) ? "auth" : "engine";
    const error = Object.assign(new Error(message), { name: "MuseTurnError", kind });
    return failFrame(error, {}, resetsMs !== undefined ? Math.floor(resetsMs / 1000) : undefined);
  };

  const lose = (session, cause) => {
    if (session.closing || session.broken) return;
    session.broken = true;
    const error = hostError("MuseServerLost", "Muse stopped. Your work in the project is kept; send your message again.", "engine");
    ctx.log({ type: "museLost", message: String(cause?.message ?? cause) });
    finish(session, failFrame(error, { threadDisposition: "broken" }));
    forget(session);
    void session.host?.close().catch(() => {});
  };

  const background = (session, event) => {
    const frame = { type: "background", sessionId: session.id, event };
    if (session.run) emit(session.run, frame);
    else ctx.send(frame);
  };

  // Workflows are the background work the recordings cover cleanly: item/started (inProgress) to
  // item/completed (terminal). A running one holds the run; see settleTurn.
  const trackWorkflow = (session, item) => {
    const known = session.workflows.get(item.itemId);
    const running = item.status === "inProgress";
    if (!known && running) {
      session.workflows.set(item.itemId, { running: true });
      background(session, { type: "started", id: item.itemId, kind: "workflow", ...(item.entryId ? { entryId: item.entryId } : {}), ...(item.workflowRunId ? { workflowRunId: item.workflowRunId } : {}) });
    } else if (known?.running && !running) {
      known.running = false;
      background(session, { type: "ended", id: item.itemId, kind: "workflow", status: item.status, ...(item.workflowRunId ? { workflowRunId: item.workflowRunId } : {}) });
      onBackgroundSettled(session);
    }
  };
  const workflowsRunning = (session) => [...session.workflows.values()].some((w) => w.running);

  const settleTurn = (session, run, turn) => {
    const own = turn.turnId === run.turnId;
    if (!own && !run.held) return; // a leftover turn the engine started for itself: shown, never the end
    if (own) run.ownResult = turn;
    if (workflowsRunning(session)) {
      if (!run.held) ctx.log({ type: "runHeld", why: "workflow" });
      run.held = true;
      run.heldResult = turn;
      return;
    }
    finish(session, resultFrame(turn, run));
  };

  // The workflow ended: Muse then starts a follow-up turn for its result. Wait a short time for it, then end.
  const onBackgroundSettled = (session) => {
    const run = session.run;
    if (!run?.held || workflowsRunning(session)) return;
    clearTimeout(run.grace);
    run.grace = setTimeout(() => {
      if (session.run === run) finish(session, resultFrame(run.heldResult ?? run.ownResult, run));
    }, wakeGraceMs);
    run.grace.unref?.();
  };

  const emitAsk = (session, entry) => {
    const p = entry.native;
    const frame = { type: "permission", ...sendId(session), requestId: entry.requestId, tool: p.toolName ?? p.subject?.kind, input: p, options: p.availableChoices };
    if (session.run) emit(session.run, frame);
    else ctx.send(frame);
  };

  const publishApproval = (session, params) => {
    const known = [...pending.entries()].find(([, p]) => p.kind === "approval" && p.native.approvalId === params.approvalId);
    if (known) {
      const [, entry] = known;
      const changed = requirementKey(entry.native) !== requirementKey(params);
      entry.native = { ...entry.native, ...params };
      // A multi-stage approval asks again under the same id once a stage is answered.
      if (!changed || !entry.answered) return;
      entry.answered = false;
      entry.requestId = `p-${++counter}`;
      pending.delete(known[0]);
      pending.set(entry.requestId, entry);
      return emitAsk(session, entry);
    }
    if (params.sessionId !== session.engineSessionId) return;
    const entry = { session, kind: "approval", native: params, requestId: `p-${++counter}`, answered: false };
    pending.set(entry.requestId, entry);
    emitAsk(session, entry);
  };

  const publishQuestion = (session, params) => {
    if ([...pending.values()].some((p) => p.kind === "question" && p.native.userInputId === params.userInputId)) return;
    const entry = { session, kind: "question", native: params, requestId: `q-${++counter}` };
    pending.set(entry.requestId, entry);
    const frame = { type: "question", ...sendId(session), requestId: entry.requestId, tool: "request_user_input", input: params };
    if (session.run) emit(session.run, frame);
    else ctx.send(frame);
  };

  const handleNotification = (session, notification) => {
    const { method, params = {} } = notification;
    const run = session.run;
    if (params.sessionId !== session.engineSessionId) return;
    if (method === "view/gap") return lose(session, new Error("Muse lost part of its event stream."));
    if (method === "session/closed") {
      if (!session.closing) lose(session, new Error(`Muse closed the session (${params.reason ?? "unknown"}).`));
      return;
    }
    if (params.item && /^item\//.test(method) && params.item.kind === "workflow") trackWorkflow(session, params.item);
    if (method === "approval/requested" || (method === "approval/updated" && [...pending.values()].some((p) => p.kind === "approval" && p.native.approvalId === params.approvalId))) publishApproval(session, params);
    else if (method === "userInput/requested") publishQuestion(session, params);
    else if (method === "approval/resolved" || method === "userInput/settled") {
      for (const [id, p] of pending) if (p.session === session && (p.native.approvalId === params.approvalId || p.native.userInputId === params.userInputId) && (params.approvalId ?? params.userInputId) !== undefined) pending.delete(id);
    }
    if (!run) return;
    if (method === "session/tokenUsage" && params.usage) {
      const u = (run.usage ??= { inputTokens: 0, outputTokens: 0, cachedInputTokens: 0, reasoningTokens: 0 });
      u.inputTokens += params.promptTokens ?? 0;
      u.outputTokens += params.usage.outputTokens ?? 0;
      u.cachedInputTokens += params.usage.cacheReadTokens ?? params.usage.cachedTokens ?? 0;
      u.reasoningTokens += params.usage.reasoningTokens ?? 0;
    }
    if (method === "turn/started" && params.turnId !== run.turnId) clearTimeout(run.grace);
    emit(run, { type: "delta", sendId: run.sendId, update: { method, params } });
    if (run.compact && method === "item/completed" && params.item?.kind === "compaction" && params.item?.status !== "inProgress") {
      const item = params.item;
      const outcome = item.outcome;
      if (item.status === "cancelled") {
        finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
      } else if ((item.status === undefined || item.status === "completed") && (!outcome || outcome === "compacted")) {
        finish(session, { ok: true, result: { reason: "completed", threadDisposition: "reusable", ...(run.usage ? { usage: run.usage } : {}) } });
      } else {
        const reason = item.failureReason ?? item.reason ?? outcome ?? "Muse compaction failed.";
        finish(session, failFrame(hostError("MuseCompactError", String(reason), "engine")));
      }
      return;
    }
    if (method === "turn/completed") settleTurn(session, run, params);
  };

  // Notifications that arrive before turn/start or session/compact has answered cannot be matched yet.
  const onNotification = (session, notification) => {
    // usage/changed is account-wide and carries no session id: keep the latest, never forward it.
    if (notification.method === "usage/changed") {
      const report = museSubscription(notification.params);
      if (report) onSubscription(report);
      return;
    }
    const run = session.run;
    if (run && !run.admitted && !run.done) return void run.early.push(notification);
    handleNotification(session, notification);
  };

  return { forget, finish, lose, handleNotification, onNotification };
}
