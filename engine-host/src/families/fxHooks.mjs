// FX-specific ACP hooks: native prompt steering, cancellation detection, and subagent projection.

const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
const trimmed = (value) => (typeof value === "string" && value.trim().length > 0 ? value.trim() : undefined);

/** `_meta` marker sent on a `session/prompt` to steer a running fx 0.0.18+ turn. */
export const FX_STEER_PROMPT_META = Object.freeze({
  fx: Object.freeze({ steer: true }),
});

/** True when `initialize` advertises fx's native prompt-based steering capability. */
export function fxSteersWithPrompt(init) {
  return init?.agentCapabilities?._meta?.fx?.steering === true;
}

const FX_CANCELLED_PATTERN = /cancel(?:l)?ed|interrupted/i;
const FX_EXACT_CANCELLED = /^Cancelled\.?$/;
const FX_JSON_ERROR_PREFIX = /^\s*\{\s*"error"\s*:/;
const FX_CLIPPED_SUBAGENT_OUTCOME = /^\{"ok":(true|false),"result":"((?:[^"\\]|\\.)*)/;
const TRAILING_INCOMPLETE_UNICODE = /\\u[0-9a-fA-F]{0,3}$/;

function hasCancelledDetail(value, depth = 0) {
  if (depth > 3 || value === undefined || value === null) return false;
  if (typeof value === "string") return FX_CANCELLED_PATTERN.test(value);
  if (!isRecord(value)) return false;
  if (value.cancelled === true || value.interrupted === true) return true;
  if (value.code === -32800) return true;
  for (const key of ["status", "reason", "message", "error", "code"]) {
    if (hasCancelledDetail(value[key], depth + 1)) return true;
  }
  return false;
}

function extractContentTexts(content) {
  if (!Array.isArray(content)) return [];
  return content.map((item) => (isRecord(item) && isRecord(item.content) && typeof item.content.text === "string" ? item.content.text : undefined));
}

function parseJsonObject(text) {
  if (typeof text !== "string") return undefined;
  try {
    const parsed = JSON.parse(text);
    return isRecord(parsed) ? parsed : undefined;
  } catch {
    return undefined;
  }
}

function parseFxToolError(text) {
  const parsed = parseJsonObject(text);
  if (!isRecord(parsed?.error)) return undefined;
  return parsed.error;
}

function isCancelledFxErrorJson(text) {
  const error = parseFxToolError(text);
  if (error === undefined) return false;
  return error.code === "Cancelled" || (isRecord(error.details) && error.details.error === "Cancelled");
}

function isIndeterminateCommandResult(update) {
  const result = isRecord(update.command_result) ? update.command_result : undefined;
  return (
    result !== undefined &&
    result.exit_code === null &&
    result.signal === null &&
    result.timed_out === false &&
    result.termination_indeterminate === true
  );
}

/**
 * True when an fx tool_call / tool_call_update represents cancellation despite reporting `failed`
 * (including fx's `Cancelled` text/JSON envelope and indeterminate `command_result` termination).
 */
export function isFxToolCallCancelled(update) {
  if (!isRecord(update)) return false;
  if (update.sessionUpdate !== undefined && update.sessionUpdate !== "tool_call" && update.sessionUpdate !== "tool_call_update") {
    return false;
  }
  if (update.status === "cancelled") return true;
  if (update.status !== undefined && update.status !== "failed") return false;
  if (hasCancelledDetail(update.rawOutput) || hasCancelledDetail(update.error)) return true;

  const texts = extractContentTexts(update.content);
  const firstText = texts[0];
  if (firstText !== undefined && (FX_EXACT_CANCELLED.test(firstText) || isCancelledFxErrorJson(firstText))) {
    return true;
  }
  if (isIndeterminateCommandResult(update)) {
    return texts.every((entry) => entry === undefined || !FX_JSON_ERROR_PREFIX.test(entry));
  }
  return false;
}

/**
 * Parses an fx subagent tool result (`{"ok": boolean, "result": string | null}`).
 * fx clips tool results to 199 bytes, so a truncated JSON string is recovered by decoding the
 * longest valid prefix (stripping any trailing incomplete `\uXXXX` escape) and appending `"…"`.
 */
