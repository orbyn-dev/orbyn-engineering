// Available commands, agent notifications, tool tracking, permissions, elicitations, and prompt blocks.

import { readFile } from "node:fs/promises";
import { makeCloudConfigFilter, makeSteeringNoteFilter } from "../kiroFilters.mjs";
import { MAX_TRACKED_TOOL_CALLS, isRecord, text, hostError, acpError, extractRefusalDetail } from "./process.mjs";
import { parseElicitationForm } from "./forms.mjs";
import { wellFormedUpdate, isKiro } from "./protocol.mjs";
import {
  filterPermissionOptions,
  handleRegistryAgentNotification,
  handleRegistryAgentRequest,
  normalizeRegistrySessionUpdate,
} from "../acpRegistry/dispatch.mjs";

export const resolveCommandsWaiters = (session) => {
  if (!session?.commandsWaiters) return;
  for (const waiter of [...session.commandsWaiters]) waiter();
};

export const waitForAvailableCommands = (session, timeoutMs) => {
  if (session.availableCommands !== null || session.closing || session.broken || session.processGone) {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    let timer;
    const done = () => {
      if (timer !== undefined) clearTimeout(timer);
      session.commandsWaiters.delete(done);
      resolve();
    };
    session.commandsWaiters.add(done);
    timer = setTimeout(done, timeoutMs);
    timer.unref?.();
  });
};

const parseAvailableCommands = (update) => {
  const names = new Set();
  if (Array.isArray(update.availableCommands)) {
    for (const command of update.availableCommands) {
      const name = text(command?.name);
      if (name !== undefined) names.add(name);
    }
  }
  return names;
};

export const messageText = (message) => {
  if (typeof message === "string") return message;
  if (isRecord(message) && typeof message.text === "string") return message.text;
  throw hostError("InvalidMessage", "message must be text.", "invalid_request");
};

export const attachmentList = (message) => {
  if (!isRecord(message) || !Array.isArray(message.attachments)) return [];
  return message.attachments.flatMap((entry) => {
    if (typeof entry === "string") return [{ path: entry }];
    if (isRecord(entry) && typeof entry.path === "string") return [{ path: entry.path, mimeType: typeof entry.mimeType === "string" ? entry.mimeType : undefined }];
    return [];
  });
};

export const promptBlocks = async (session, textValue, message) => {
  const blocks = [{ type: "text", text: textValue }];
  const promptCapabilities = session.caps?.promptCapabilities ?? {};
  for (const attachment of attachmentList(message)) {
    let bytes;
    try {
      bytes = await readFile(attachment.path);
    } catch (cause) {
      throw hostError("AcpAttachment", `Could not read attachment ${attachment.path}.`, "invalid_request", cause);
    }
    const mimeType = attachment.mimeType ?? (attachment.path.toLowerCase().endsWith(".png") ? "image/png" : attachment.path.toLowerCase().endsWith(".jpg") || attachment.path.toLowerCase().endsWith(".jpeg") ? "image/jpeg" : undefined);
    if (mimeType?.startsWith("image/")) {
      if (promptCapabilities.image !== true) throw hostError("AcpAttachment", "The agent does not accept image prompts.", "unsupported");
      blocks.push({ type: "image", data: bytes.toString("base64"), mimeType });
      continue;
    }
    if (promptCapabilities.embeddedContext === true) {
      blocks.push({
        type: "resource",
        resource: {
          uri: new URL(`file://${attachment.path.startsWith("/") ? "" : "/"}${attachment.path}`).href,
          ...(mimeType ? { mimeType } : {}),
          text: bytes.toString("utf8"),
        },
      });
    } else {
      blocks[0].text += `\n\n[attachment: ${attachment.path}]`;
    }
  }
  return blocks;
};

