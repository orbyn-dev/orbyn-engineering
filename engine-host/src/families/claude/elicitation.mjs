// MCP elicitation support for the Claude family: bridges SDK `onElicitation` requests
// to `question` (form with schema properties) or `permission` (url / fallback) frames,
// and settles all pending elicitations as `{ action: "cancel" }` on abort, cancel, or close.

import { formAnswers, parseElicitationForm } from "../acp/forms.mjs";

function isNonEmptyObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value) && Object.keys(value).length > 0;
}

function buildElicitationForm(requestedSchema, message) {
  const prompt = typeof message === "string" && message.trim().length > 0 ? message.trim() : undefined;
  const form = parseElicitationForm(requestedSchema, prompt);
  if (!form || form.questions.length === 0) return undefined;
  const seen = new Set();
  const questions = form.questions.map((q) => {
    let text = typeof q.question === "string" && q.question.trim().length > 0 ? q.question.trim() : "";
    if (!text) text = q.header || q.id;
    if (seen.has(text)) text = `${text} (${q.id})`;
    seen.add(text);
    return {
      ...q,
      question: text,
      options: (q.options ?? []).map((opt) => ({
        label: opt.label,
        description: opt.description ?? opt.label,
        ...(opt.value !== undefined ? { value: opt.value } : {}),
      })),
    };
  });
  return { ...form, questions };
}

export function createElicitationController(ctx) {
  const pending = new Map(); // requestId -> { resolve, sessionId, isForm, form }
  let counter = 0;

  const onElicitation = (session) => (request, opts = {}) => {
    if (opts?.signal?.aborted) return Promise.resolve({ action: "cancel" });
    return new Promise((resolve) => {
      const requestId = `e-${++counter}`;
      let settled = false;
      const onAbort = () => settle({ action: "cancel" });
      const settle = (value) => {
        if (settled) return;
        settled = true;
        pending.delete(requestId);
        opts?.signal?.removeEventListener("abort", onAbort);
        resolve(value);
      };

      const form =
        request?.mode === "form" && isNonEmptyObject(request?.requestedSchema?.properties)
          ? buildElicitationForm(request.requestedSchema, request.message)
          : undefined;
      const isForm = form !== undefined;
      pending.set(requestId, { resolve: settle, sessionId: session.id, isForm, form });
      opts?.signal?.addEventListener("abort", onAbort, { once: true });

      const input = {
        ...(isForm ? { questions: form.questions } : {}),
        serverName: request?.serverName,
        message: request?.message,
        mode: request?.mode,
        ...(request?.url !== undefined ? { url: request.url } : {}),
        ...(request?.displayName !== undefined ? { displayName: request.displayName } : {}),
        ...(request?.title !== undefined ? { title: request.title } : {}),
        ...(isForm ? { requestedSchema: request.requestedSchema } : {}),
      };

      ctx.send({
        type: isForm ? "question" : "permission",
        sendId: session.run?.sendId,
        requestId,
        tool: "mcp_elicitation",
        input,
      });
    });
  };

  const has = (requestId) => pending.has(requestId);

  const respond = (requestId, decision = {}) => {
    const entry = pending.get(requestId);
    if (!entry) return false;
    pending.delete(requestId);

    const action = decision?.action;
    const behavior = decision?.behavior;

    if (action === "cancel" || behavior === "cancel") {
      entry.resolve({ action: "cancel" });
      return true;
    }

    if (entry.isForm) {
      if (action === "decline" || behavior === "deny") {
        entry.resolve({ action: "decline" });
        return true;
      }
      if (decision?.content && typeof decision.content === "object") {
        entry.resolve({ action: "accept", content: decision.content });
        return true;
      }
      if (decision?.answers && typeof decision.answers === "object") {
        const byId = formAnswers(entry.form, decision);
        const typed = entry.form.content(byId);
        if (typed !== undefined) {
          entry.resolve({ action: "accept", content: typed });
          return true;
        }
        entry.resolve({ action: "decline" });
        return true;
      }
      if (action === "accept" || behavior === "allow") {
        const empty = entry.form.content({});
        if (empty !== undefined) {
          entry.resolve({ action: "accept", content: empty });
          return true;
        }
      }
      entry.resolve({ action: "decline" });
      return true;
    }

    if (action === "accept" || behavior === "allow") {
      entry.resolve({
        action: "accept",
        ...(decision?.content && typeof decision.content === "object" ? { content: decision.content } : {}),
      });
      return true;
    }
    entry.resolve({ action: "decline" });
    return true;
  };

  const cancelSession = (sessionId) => {
    for (const [id, entry] of pending) {
      if (entry.sessionId === sessionId) {
        pending.delete(id);
        entry.resolve({ action: "cancel" });
      }
    }
  };

  const cancelAll = () => {
    for (const [id, entry] of pending) {
      pending.delete(id);
      entry.resolve({ action: "cancel" });
    }
  };

  return { onElicitation, has, respond, cancelSession, cancelAll };
}
