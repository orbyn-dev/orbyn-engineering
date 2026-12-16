// Named ACP registry flavors (Copilot, Devin, OpenCode, Kimi) and generic ACP v2 subagent sessions.

export { extractAcpSubagentSessionEvent, makeKimiPromptOutcomeWatch } from "./kimiWatch.mjs";

const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
const trimmed = (value) => (typeof value === "string" && value.trim().length > 0 ? value.trim() : undefined);

// ---------------------------------------------------------------------------------------------
// Copilot ACP
// ---------------------------------------------------------------------------------------------

const COPILOT_META_KEY = "github.com/copilot";
export const COPILOT_SESSION_EVENT = "github.com/copilot/sessionEvent";

export const COPILOT_CLIENT_CAPABILITIES_META = Object.freeze({
  [COPILOT_META_KEY]: Object.freeze({
    events: Object.freeze([
      "subagent.started",
      "subagent.completed",
      "subagent.failed",
      "assistant.message_delta",
      "assistant.reasoning_delta",
      "session.compaction_complete",
      "assistant.turn_start",
      "assistant.idle",
      "tool.execution_start",
    ]),
  }),
});

const COPILOT_LOST_SESSION_MARKERS = [
  "session event delivery failed: session not found: ",
  "session lock unavailable during is_session_generation_current: acquisition timed out",
];
const COPILOT_SEARCH_TOOLS = new Set(["glob", "grep", "rg"]);
const copilotChildSessionId = (taskToolCallId) => `copilot-task:${taskToolCallId}`;

export function isCopilotLostSessionError(error) {
  if (!isRecord(error) || error.code !== -32603) return false;
  if (error.method !== undefined && error.method !== "session/prompt") return false;
  const candidates = [error.errorMessage, error.message, isRecord(error.data) ? error.data.details : undefined];
  return candidates.some(
    (entry) => typeof entry === "string" && COPILOT_LOST_SESSION_MARKERS.some((marker) => entry.includes(marker)),
  );
}

function copilotToolIdentity(data) {
  const server = typeof data.mcpServerName === "string" ? data.mcpServerName.trim() : "";
  const tool = typeof data.mcpToolName === "string" ? data.mcpToolName.trim() : "";
  if (server.length > 0 && tool.length > 0) return { kind: "mcp", server, tool };
  return typeof data.toolName === "string" && COPILOT_SEARCH_TOOLS.has(data.toolName) ? { kind: "search" } : undefined;
}