export function createEventHandlers({ ctx, pending, nextRequestId, emit, forSession, sendIdOf, refreshConfig, enforceKiroAutopilot }) {
  const dropCloudConfig = makeCloudConfigFilter();
  const kiroSteeringNotes = makeSteeringNoteFilter();

  // A permission title can be a resource label. Only the original tool_call
  // identifies the operation, and its ID is meaningful only during that run.
  const toolOrigins = new WeakMap();

  const trackTool = (session, update) => {
    const id = update.toolCallId;
    const previous = update.sessionUpdate === "tool_call" ? { toolCallId: id } : session.tools.get(id) ?? { toolCallId: id };
    const merged = { ...previous };
    for (const key of ["title", "kind", "status", "content", "locations", "rawInput", "rawOutput", "_meta"]) {
      if (update[key] !== undefined) merged[key] = update[key];
    }
    const origin = update.sessionUpdate === "tool_call"
      ? { sendId: session.run?.sendId, title: update.title, kind: update.kind, name: update.name }
      : toolOrigins.get(previous);
    if (origin && (update.name === undefined || update.name === origin.name)) toolOrigins.set(merged, origin);
    session.tools.set(id, merged);
    if (session.tools.size > MAX_TRACKED_TOOL_CALLS) session.tools.delete(session.tools.keys().next().value);
    return merged;
  };

  const withTrackedToolCall = (session, toolCall) => {
    if (!isRecord(toolCall)) return toolCall;
    const tracked = typeof toolCall.toolCallId === "string" ? session.tools.get(toolCall.toolCallId) : undefined;
    if (tracked === undefined) return session.hooks.normalizeToolCall?.(toolCall) ?? toolCall;
    const merged = { ...tracked, ...toolCall };
    if (toolCall.title === undefined && tracked.title !== undefined) merged.title = tracked.title;
    if (toolCall.kind === undefined && tracked.kind !== undefined) merged.kind = tracked.kind;
    if (toolCall.rawInput === undefined && tracked.rawInput !== undefined) merged.rawInput = tracked.rawInput;
    if (toolCall._meta === undefined && tracked._meta !== undefined) merged._meta = tracked._meta;
    return session.hooks.normalizeToolCall?.(merged) ?? merged;
  };

  /**
   * ACP v1 names the tool call `toolCall`; v2 names it `subject` (`{type:"tool_call",
   * toolCall}` or a command). T3 normalizes both to a tool call before the ask reaches its UI.
   */
  const requestToolCall = (params, message) => {
    if (isRecord(params.toolCall)) return params.toolCall;
    const subject = isRecord(params.subject) ? params.subject : undefined;
    if (subject?.type === "tool_call" && isRecord(subject.toolCall)) return subject.toolCall;
    return {
      toolCallId: typeof subject?.toolCallId === "string" ? subject.toolCallId : String(message.id),
      ...(typeof params.title === "string" ? { title: params.title } : {}),
      kind: subject?.type === "command" ? "execute" : "other",
    };
  };

  const permissionTool = (toolCall) => text(toolCall?.title) ?? text(toolCall?.kind) ?? "tool";

  const onAgentNotification = (session, method, params) => {
    if (handleRegistryAgentNotification(session, method, params, { ctx, emit, forSession, sendIdOf })) {
      return;
    }
    if (method !== "session/update") {
      ctx.log({ type: "unknownAgentNotification", method });
      return;
    }
    const normalized = normalizeRegistrySessionUpdate(session, params, { forSession, sendIdOf });
    const paramsSession = normalized.sessionId;
    const update = normalized.update;
    if (!wellFormedUpdate(update)) {
      ctx.log({ type: "malformedSessionUpdate", method: "session/update" });
      return;
    }
    if (typeof paramsSession === "string" && session.engineSessionId === undefined && update.sessionUpdate === "available_commands_update") {
      session.pendingCommands ??= new Map();
      session.pendingCommands.set(paramsSession, parseAvailableCommands(update));
      return;
    }
    if (typeof paramsSession === "string" && paramsSession !== session.engineSessionId) return;
    // Kiro's startup cloud-config fetch is its own business, never a tool call of the person's turn.
    if (isKiro(session) && dropCloudConfig(session.id, update)) return;
    if (update.sessionUpdate === "available_commands_update") {
      session.availableCommands = parseAvailableCommands(update);
      resolveCommandsWaiters(session);
    }
    if (update.sessionUpdate === "config_option_update") {
      refreshConfig(session, update.configOptions);
      if (isKiro(session)) {
        // Kiro can advertise a new option set at any time; a supervised session never keeps
        // autopilot on, so correct an advert that says on (without delaying the delta stream).
        void enforceKiroAutopilot(session).catch((cause) => {
          ctx.log({ type: "kiroAutopilotFailed", sessionId: session.id, kind: acpError(cause).kind });
        });
      }
    }
    if (update.sessionUpdate === "current_mode_update" && session.modes !== undefined) {
      const modeId = text(update.currentModeId);
      if (modeId !== undefined) session.modes = { ...session.modes, currentModeId: modeId };
    }
    const normalizedUpdate = session.hooks.normalizeSessionUpdate?.(update, session) ?? update;
    let shownUpdate =
      (normalizedUpdate.sessionUpdate === "tool_call" || normalizedUpdate.sessionUpdate === "tool_call_update") &&
      normalizedUpdate.status !== "cancelled" &&
      session.hooks.isToolCallCancelled?.(normalizedUpdate)
        ? { ...normalizedUpdate, status: "cancelled" }
        : normalizedUpdate;
    const isToolUpdate = shownUpdate.sessionUpdate === "tool_call" || shownUpdate.sessionUpdate === "tool_call_update";
    const knownBefore = isToolUpdate && typeof shownUpdate.toolCallId === "string" && session.tools.has(shownUpdate.toolCallId);
    if (isToolUpdate) {
      const tracked = trackTool(session, shownUpdate);
      shownUpdate = session.hooks.projectSubagentUpdate?.(tracked, shownUpdate) ?? shownUpdate;
    }
    const run = session.run;
    if (!run || run.done) {
      ctx.log({ type: "updateWithoutRun", sessionId: session.id, sessionUpdate: String(shownUpdate.sessionUpdate) });
      return;
    }
    if (!run.promptStarted && session.hooks.isPromptActivity?.(shownUpdate)) {
      run.promptStarted = true;
      run.promptStartedResolve?.();
    }
    if (run.steerBoundary !== undefined) {
      const action = run.steerBoundary.onSessionUpdate({
        notification: { sessionId: paramsSession, update: shownUpdate },
        ingestsOutput: true,
        hasPendingSteers: (run.pendingSteers?.length ?? 0) > 0,
        hasCompletedPreSteerReply: run.completedPreSteerReply === true,
        isKnownToolCall: knownBefore,
      });
      if (action === "mark_reply_complete") run.completedPreSteerReply = true;
      else if (action === "release_deferred") {
        run.pendingSteers = [];
        run.completedPreSteerReply = false;
        run.hasAssistantReply = false;
      } else if (action === "finalize_reply") run.hasAssistantReply = true;
      if (shownUpdate.sessionUpdate === "agent_message_chunk") run.hasAssistantReply = true;
    }
    if (
      shownUpdate.sessionUpdate === "error" ||
      shownUpdate.error !== undefined ||
      shownUpdate.refusal !== undefined ||
      shownUpdate.refusalReason !== undefined ||
      shownUpdate._meta?.error !== undefined ||
      shownUpdate._meta?.refusal !== undefined
    ) {
      const detail = extractRefusalDetail(shownUpdate);
      if (detail !== undefined) run.lastErrorDetail = detail;
    }
    if (run.compact) {
      if (
        (shownUpdate.sessionUpdate === "compaction_update" || shownUpdate.sessionUpdate === "compaction_summary_chunk") &&
        typeof shownUpdate.compactionId === "string" &&
        shownUpdate.compactionId.length > 0
      ) {
        run.compactId ??= shownUpdate.compactionId;
      }
      if (shownUpdate.sessionUpdate === "compaction_update") {
        if (shownUpdate.status === "completed") run.sawCompactionCompleted = true;
        else if (shownUpdate.status === "failed" || shownUpdate.status === "cancelled") run.sawCompactionFailed = true;
      } else if (shownUpdate.sessionUpdate === "session_info_update" && shownUpdate._meta?.kiro?.kind === "summarization_completed") {
        run.sawCompactionCompleted = true;
      }
    }
    // Kiro's `[STEERING ...]` note ends a steered reply; it is cut out of the streamed text.
    for (const shown of isKiro(session) ? kiroSteeringNotes.apply(session.id, shownUpdate) : [shownUpdate]) {
      emit(run, { type: "delta", sendId: run.sendId, update: shown });
    }
  };

  const publishPermission = (session, message) => {
    const params = isRecord(message.params) ? message.params : {};
    if (typeof params.sessionId === "string" && params.sessionId !== session.engineSessionId) {
      try {
        session.connection.respond(message.id, { outcome: { outcome: "cancelled" } });
      } catch {
        // The process is gone; the ask is unanswerable either way.
      }
      return;
    }
    if (!session.run || session.run.done) {
      // An ask with no run has no `sendId` to route; policy cannot answer it.
      ctx.log({ type: "askWithoutRun", method: "session/request_permission" });
      try {
        session.connection.respond(message.id, { outcome: { outcome: "cancelled" } });
      } catch {
        // ignore
      }
      return;
    }
    const rawCall = requestToolCall(params, message);
    const knownBefore = typeof rawCall.toolCallId === "string" && session.tools.has(rawCall.toolCallId);
    const toolCall = withTrackedToolCall(session, rawCall);
    const applySteerAction = (action) => {
      if (action !== "release_deferred") return;
      session.run.pendingSteers = [];
      session.run.completedPreSteerReply = false;
      session.run.hasAssistantReply = false;
    };
    if (session.hooks.isUserInputRequest?.(params, toolCall)) {
      applySteerAction(session.run.steerBoundary?.onUserInputRequest({
        hasPendingSteers: (session.run.pendingSteers?.length ?? 0) > 0,
        hasCompletedPreSteerReply: session.run.completedPreSteerReply === true,
      }));
      const form = session.hooks.extractUserInputForm?.(params, toolCall);
      if (form === undefined) {
        try { session.connection.respond(message.id, { outcome: { outcome: "cancelled" } }); } catch { /* ignore */ }
        return;
      }
      const entry = {
        kind: "question",
        session,
        run: session.run,
        jsonrpcId: message.id,
        requestId: nextRequestId("q"),
        form,
        cancelResult: { outcome: { outcome: "cancelled" } },
      };
      pending.set(entry.requestId, entry);
      forSession(session, {
        type: "question",
        ...sendIdOf(session),
        requestId: entry.requestId,
        tool: "AskUserQuestion",
        input: { questions: form.questions },
      });
      return;
    }
    applySteerAction(session.run.steerBoundary?.onPermissionRequest({
      hasPendingSteers: (session.run.pendingSteers?.length ?? 0) > 0,
      hasCompletedPreSteerReply: session.run.completedPreSteerReply === true,
      isKnownToolCall: knownBefore,
    }));
    const rawOptions = Array.isArray(params.options) ? params.options : [];
    if (session.hooks.permissionDisposition?.(session, params, toolCall) === "allow") {
      const allow = rawOptions.find((option) => option?.kind === "allow_once" && text(option.optionId) !== undefined);
      if (allow !== undefined) {
        try {
          session.connection.respond(message.id, { outcome: { outcome: "selected", optionId: allow.optionId } });
          ctx.log({ type: "permissionAutoAllowed", sessionId: session.id, mode: session.logicalMode, tool: permissionTool(toolCall) });
        } catch { /* ignore */ }
        return;
      }
    }
    const warned = session.hooks.permissionWarnings?.(params);
    const tracked = session.tools.get(rawCall.toolCallId);
    const origin = toolOrigins.get(tracked);
    const presentation = session.hooks.presentPermission?.(params, toolCall,
      origin?.sendId !== undefined && origin.sendId === session.run?.sendId ? { origin, tracked, rawCall, cwd: session.cwd } : undefined);
    const presentedToolCall = presentation?.toolCall ?? toolCall;
    const baseInput = presentation?.input ?? { ...params, toolCall: presentedToolCall };
    const presentedInput = warned?.securityWarning !== undefined
      ? { ...baseInput, detail: { ...(isRecord(baseInput.detail) ? baseInput.detail : {}), security_warning: warned.securityWarning } }
      : baseInput;
    const presentedTool = presentation?.tool ?? permissionTool(presentedToolCall);
    const entry = {
      kind: "permission",
      session,
      run: session.run,
      jsonrpcId: message.id,
      requestId: nextRequestId("p"),
      params,
    };
    pending.set(entry.requestId, entry);
    forSession(session, {
      type: "permission",
      ...sendIdOf(session),
      requestId: entry.requestId,
      tool: presentedTool,
      input: presentedInput,
      options: warned?.options ?? filterPermissionOptions(session, params),
      ...(warned?.securityWarning !== undefined ? { securityWarning: warned.securityWarning } : {}),
    });
  };

  const publishElicitation = (session, message) => {
    const params = isRecord(message.params) ? message.params : {};
    if (params.mode !== "form" || !isRecord(params.requestedSchema)) {
      try {
        session.connection.respond(message.id, { action: "decline" });
      } catch {
        // ignore
      }
      return;
    }
    if (typeof params.sessionId === "string" && params.sessionId !== session.engineSessionId) {
      try {
        session.connection.respond(message.id, { action: "decline" });
      } catch {
        // ignore
      }
      return;
    }
    const native = session.hooks.extractElicitationForm?.(params);
    const form = native ?? (() => {
      const parsed = parseElicitationForm(params.requestedSchema, typeof params.message === "string" ? params.message : "The agent asks a question.", {
        allowOther: isRecord(params._meta) && params._meta["cognition.ai/allowOther"] === true,
      });
      if (parsed === undefined) return undefined;
      return {
        questions: parsed.questions,
        respond: (answers) => {
          const content = parsed.content(answers);
          // A required field without a valid answer keeps the question open for the desk.
          if (content === undefined) throw hostError("InvalidAnswer", "Answer every required question.", "invalid_request");
          return { action: "accept", content };
        },
      };
    })();
    if (form === undefined) {
      try {
        session.connection.respond(message.id, { action: "decline" });
      } catch {
        // ignore
      }
      return;
    }
    if (!session.run || session.run.done) {
      ctx.log({ type: "askWithoutRun", method: "elicitation/create" });
      try {
        session.connection.respond(message.id, { action: "cancel" });
      } catch {
        // ignore
      }
      return;
    }
    const entry = { kind: "question", session, run: session.run, jsonrpcId: message.id, requestId: nextRequestId("q"), form };
    pending.set(entry.requestId, entry);
    forSession(session, {
      type: "question",
      ...sendIdOf(session),
      requestId: entry.requestId,
      tool: "AskUserQuestion",
      input: { questions: form.questions },
    });
  };

  const onAgentRequest = (session, message) => {
    if (handleRegistryAgentRequest(session, message, { pending, nextRequestId, forSession, sendIdOf, ctx })) {
      return;
    }
    if (message.method === "session/request_permission") return publishPermission(session, message);
    if (message.method === "elicitation/create" || message.method === "session/elicitation" || message.method === "unstable_session/elicitation") {
      return publishElicitation(session, message);
    }
    // A host that advertises no fs and no terminal refuses them; policy is not the agent's.
    ctx.log({ type: "unsupportedAgentRequest", method: message.method });
    try {
      session.connection.respondError(message.id, -32601, `Method not found: ${message.method}`);
    } catch {
      // The process is gone.
    }
  };

  return { onAgentNotification, onAgentRequest };
}
