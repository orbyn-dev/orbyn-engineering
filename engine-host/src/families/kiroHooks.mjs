// Kiro-specific ACP hooks: client capabilities metadata, subagent normalization, early-cancel hold,
// permission presentation, and strict allow_once-only permission selection.

const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
const trimmed = (value) => (typeof value === "string" && value.trim().length > 0 ? value.trim() : undefined);
const kiroMeta = (value) => (isRecord(value?._meta) && isRecord(value._meta.kiro) ? value._meta.kiro : undefined);

/**
 * Kiro V3 loads user hooks only when the client opts in. `v2: true` instructs Kiro to execute
 * hooks itself rather than delegating `_kiro/hooks/*` requests to the client.
 */
export const KIRO_CLIENT_CAPABILITIES_META = Object.freeze({
  kiro: Object.freeze({
    hooks: Object.freeze({ enabled: true, v2: true }),
  }),
});

/** Hold bound before sending `session/cancel` when Kiro has not yet emitted prompt activity. */
export const KIRO_CANCEL_HOLD_MS = 2_000;

const PROMPT_ACTIVITY_UPDATES = new Set([
  "agent_message_chunk",
  "agent_message",
  "agent_thought_chunk",
  "agent_thought",
  "tool_call",
  "tool_call_update",
  "tool_call_content_chunk",
  "plan_update",
]);

/** True when an update proves Kiro has started executing the current prompt. */
export function isKiroPromptActivity(update) {
  if (!isRecord(update) || typeof update.sessionUpdate !== "string") return false;
  if (PROMPT_ACTIVITY_UPDATES.has(update.sessionUpdate)) return true;
  if (update.sessionUpdate === "session_info_update") {
    return kiroMeta(update)?.kind === "turn_start";
  }
  return false;
}

/**
 * Waits for Kiro prompt activity, run settlement, or `holdMs` before sending `session/cancel`,
 * preventing early cancels from being dropped before Kiro enters the turn.
 */
