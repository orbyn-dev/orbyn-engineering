import { COMPACTION_POINT_STATUS, T3_COMPACTION_POINT_STATUS, hostError } from "./launch.mjs";
import { isObject, num, str } from "./protocol.mjs";

const PI_SUBAGENT_ASYNC_PREFIX = "PI_SUBAGENT_ASYNC_JSON:";
const INTERACTIVE_METHODS = new Set(["confirm", "select", "input", "editor"]);
const ACTIVE_SUBAGENT_STATES = new Set(["running", "pending", "queued", "waiting"]);

function toolFromConfirmTitle(title) {
  if (typeof title !== "string" || title.trim() === "") return "confirm";
  const match = /^Allow\s+(.+?)\??$/i.exec(title.trim());
  return match?.[1]?.trim() || title.trim();
}

function normalizeSelectOptions(raw) {
  if (!Array.isArray(raw)) return [];
  return raw.map((opt) => {
    if (typeof opt === "string") return { label: opt, description: "" };
    if (isObject(opt)) {
      const label = str(opt, "label") ?? str(opt, "value") ?? String(opt);
      const description = str(opt, "description") ?? "";
      return { label, description };
    }
    return { label: String(opt), description: "" };
  });
}

function parseConfirmDetails(message) {
  if (typeof message !== "string" || !message.trim().startsWith("{")) return undefined;
  let parsed;
  try {
    parsed = JSON.parse(message);
  } catch {
    return undefined;
  }
  if (!isObject(parsed)) return undefined;
  const details = {};
  if (typeof parsed.command === "string") details.command = parsed.command;
  if (typeof parsed.path === "string") details.path = parsed.path;
  if (typeof parsed.file_path === "string") details.file_path = parsed.file_path;
  return Object.keys(details).length > 0 ? details : undefined;
}

function extractAnswer(decision, questionText) {
  if (isObject(decision?.answers)) {
    const direct = decision.answers[questionText];
    if (typeof direct === "string") return direct;
    for (const val of Object.values(decision.answers)) {
      if (typeof val === "string") return val;
    }
  }
  if (typeof decision?.value === "string") return decision.value;
  return undefined;
}