export function makeCopilotSubagentRouting() {
  const sessions = new Map();
  const stateOf = (sessionId) => {
    let current = sessions.get(sessionId);
    if (current === undefined) {
      current = { delta: undefined, taskByAgentId: new Map(), toolIdentityByCallId: new Map() };
      sessions.set(sessionId, current);
    }
    return current;
  };
  const releaseIfEmpty = (sessionId, current) => {
    if (current.delta === undefined && current.taskByAgentId.size === 0 && current.toolIdentityByCallId.size === 0) {
      sessions.delete(sessionId);
    }
  };

  const handleSessionEvent = (event, callbacks = {}) => {
    if (!isRecord(event) || typeof event.sessionId !== "string" || typeof event.type !== "string") return;
    const data = isRecord(event.data) ? event.data : {};
    const agentId = typeof event.agentId === "string" ? event.agentId : undefined;
    switch (event.type) {
      case "assistant.message_delta":
      case "assistant.reasoning_delta": {
        if (typeof data.deltaContent !== "string") return;
        const current = stateOf(event.sessionId);
        const task =
          typeof data.parentToolCallId === "string"
            ? data.parentToolCallId
            : agentId === undefined
              ? undefined
              : current.taskByAgentId.get(agentId);
        current.delta = { kind: event.type, text: data.deltaContent, ...(task === undefined ? {} : { task }) };
        return;
      }
      case "subagent.started": {
        if (agentId !== undefined && typeof data.toolCallId === "string") {
          stateOf(event.sessionId).taskByAgentId.set(agentId, data.toolCallId);
        }
        return;
      }
      case "tool.execution_start": {
        const identity = copilotToolIdentity(data);
        if (identity !== undefined && typeof data.toolCallId === "string") {
          stateOf(event.sessionId).toolIdentityByCallId.set(data.toolCallId, identity);
        }
        return;
      }
      case "subagent.completed":
      case "subagent.failed": {
        const current = sessions.get(event.sessionId);
        if (current !== undefined && agentId !== undefined) {
          current.taskByAgentId.delete(agentId);
          releaseIfEmpty(event.sessionId, current);
        }
        if (typeof data.toolCallId !== "string") return;
        callbacks.finishSubagent?.({
          sessionId: event.sessionId,
          childSessionId: copilotChildSessionId(data.toolCallId),
          status: event.type === "subagent.failed" ? "failed" : "completed",
          result: typeof data.error === "string" ? data.error : null,
        });
        return;
      }
      case "session.compaction_complete": {
        if (
          agentId !== undefined ||
          data.success !== true ||
          (data.outcome !== undefined && data.outcome !== "applied")
        ) {
          return;
        }
        callbacks.markSessionCompacted?.(event.sessionId);
        return;
      }
      case "assistant.turn_start":
      case "assistant.idle": {
        if (agentId !== undefined || data.aborted === true) return;
        callbacks.reportForegroundWork?.({
          sessionId: event.sessionId,
          state: event.type === "assistant.idle" ? "idle" : "running",
        });
        return;
      }
      default:
        return;
    }
  };

  const normalizeSessionUpdate = (notification) => {
    if (!isRecord(notification) || !isRecord(notification.update)) return notification;
    const update = notification.update;
    const current = sessions.get(notification.sessionId);
    if (current === undefined) return notification;
    let task;
    let normalized = notification;
    if (update.sessionUpdate === "agent_message_chunk" || update.sessionUpdate === "agent_thought_chunk") {
      const delta = current.delta;
      current.delta = undefined;
      releaseIfEmpty(notification.sessionId, current);
      const kind = update.sessionUpdate === "agent_message_chunk" ? "assistant.message_delta" : "assistant.reasoning_delta";
      if (delta?.kind === kind && update.content?.type === "text" && update.content?.text === delta.text) {
        task = delta.task;
      }
    } else if (update.sessionUpdate === "tool_call" || update.sessionUpdate === "tool_call_update") {
      const metaCopilot = isRecord(update._meta) ? update._meta[COPILOT_META_KEY] : undefined;
      const agentId = isRecord(metaCopilot) ? metaCopilot.agentId : undefined;
      task = typeof agentId === "string" ? current.taskByAgentId.get(agentId) : undefined;
      const identity = current.toolIdentityByCallId.get(update.toolCallId);
      if (identity !== undefined) {
        if (update.status === "completed" || update.status === "failed") {
          current.toolIdentityByCallId.delete(update.toolCallId);
          releaseIfEmpty(notification.sessionId, current);
        }
        normalized = {
          ...notification,
          update:
            identity.kind === "search"
              ? { ...update, kind: "search" }
              : {
                  ...update,
                  _meta: { ...(isRecord(update._meta) ? update._meta : {}), serverId: identity.server, toolName: identity.tool },
                },
        };
      }
    }
    return task === undefined ? normalized : { ...normalized, sessionId: copilotChildSessionId(task) };
  };

  return { handleSessionEvent, normalizeSessionUpdate };
}

export function extractCopilotSubagentUpdate(tool) {
  if (!isRecord(tool) || typeof tool.toolCallId !== "string") return undefined;
  const rawInput = isRecord(tool.rawInput) ? tool.rawInput : isRecord(tool.data?.rawInput) ? tool.data.rawInput : undefined;
  if (typeof rawInput?.agent_type !== "string" || typeof rawInput.prompt !== "string") return undefined;
  const rawOutput = isRecord(tool.rawOutput) ? tool.rawOutput : isRecord(tool.data?.rawOutput) ? tool.data.rawOutput : undefined;
  const output = rawOutput?.content;
  const background = rawInput.mode === "background";
  const status =
    tool.status === "failed"
      ? "failed"
      : tool.status === "completed" && !background
        ? "completed"
        : "running";
  return {
    nativeTaskId: tool.toolCallId,
    childSessionId: copilotChildSessionId(tool.toolCallId),
    prompt: rawInput.prompt,
    title: typeof rawInput.description === "string" ? rawInput.description : null,
    model: typeof rawInput.model === "string" ? rawInput.model : null,
    status,
    result: status !== "running" && typeof output === "string" ? output : null,
  };
}