export function fxSubagentOutcome(text) {
  if (typeof text !== "string") return undefined;
  const parsed = parseJsonObject(text);
  if (parsed !== undefined && typeof parsed.ok === "boolean" && (parsed.result === null || typeof parsed.result === "string")) {
    return { ok: parsed.ok, result: parsed.result };
  }
  const clipped = FX_CLIPPED_SUBAGENT_OUTCOME.exec(text);
  if (clipped === null) return undefined;
  const fragment = clipped[2] ?? "";
  let prefix;
  try {
    const decoded = JSON.parse(`"${fragment}"`);
    if (typeof decoded === "string") prefix = decoded;
  } catch {
    try {
      const decoded = JSON.parse(`"${fragment.replace(TRAILING_INCOMPLETE_UNICODE, "")}"`);
      if (typeof decoded === "string") prefix = decoded;
    } catch {
      prefix = undefined;
    }
  }
  const cut = text[clipped[0].length] !== '"';
  return {
    ok: clipped[1] === "true",
    result: prefix !== undefined ? `${prefix}${cut ? "…" : ""}` : null,
  };
}

function isFxSubagentTool(tool) {
  if (!isRecord(tool)) return false;
  return (
    trimmed(tool.name) === "subagent" ||
    trimmed(tool.title) === "subagent" ||
    trimmed(tool._meta?.toolName) === "subagent" ||
    trimmed(tool._meta?.tool_name) === "subagent"
  );
}

function parseFxSubagentInput(rawInput) {
  if (!isRecord(rawInput)) return undefined;
  // fx 0.0.14 wraps arguments in `request`; later fx sends them flat.
  const request = isRecord(rawInput.request) ? rawInput.request : rawInput;
  const model = trimmed(request.model);
  if (request.action === "run" && typeof request.task === "string") {
    return { action: "run", task: request.task, ...(model === undefined ? {} : { model }) };
  }
  if (request.action === "message" && typeof request.agent === "string" && typeof request.message === "string") {
    return { action: "message", agent: request.agent, message: request.message, ...(model === undefined ? {} : { model }) };
  }
  return undefined;
}

/** Extracts normalized subagent metadata and outcome from a tracked fx `subagent` tool call. */
export function extractFxSubagentUpdate(trackedTool) {
  if (!isFxSubagentTool(trackedTool)) return undefined;
  const request = parseFxSubagentInput(trackedTool.rawInput);
  if (request === undefined) return undefined;
  const firstText = extractContentTexts(trackedTool.content)[0];
  const outcome = firstText === undefined ? undefined : fxSubagentOutcome(firstText);
  const failure = firstText === undefined ? undefined : parseFxToolError(firstText);
  const status =
    trackedTool.status === "cancelled"
      ? "cancelled"
      : trackedTool.status === "completed"
        ? outcome?.ok === false
          ? "failed"
          : "completed"
        : trackedTool.status === "failed"
          ? "failed"
          : "running";
  const result =
    status === "running"
      ? null
      : (outcome?.result ??
        (isRecord(failure?.details) && typeof failure.details.error === "string" ? failure.details.error : undefined) ??
        (typeof failure?.message === "string" ? failure.message : undefined) ??
        (typeof failure?.code === "string" ? failure.code : undefined) ??
        firstText ??
        null);
  return {
    nativeTaskId: trackedTool.toolCallId,
    childSessionId: null,
    action: request.action,
    prompt: request.action === "run" ? request.task : request.message,
    title: request.action === "message" ? request.agent : null,
    model: request.model ?? null,
    status,
    result,
  };
}

/**
 * Projects an fx `subagent` tool_call / tool_call_update so downstream consumers see normalized
 * `rawInput`, `_meta` (`agentName`, `model`, `fxSubagent`), `ok: false -> failed`, and clean
 * recovered `content` text on terminal updates.
 */
export function projectFxSubagentUpdate(trackedTool, update) {
  const extracted = extractFxSubagentUpdate(trackedTool);
  if (extracted === undefined) return update;
  const request = parseFxSubagentInput(trackedTool.rawInput);
  const next = { ...update };
  if (next.kind === undefined) next.kind = "subagent";
  if (next.status === "completed" && extracted.status === "failed") {
    next.status = "failed";
  }
  if (request !== undefined && (update.rawInput !== undefined || update.sessionUpdate === "tool_call")) {
    next.rawInput = {
      ...request,
      ...(extracted.title !== null ? { agentName: extracted.title } : {}),
    };
  }
  const existingMeta = isRecord(update._meta) ? update._meta : {};
  next._meta = {
    ...existingMeta,
    ...(extracted.title !== null ? { agentName: extracted.title } : {}),
    ...(extracted.model !== null ? { model: extracted.model } : {}),
    fxSubagent: extracted,
  };
  const terminal = next.status === "completed" || next.status === "failed" || next.status === "cancelled";
  if (terminal && typeof extracted.result === "string") {
    next.content = [{ type: "content", content: { type: "text", text: extracted.result } }];
  }
  return next;
}