export function createPiUiBridge({ ctx, write, emit, asyncWakeGraceMs, onWakeGraceExpired }) {
  const pendingAsks = new Map(); // requestId -> { kind, session, run, nativeId, method, questionText?, timer? }
  let askSeq = 0;

  const sendUiResponse = (session, payload) => {
    if (session.broken || session.closing) return;
    try {
      write(session, { type: "extension_ui_response", ...payload });
    } catch {
      // process exit / loss path handles transport failures
    }
  };

  const cancelPendingAsks = (session, runOnly = null) => {
    for (const [requestId, entry] of pendingAsks) {
      if (entry.session !== session) continue;
      if (runOnly !== null && entry.run !== runOnly) continue;
      pendingAsks.delete(requestId);
      clearTimeout(entry.timer);
      sendUiResponse(session, { id: entry.nativeId, cancelled: true });
    }
  };

  const markAsyncRunSettled = (session, runId, tracked) => {
    session.asyncSubagents.delete(runId);
    const ownerRun = tracked.run;
    for (const other of session.asyncSubagents.values()) {
      if (other.run === ownerRun) return;
    }
    if (session.run === ownerRun && !ownerRun.done && ownerRun.waitingForAsyncSubagents) {
      clearTimeout(ownerRun.asyncWakeTimer);
      ownerRun.asyncWakeTimer = setTimeout(() => {
        ownerRun.asyncWakeTimer = undefined;
        ownerRun.waitingForAsyncSubagents = false;
        if (session.run === ownerRun && !ownerRun.done) onWakeGraceExpired(session, ownerRun);
      }, asyncWakeGraceMs);
      ownerRun.asyncWakeTimer.unref?.();
    }
  };

  const updateAsyncRun = (session, runId, tracked, runRecord) => {
    const children = Array.isArray(runRecord?.children) ? runRecord.children : [];
    let childrenSettled = true;
    for (const child of children) {
      if (str(child, "kind") !== "step") continue;
      const state = str(child, "state")?.toLowerCase();
      if (state !== undefined && ACTIVE_SUBAGENT_STATES.has(state)) childrenSettled = false;
    }
    const runState = str(runRecord, "state")?.toLowerCase();
    if (runState === undefined || ACTIVE_SUBAGENT_STATES.has(runState) || !childrenSettled) return;
    markAsyncRunSettled(session, runId, tracked);
  };

  const trackAsyncSubagentTool = (session, run, event) => {
    if (str(event, "toolName") !== "subagent") return;
    const details = event?.result?.details ?? event?.partialResult?.details;
    if (!isObject(details)) return;
    if (Array.isArray(details.results) && details.results.length > 0) return;
    const asyncId = str(details, "asyncId");
    if (!asyncId || session.asyncSubagents.has(asyncId)) return;
    const tracked = { run, toolCallId: str(event, "toolCallId") };
    session.asyncSubagents.set(asyncId, tracked);
    const existing = session.latestAsyncSnapshotRuns.find((item) => str(item, "id") === asyncId);
    if (existing !== undefined) updateAsyncRun(session, asyncId, tracked, existing);
  };

  const onSubagentAsyncWidget = (session, event) => {
    const lines = event?.widgetLines;
    if (lines === undefined || lines === null || (Array.isArray(lines) && lines.length === 0)) {
      session.latestAsyncSnapshotRuns = [];
      for (const [runId, tracked] of [...session.asyncSubagents]) {
        markAsyncRunSettled(session, runId, tracked);
      }
      return;
    }
    if (!Array.isArray(lines)) return;
    for (const line of lines) {
      if (typeof line !== "string" || !line.startsWith(PI_SUBAGENT_ASYNC_PREFIX)) continue;
      let snapshot;
      try {
        snapshot = JSON.parse(line.slice(PI_SUBAGENT_ASYNC_PREFIX.length));
      } catch {
        continue;
      }
      if (!Array.isArray(snapshot?.runs)) continue;
      session.latestAsyncSnapshotRuns = snapshot.runs;
      const seenIds = new Set();
      for (const runRecord of snapshot.runs) {
        const runId = str(runRecord, "id");
        if (runId !== undefined) seenIds.add(runId);
        const tracked = runId === undefined ? undefined : session.asyncSubagents.get(runId);
        if (runId !== undefined && tracked !== undefined) updateAsyncRun(session, runId, tracked, runRecord);
      }
      for (const [runId, tracked] of [...session.asyncSubagents]) {
        if (!seenIds.has(runId)) markAsyncRunSettled(session, runId, tracked);
      }
    }
  };

  const hasPendingAsyncSubagents = (session, run) => {
    if (run.asyncWakeTimer !== undefined) return true;
    for (const tracked of session.asyncSubagents.values()) {
      if (tracked.run === run) return true;
    }
    return false;
  };

  const clearAsyncSubagents = (session, run = null) => {
    if (run !== null) {
      clearTimeout(run.asyncWakeTimer);
      run.asyncWakeTimer = undefined;
      run.waitingForAsyncSubagents = false;
      for (const [id, tracked] of session.asyncSubagents) {
        if (tracked.run === run) session.asyncSubagents.delete(id);
      }
      if (session.asyncSubagents.size === 0) session.latestAsyncSnapshotRuns = [];
      return;
    }
    if (session.run) {
      clearTimeout(session.run.asyncWakeTimer);
      session.run.asyncWakeTimer = undefined;
      session.run.waitingForAsyncSubagents = false;
    }
    session.asyncSubagents.clear();
    session.latestAsyncSnapshotRuns = [];
  };

  const onExtensionUi = (session, event) => {
    const method = str(event, "method");
    if (method === "notify") {
      if (session.run) emit(session.run, { type: "delta", sendId: session.run.sendId, update: event });
      return;
    }
    if (method === "setStatus") {
      const key = str(event, "statusKey");
      if (key === COMPACTION_POINT_STATUS || key === T3_COMPACTION_POINT_STATUS) {
        try {
          const parsed = JSON.parse(str(event, "statusText") ?? "");
          const model = str(parsed, "model");
          const tokens = num(parsed, "tokens");
          session.compactionPoint = model !== undefined && tokens !== undefined && tokens > 0 ? { model, tokens } : null;
        } catch {
          session.compactionPoint = null;
        }
      }
      return;
    }
    if (method === "setWidget") {
      if (str(event, "widgetKey") === "subagent-async") onSubagentAsyncWidget(session, event);
      return;
    }
    if (!INTERACTIVE_METHODS.has(method)) return;

    const nativeId = str(event, "id");
    if (nativeId === undefined) return;
    if (session.ephemeral === true || session.forkFrom !== undefined) {
      sendUiResponse(session, { id: nativeId, cancelled: true });
      return;
    }

    const run = session.run;
    if (!run) {
      sendUiResponse(session, { id: nativeId, cancelled: true });
      return;
    }
    const timeout = num(event, "timeout");
    const isConfirm = method === "confirm";
    const requestId = `${isConfirm ? "p" : "q"}-${++askSeq}`;
    const title = str(event, "title")?.trim() || (isConfirm ? "confirm" : method === "select" ? "Select an option" : "Input");
    const entry = {
      kind: isConfirm ? "permission" : "question",
      session,
      run,
      nativeId,
      method,
      questionText: title,
      timer: undefined,
    };
    if (timeout !== undefined && timeout !== 0) {
      entry.timer = setTimeout(() => {
        if (!pendingAsks.delete(requestId)) return;
        sendUiResponse(session, { id: nativeId, cancelled: true });
      }, Math.max(0, timeout));
      entry.timer.unref?.();
    }
    pendingAsks.set(requestId, entry);

    let frame;
    if (isConfirm) {
      const message = str(event, "message");
      const details = parseConfirmDetails(message);
      frame = {
        type: "permission",
        sendId: run.sendId,
        requestId,
        tool: toolFromConfirmTitle(title),
        input: {
          title,
          ...(message !== undefined ? { message } : {}),
          ...(details ?? {}),
          ...(timeout !== undefined ? { timeout } : {}),
        },
      };
    } else {
      const placeholder = str(event, "placeholder");
      const prefill = str(event, "prefill");
      const question = {
        question: title,
        header: title,
        options: method === "select" ? normalizeSelectOptions(event.options) : [],
        multiSelect: false,
        ...(placeholder !== undefined ? { placeholder } : {}),
        ...(prefill !== undefined ? { prefill } : {}),
      };
      frame = {
        type: "question",
        sendId: run.sendId,
        requestId,
        tool: method === "select" ? "extension_ui_select" : method === "editor" ? "extension_ui_editor" : "extension_ui_input",
        input: { questions: [question] },
      };
    }
    emit(run, frame);
  };

  const respond = (request) => {
    const entry = pendingAsks.get(request.requestId);
    if (!entry) {
      ctx.log({ type: "lateRespond", requestId: request.requestId });
      return null;
    }
    const decision = request.decision ?? {};
    if (entry.kind === "permission") {
      pendingAsks.delete(request.requestId);
      clearTimeout(entry.timer);
      sendUiResponse(entry.session, { id: entry.nativeId, confirmed: decision.behavior === "allow" });
      return null;
    }
    if (decision.behavior === "deny") {
      pendingAsks.delete(request.requestId);
      clearTimeout(entry.timer);
      sendUiResponse(entry.session, { id: entry.nativeId, cancelled: true });
      return null;
    }
    const value = extractAnswer(decision, entry.questionText);
    if (typeof value !== "string") {
      throw hostError("InvalidAnswer", "Answer the question, or skip it.", "invalid_request");
    }
    pendingAsks.delete(request.requestId);
    clearTimeout(entry.timer);
    sendUiResponse(entry.session, { id: entry.nativeId, value });
    return null;
  };

  return {
    pendingAsks,
    onExtensionUi,
    respond,
    cancelPendingAsks,
    trackAsyncSubagentTool,
    hasPendingAsyncSubagents,
    clearAsyncSubagents,
  };
}