// ---------------------------------------------------------------------------------------------
// Devin ACP
// ---------------------------------------------------------------------------------------------

export const DEVIN_CLIENT_CAPABILITIES_META = Object.freeze({
  "cognition.ai/subagentSupport": true,
});

const SKILL_TRAILING_PUNCTUATION = `*~.,;:!?…)]}"'’”»`;
const SKILL_TRAILING_END = String.raw`\s|$`;
const SKILL_TRAILING_BOUNDARY = String.raw`(?=${SKILL_TRAILING_END}|[${SKILL_TRAILING_PUNCTUATION.replace("]", "\\]")}]+(?=${SKILL_TRAILING_END}))`;
const AMOUNT = String.raw`[0-9][0-9_]*(?:[kK]|[mMbBtT]n?|[eE][0-9]+)?`;
const DEVIN_SKILL_MENTION_PATTERN = new RegExp(
  String.raw`((?:^|\s)[*~]*)\p{Sc}(?!${AMOUNT}(?:-${AMOUNT})?(?![a-zA-Z0-9_-]|:[a-zA-Z0-9_-]))(?=[a-zA-Z0-9:_-]*[a-zA-Z])([a-zA-Z0-9][a-zA-Z0-9_-]*(?::[a-zA-Z0-9_-]+)*)${SKILL_TRAILING_BOUNDARY}`,
  "gu",
);

export function normalizeDevinSessionUpdate(notification) {
  if (!isRecord(notification) || !isRecord(notification.update)) return notification;
  const update = notification.update;
  const meta = isRecord(update._meta) ? update._meta : undefined;
  const subagentCtx = isRecord(meta?.["cognition.ai/subagent_context"]) ? meta["cognition.ai/subagent_context"] : undefined;
  const parentAgentId = subagentCtx?.parentAgentId;
  const routed =
    typeof parentAgentId === "string" && parentAgentId !== "root"
      ? { ...notification, sessionId: parentAgentId }
      : notification;
  const messageId = meta?.["cognition.ai/streamingMessageId"];
  if (
    (update.sessionUpdate === "agent_message_chunk" || update.sessionUpdate === "agent_thought_chunk") &&
    typeof messageId === "string"
  ) {
    return { ...routed, update: { ...update, messageId } };
  }
  return routed;
}

export function normalizeDevinToolCall(tool) {
  if (!isRecord(tool)) return tool;
  const meta = isRecord(tool._meta) ? tool._meta : isRecord(tool.data?.meta) ? tool.data.meta : undefined;
  const name = meta?.["cognition.ai/inferenceToolName"];
  return typeof name === "string" && (!tool.title || tool.title === "Tool") ? { ...tool, title: name } : tool;
}

export function extractDevinSubagentUpdate(tool) {
  if (!isRecord(tool)) return undefined;
  const meta = isRecord(tool._meta) ? tool._meta : isRecord(tool.data?.meta) ? tool.data.meta : undefined;
  const completed = isRecord(meta?.["cognition.ai/subagent_completed"]) ? meta["cognition.ai/subagent_completed"] : undefined;
  const started = isRecord(meta?.["cognition.ai/subagent_started"]) ? meta["cognition.ai/subagent_started"] : undefined;
  const data = completed ?? started;
  if (typeof data?.agentId !== "string") return undefined;
  return {
    nativeTaskId: data.agentId,
    childSessionId: data.agentId,
    prompt: typeof started?.task === "string" ? started.task : "",
    title: typeof started?.title === "string" ? started.title : null,
    model: typeof started?.model === "string" ? started.model : null,
    status: completed ? (completed.success === false ? "failed" : "completed") : "running",
    result: typeof completed?.summary === "string" ? completed.summary : null,
  };
}

export function rewriteDevinSkillMentions(text, skillNames) {
  if (typeof text !== "string" || !(skillNames instanceof Set) || skillNames.size === 0) return text;
  return text.replace(DEVIN_SKILL_MENTION_PATTERN, (match, prefix, name) =>
    skillNames.has(name) ? `${prefix}/${name}` : match,
  );
}

export function devinAnswerablePermissionOptions(request) {
  const options = Array.isArray(request) ? request : Array.isArray(request?.options) ? request.options : [];
  return options.filter((option) => typeof option?.optionId !== "string" || option.optionId.trim() !== "plan_bypass");
}

