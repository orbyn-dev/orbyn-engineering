// ACP URL elicitation (`elicitation/create` with `mode: "url"`) and completion notifications
// (`elicitation/complete`, `session/elicitation/complete`).

const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
const trimmed = (value) => (typeof value === "string" && value.trim().length > 0 ? value.trim() : undefined);

export const ELICITATION_COMPLETE_METHODS = Object.freeze([
  "elicitation/complete",
  "session/elicitation/complete",
]);

export function parseUrlElicitationRequest(params) {
  if (!isRecord(params) || params.mode !== "url") return undefined;
  const elicitationId = trimmed(params.elicitationId);
  const rawUrl = trimmed(params.url);
  if (elicitationId === undefined || rawUrl === undefined) return undefined;
  let parsedUrl;
  try {
    parsedUrl = new URL(rawUrl);
  } catch {
    return undefined;
  }
  if (parsedUrl.protocol !== "http:" && parsedUrl.protocol !== "https:") return undefined;
  const message = trimmed(params.message) ?? "The agent requests URL authorization.";
  const sessionId = trimmed(params.sessionId);
  const toolCallId = trimmed(params.toolCallId);
  return {
    elicitationId,
    url: parsedUrl.href,
    message,
    ...(sessionId === undefined ? {} : { sessionId }),
    ...(toolCallId === undefined ? {} : { toolCallId }),
  };
}

export function resolveUrlElicitationDecision(decision) {
  if (!isRecord(decision)) return { action: "cancel" };
  if (decision.action === "accept" || decision.action === "decline" || decision.action === "cancel") {
    return { action: decision.action };
  }
  if (decision.behavior === "allow") return { action: "accept" };
  if (decision.behavior === "deny") return { action: "decline" };
  return { action: "cancel" };
}

export function publishUrlElicitation(session, message, { pending, nextRequestId, forSession, sendIdOf, ctx }) {
  const params = isRecord(message?.params) ? message.params : {};
  const parsed = parseUrlElicitationRequest(params);
  if (parsed === undefined) {
    try {
      session.connection.respond(message.id, { action: "decline" });
    } catch {
      // ignore
    }
    return true;
  }
  if (parsed.sessionId !== undefined && session.engineSessionId !== undefined && parsed.sessionId !== session.engineSessionId) {
    try {
      session.connection.respond(message.id, { action: "decline" });
    } catch {
      // ignore
    }
    return true;
  }
  if (!session.run || session.run.done) {
    ctx?.log?.({ type: "askWithoutRun", method: message.method });
    try {
      session.connection.respond(message.id, { action: "cancel" });
    } catch {
      // ignore
    }
    return true;
  }
  const requestId = nextRequestId("eu");
  const entry = {
    kind: "elicitationUrl",
    session,
    run: session.run,
    jsonrpcId: message.id,
    requestId,
    elicitationId: parsed.elicitationId,
    form: {
      questions: [],
      respond: (decision) => resolveUrlElicitationDecision(decision),
    },
  };
  pending.set(requestId, entry);
  forSession(session, {
    type: "elicitationUrl",
    ...sendIdOf(session),
    requestId,
    elicitationId: parsed.elicitationId,
    url: parsed.url,
    message: parsed.message,
    ...(parsed.toolCallId === undefined ? {} : { toolCallId: parsed.toolCallId }),
  });
  return true;
}

export function handleUrlElicitationComplete(session, method, params, { forSession, sendIdOf }) {
  if (!ELICITATION_COMPLETE_METHODS.includes(method)) return false;
  if (!isRecord(params)) return true;
  const elicitationId = trimmed(params.elicitationId);
  if (elicitationId === undefined) return true;
  if (typeof params.sessionId === "string" && session.engineSessionId !== undefined && params.sessionId !== session.engineSessionId) {
    return true;
  }
  forSession(session, {
    type: "elicitationComplete",
    ...sendIdOf(session),
    elicitationId,
  });
  return true;
}