export async function waitForPromptActivity(run, holdMs = KIRO_CANCEL_HOLD_MS) {
  if (!run || run.done || run.promptStarted) return;
  let timer;
  try {
    const waiters = [];
    if (run.promptStartedPromise !== undefined) waiters.push(run.promptStartedPromise);
    if (run.settled !== undefined) waiters.push(run.settled);
    waiters.push(
      new Promise((resolve) => {
        timer = setTimeout(resolve, holdMs);
        timer.unref?.();
      }),
    );
    await Promise.race(waiters);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

function isKiroSubagentToolCall(toolCall) {
  if (!isRecord(toolCall)) return false;
  const kiro = kiroMeta(toolCall);
  return (
    kiro?.kind === "agent-subtask" ||
    trimmed(toolCall.title) === "invoke_sub_agent" ||
    trimmed(kiro?.toolId) === "invoke_sub_agent"
  );
}

/** Extracts normalized subagent metadata from a Kiro `invoke_sub_agent` / `agent-subtask` tool call. */
export function extractKiroSubagentUpdate(toolCall) {
  if (!isKiroSubagentToolCall(toolCall)) return undefined;
  const kiro = kiroMeta(toolCall);
  const agentSubtaskId = trimmed(kiro?.agentSubtaskId);
  const input = isRecord(toolCall.rawInput) ? toolCall.rawInput : undefined;
  const status =
    toolCall.status === "cancelled"
      ? "cancelled"
      : toolCall.status === "failed"
        ? "failed"
        : toolCall.status === "completed"
          ? "completed"
          : "running";
  return {
    nativeTaskId: toolCall.toolCallId,
    childSessionId: agentSubtaskId ?? null,
    prompt: trimmed(input?.prompt) ?? trimmed(toolCall.title) ?? "Kiro sub-agent",
    title: trimmed(input?.name) ?? null,
    model: null,
    status,
    result: typeof toolCall.rawOutput === "string" ? toolCall.rawOutput : null,
  };
}

/**
 * Normalizes Kiro session updates while preserving `_meta.kiro.agentSubtaskId` untouched.
 * Marks `agent-subtask` / `invoke_sub_agent` tool calls with `kind: "subagent"` so Rust's
 * `UpdateMapper` projects `subagent.activity`.
 */
export function normalizeKiroSessionUpdate(update) {
  if (!isRecord(update)) return update;
  if ((update.sessionUpdate === "tool_call" || update.sessionUpdate === "tool_call_update") && isKiroSubagentToolCall(update)) {
    return update.kind === "subagent" ? update : { ...update, kind: "subagent" };
  }
  return update;
}

function dedupeKiroFiles(entries) {
  const files = [];
  const seen = new Set();
  if (!Array.isArray(entries)) return files;
  for (const entry of entries) {
    const raw = typeof entry === "string" ? entry : isRecord(entry) ? entry.path : undefined;
    const path = trimmed(raw);
    if (path === undefined) continue;
    const normalized = path.startsWith("file://") ? path.slice("file://".length) : path;
    if (normalized === "" || seen.has(normalized)) continue;
    seen.add(normalized);
    files.push(normalized);
  }
  return files;
}

function hasStructuredPermissionDetail(params, toolCall) {
  if (params?.subject?.type === "command" && trimmed(params.subject.command) !== undefined) return true;
  if (isRecord(toolCall?.rawInput) && trimmed(toolCall.rawInput.command) !== undefined) return true;
  const kind = toolCall?.kind;
  if (kind === "read" || kind === "edit" || kind === "delete" || kind === "move") {
    if (Array.isArray(toolCall?.locations) && toolCall.locations.some((loc) => trimmed(loc?.path) !== undefined)) return true;
    if (isRecord(toolCall?.rawInput) && (trimmed(toolCall.rawInput.path) !== undefined || trimmed(toolCall.rawInput.file_path) !== undefined)) {
      return true;
    }
  }
  return false;
}

/**
 * Enriches Kiro permission requests for end-of-turn `turn_approval` cards (`_meta.kiro.files`)
 * and `_meta.kiro.consent.resource` prompts (`fs_write` -> `edit`/`file-change`,
 * `fs_read` -> `read`/`file-read`, fallback summary).
 */
export function presentKiroPermission(params, toolCall) {
  const kiro = kiroMeta(params) ?? kiroMeta(toolCall);
  if (kiro === undefined) return undefined;

  if (kiro.type === "turn_approval") {
    const files = dedupeKiroFiles(kiro.files);
    const prompt = files.length > 0 ? files.join("\n") : undefined;
    const nextToolCall = {
      ...(isRecord(toolCall) ? toolCall : {}),
      kind: "edit",
      ...(files.length > 0 ? { locations: files.map((path) => ({ path })) } : {}),
    };
    return {
      requestKind: "file-change",
      ...(files.length > 0 ? { files, prompt } : {}),
      toolCall: nextToolCall,
      input: {
        ...params,
        toolCall: nextToolCall,
        requestKind: "file-change",
        ...(files.length > 0 ? { files, prompt } : {}),
      },
    };
  }

  const consent = isRecord(kiro.consent) ? kiro.consent : undefined;
  const resource = trimmed(consent?.resource);
  if (resource === undefined) return undefined;
  const capability = trimmed(consent?.capability) ?? trimmed(kiro.toolId);
  const existingKind = trimmed(toolCall?.kind);
  const unknownKind = existingKind === undefined || existingKind === "other" || existingKind === "unknown";
  const mappedKind = capability === "fs_write" ? "edit" : capability === "fs_read" ? "read" : undefined;
  const requestKind = !unknownKind ? undefined : capability === "fs_write" ? "file-change" : capability === "fs_read" ? "file-read" : undefined;
  const effectiveKind = unknownKind && mappedKind !== undefined ? mappedKind : existingKind;
  const prompt = hasStructuredPermissionDetail(params, toolCall)
    ? undefined
    : requestKind === "file-read" || effectiveKind === "read"
      ? `Read ${resource}`
      : resource;
  if (requestKind === undefined && prompt === undefined) return undefined;
  const nextToolCall = {
    ...(isRecord(toolCall) ? toolCall : {}),
    ...(effectiveKind === undefined ? {} : { kind: effectiveKind }),
    ...(trimmed(toolCall?.title) === undefined && prompt !== undefined ? { title: prompt } : {}),
  };
  return {
    ...(requestKind === undefined ? {} : { requestKind }),
    ...(prompt === undefined ? {} : { prompt }),
    toolCall: nextToolCall,
    input: {
      ...params,
      toolCall: nextToolCall,
      ...(requestKind === undefined ? {} : { requestKind }),
      ...(prompt === undefined ? {} : { prompt }),
    },
  };
}

/**
 * Strict `allow_once`-only option selector for Kiro. NEVER selects `allow_always` (which persists a
 * workspace/global consent rule outside Orbyn's policy); fails closed to `undefined` (`cancelled`)
 * when only `allow_always` is offered.
 */
export function selectKiroPermissionOption(options, behavior) {
  const list = Array.isArray(options) ? options : [];
  const valid = (option) => isRecord(option) && trimmed(option.optionId) !== undefined;
  if (behavior === "allow") {
    return list.find((option) => option?.kind === "allow_once" && valid(option));
  }
  return list.find((option) => option?.kind === "reject_once" && valid(option));
}