// ---------------------------------------------------------------------------------------------
// OpenCode ACP
// ---------------------------------------------------------------------------------------------

const OPENCODE_QUESTION_ID = /^q\d+$/;
const OPENCODE_COMPANION_SUFFIX = "_custom";
const OPENCODE_ATTACHMENT_RE = /^\n\nAttached (?:image|file) "(?:\\.|[^"\\\r\n])*": "/;

function isOpenCodeChoice(option) {
  return (
    isRecord(option) &&
    typeof option.const === "string" &&
    trimmed(option.title) !== undefined &&
    (option.description === undefined || typeof option.description === "string")
  );
}

function isOpenCodeCustomCompanion(field) {
  return (
    isRecord(field) &&
    field.type === "string" &&
    (field.description === "Type your own answer" || field.description === "Add your own answer")
  );
}

function splitOpenCodeAttachments(value) {
  const marker = value.indexOf("\n\n");
  if (marker < 0) return undefined;
  const suffix = value.slice(marker);
  if (!OPENCODE_ATTACHMENT_RE.test(suffix)) return undefined;
  return { prefix: value.slice(0, marker), suffix };
}

export function extractOpenCodeElicitationForm(request) {
  if (request?.mode !== "form" || !isRecord(request.requestedSchema) || !isRecord(request.requestedSchema.properties)) {
    return undefined;
  }
  const { properties } = request.requestedSchema;
  const questions = [];
  const withCompanion = new Set();
  let choices = 0;

  for (const [id, field] of Object.entries(properties)) {
    if (!OPENCODE_QUESTION_ID.test(id)) {
      const owner = id.endsWith(OPENCODE_COMPANION_SUFFIX) ? id.slice(0, -OPENCODE_COMPANION_SUFFIX.length) : undefined;
      if (owner === undefined || !OPENCODE_QUESTION_ID.test(owner) || !Object.hasOwn(properties, owner)) {
        return undefined;
      }
      continue;
    }
    const companion = properties[`${id}${OPENCODE_COMPANION_SUFFIX}`];
    const hasCompanion = companion !== undefined;
    if (hasCompanion && !isOpenCodeCustomCompanion(companion)) return undefined;
    if (!isRecord(field) || field.type !== "string" || trimmed(field.title) === undefined) return undefined;
    if (field.description !== undefined && typeof field.description !== "string") return undefined;

    const fieldChoices =
      Array.isArray(field.oneOf) && field.oneOf.every(isOpenCodeChoice) ? field.oneOf : undefined;
    if (
      fieldChoices === undefined &&
      ("enum" in field || "oneOf" in field || "anyOf" in field || "items" in field)
    ) {
      return undefined;
    }
    const options = (fieldChoices ?? []).map((option) => ({
      label: trimmed(option.title),
      description: trimmed(option.description) ?? trimmed(option.title),
      value: option.const,
    }));
    if (options.length > 0) choices += 1;
    if (hasCompanion) withCompanion.add(id);
    questions.push({
      id,
      header: trimmed(field.title),
      question: trimmed(field.description) ?? trimmed(field.title),
      options,
      allowCustomAnswer: hasCompanion || options.length === 0,
    });
  }

  if (choices === 0) return undefined;
  return {
    questions,
    respond: (answers) => {
      const content = {};
      for (const question of questions) {
        const answer = Object.hasOwn(answers, question.id) ? answers[question.id] : undefined;
        if (answer === undefined) continue;
        if (typeof answer !== "string") return { action: "cancel" };
        const companionId = `${question.id}${OPENCODE_COMPANION_SUFFIX}`;
        const exact = question.options.find((option) => option.value === answer);
        if (exact !== undefined) {
          content[question.id] = answer;
          continue;
        }
        if (answer.trim().length === 0) return { action: "cancel" };
        const split = splitOpenCodeAttachments(answer);
        const attached = split === undefined ? undefined : question.options.find((option) => option.value === split.prefix);
        if (withCompanion.has(question.id)) {
          if (attached !== undefined && split !== undefined) {
            content[question.id] = split.prefix;
            content[companionId] = `${attached.label}${split.suffix}`;
          } else {
            content[companionId] = answer;
          }
        } else if (question.options.length === 0) {
          content[question.id] = answer;
        } else {
          return { action: "cancel" };
        }
      }
      return { action: "accept", content };
    },
  };
}

