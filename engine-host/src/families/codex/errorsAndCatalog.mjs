export const SDK_VERSION = "0.156.1"; // the app-server version the T3 recordings were made with
export const CLIENT_NAME = "Orbyn";
export const APP_SERVER_ARGS = ["app-server", "-c", "thread_unload_delay_secs=0"];
export const START_TIMEOUT_MS = 20_000;
export const REQUEST_TIMEOUT_MS = 60_000;
export const WAKE_GRACE_MS = 5_000;
export const HOLD_LIMIT_MS = 30 * 60_000;
export const ASK_POLICY = "on-request";
export const READ_ONLY = "read-only";
export const WORKSPACE_WRITE = "workspace-write";
export const APPROVAL_METHODS = new Set([
  "item/commandExecution/requestApproval",
  "item/fileChange/requestApproval",
  "item/permissions/requestApproval",
  "applyPatchApproval",
  "execCommandApproval",
  "mcpServer/elicitation/request",
]);

export const owned = new WeakSet();
export const hostError = (name, message, kind, cause) => {
  const error = Object.assign(new Error(message, cause ? { cause } : undefined), { name, kind });
  owned.add(error);
  return error;
};

// T3 CodexManagedErrors: ChatGPT subscription-sharing failures arrive as codes or prose, and the
// usage-limit ones are retryable limits rather than engine failures.
const MANAGED_ERRORS = {
  invalid_encrypted_content: "Codex could not verify this session's encrypted conversation history. Send another message to continue in a fresh session with the visible conversation history.",
  subscription_sharing_v2_user_not_eligible: "ChatGPT sharing is unavailable for this account or workspace. Use another provider or check its sharing policy.",
  subscription_sharing_usage_limit_exceeded: "Your ChatGPT usage limit was reached. Check ChatGPT Usage settings for your available allowance.",
  subscription_sharing_workplace_individual_usage_limit_exceeded: "You reached your workspace's limit for using ChatGPT in other apps. Ask your workspace admin to increase it.",
  subscription_sharing_usage_unavailable: "ChatGPT usage is temporarily unavailable. Try again shortly.",
  subscription_sharing_unsupported_capability: "Codex used a feature that ChatGPT sharing does not support. Use another provider for this request.",
  subscription_sharing_v2_client_not_enabled: "This app is not enabled for this ChatGPT connection. Use your existing CLI or another provider.",
  subscription_sharing_v2_route_not_supported: "ChatGPT does not support this request route.",
  subscription_sharing_v2_invalid_user: "ChatGPT could not validate this connection. Check the selected account and sharing permissions.",
  subscription_sharing_v2_user_unavailable: "ChatGPT is temporarily unavailable. Try again shortly.",
  chatpass_v2_scope_not_authorized: "This ChatGPT grant does not authorize the request. Check the connection's sharing permissions.",
  chatpass_v2_invalid_authorization_context: "ChatGPT could not authorize this connection. Check the client and sharing permissions.",
};
const MANAGED_USAGE_LIMITS = new Set(["subscription_sharing_usage_limit_exceeded", "subscription_sharing_workplace_individual_usage_limit_exceeded"]);
const MANAGED_ALIASES = {
  subscription_sharing_user_not_eligible: "subscription_sharing_v2_user_not_eligible",
  subscription_sharing_route_not_supported: "subscription_sharing_v2_route_not_supported",
  subscription_sharing_invalid_user: "subscription_sharing_v2_invalid_user",
  subscription_sharing_user_unavailable: "subscription_sharing_v2_user_unavailable",
};

function classifyManagedError(text) {
  const code = Object.keys(MANAGED_ERRORS).find((candidate) => text.includes(candidate));
  const aliased = code === undefined ? Object.keys(MANAGED_ALIASES).find((candidate) => text.includes(candidate)) : undefined;
  const resolved = code ?? (aliased === undefined ? undefined : MANAGED_ALIASES[aliased]);
  if (resolved !== undefined) return { code: resolved, message: MANAGED_ERRORS[resolved], usageLimit: MANAGED_USAGE_LIMITS.has(resolved) };
  if (text.includes("has reached their Subscription Sharing usage limit")) {
    return { code: "subscription_sharing_usage_limit_exceeded", message: MANAGED_ERRORS.subscription_sharing_usage_limit_exceeded, usageLimit: true };
  }
  return undefined;
}

const AUTH = /not logged in|log ?in|unauthori[sz]ed|authentication|sign in|api key|\b401\b/i;
const LIMIT = /rate.?limit|usage limit|quota|too many requests|\b429\b|insufficient_quota/i;
const NETWORK = /econnreset|econnrefused|enotfound|etimedout|socket hang up|fetch failed|network|disconnected|responseStream/i;
const OVERLOAD = /overload|too many|unavailable|\b50[234]\b|\b529\b/i;
const SESSION_LOST = /thread not found|session not found|no rollout|not loaded|unknown thread|thread .* (?:gone|missing)/i;

/** Maps any error crossing the Codex client to the protocol's closed `kind` set. */
export function mapCodexError(cause, fallback = "engine") {
  if (owned.has(cause)) return cause;
  const name = cause?.name ?? "Error";
  const text = String(cause?.message ?? cause);
  const code = cause?.code;
  let kind = fallback;
  let reason;
  if (code === "ENOENT") return hostError("CodexNotFound", "Codex is not installed or not on PATH.", "engine", cause);
  const managed = classifyManagedError(text);
  if (managed) {
    const error = hostError("CodexManagedError", managed.message, managed.usageLimit ? "rate_limit" : "engine");
    error.code = managed.code;
    return error;
  }
  if (name === "CodexProcessExitedError") kind = "engine";
  else if (name === "CodexTransportError" || name === "CodexTimeout") kind = "network";
  else if (SESSION_LOST.test(text)) kind = "session_lost";
  else if (AUTH.test(text) || code === 401) kind = "auth";
  else if (LIMIT.test(text) || code === 429) kind = "rate_limit";
  else if (OVERLOAD.test(text) || code === -32001) kind = "network";
  else if (NETWORK.test(text) || code === "ECONNRESET") kind = "network";
  else if (code === -32601 || /method not found/i.test(text)) kind = "unsupported";
  else if (code === -32600 || code === -32602 || /invalid (?:params|request|payload)/i.test(text)) kind = "invalid_request";
  else if (/refus(?:ed|al)|rejected/i.test(text)) {
    kind = "engine";
    reason = "refused";
  } else if (/max(?:imum)? turns/i.test(text)) {
    kind = "engine";
    reason = "maxTurns";
  }
  const error = Object.assign(new Error(text), {
    name,
    kind,
    ...(typeof code === "number" ? { code } : {}),
    ...(reason ? { reason } : {}),
  });
  owned.add(error);
  return error;
}

const RESET_TEXT = /[Tt]ry again at (?:([A-Z][a-z]{2}) (\d{1,2})(?:st|nd|rd|th), (\d{4}) )?(\d{1,2}):(\d{2}) ([AP]M)\./;
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** Codex prints a rate limit's reset in its own local time ("Try again at 3:37 PM."). */
function codexMessageResetAt(message, now = new Date()) {
  if (typeof message !== "string") return undefined;
  const match = RESET_TEXT.exec(message);
  if (!match) return undefined;
  const [, month, day, year, hour, minute, meridiem] = match;
  const monthIndex = month === undefined ? undefined : MONTHS.indexOf(month);
  if (monthIndex === -1) return undefined;
  const date = new Date(
    monthIndex === undefined ? now.getFullYear() : Number(year),
    monthIndex === undefined ? now.getMonth() : monthIndex,
    monthIndex === undefined ? now.getDate() : Number(day),
    (Number(hour) % 12) + (meridiem === "PM" ? 12 : 0),
    Number(minute) + 1,
    0,
    0,
  );
  if (Number.isNaN(date.getTime()) || date.getTime() <= now.getTime()) return undefined;
  return Math.floor(date.getTime() / 1000);
}

function codexErrorInfo(value) {
  if (typeof value === "string") return { code: value };
  if (typeof value !== "object" || value === null) return {};
  const [code] = Object.keys(value);
  const detail = code === undefined ? undefined : value[code];
  const status = typeof detail === "object" && detail !== null && typeof detail.httpStatusCode === "number" ? detail.httpStatusCode : undefined;
  return { code, status };
}

/** The turn-level error, including Codex's structured `codexErrorInfo`, as a protocol kind. */
export function codexTurnError(native) {
  const message = native?.message ?? "Codex ended the turn with an error.";
  const { code, status } = codexErrorInfo(native?.codexErrorInfo);
  let error = mapCodexError(Object.assign(new Error(message), { name: "CodexTurnError" }));
  if (code === "usageLimitExceeded" || code === "rateLimitExceeded" || status === 429) {
    error = hostError("CodexTurnError", message, "rate_limit");
  } else if (code === "unauthorized" || code === "notLoggedIn" || status === 401) {
    error = hostError("CodexTurnError", message, "auth");
  } else if (typeof status === "number" && status >= 500) {
    error = hostError("CodexTurnError", message, "network");
  } else if (typeof status === "number" && status >= 400) {
    error = hostError("CodexTurnError", message, "invalid_request");
  } else if (code !== undefined && /connection|disconnected|failed/i.test(code)) {
    error = hostError("CodexTurnError", message, "network");
  }
  if (error.kind === "rate_limit") {
    const resetsAt = typeof native?.resetsAt === "number" ? native.resetsAt : codexMessageResetAt(message);
    if (resetsAt !== undefined) error.resetsAt = resetsAt;
  }
  if (/max(?:imum)? turns/i.test(message)) error.reason = "maxTurns";
  return error;
}

export const retryFor = (error) => {
  if (error.kind === "rate_limit") {
    const seconds = error.resetsAt;
    return { why: "rate_limit", ...(typeof seconds === "number" && seconds > 0 ? { resetsAt: seconds } : {}) };
  }
  if (error.kind === "network") return { why: OVERLOAD.test(error.message) ? "overloaded" : "network" };
  return undefined;
};

const finite = (number) => typeof number === "number" && Number.isFinite(number);
const clampPercent = (number) => Math.min(100, Math.max(0, number));

function reasoningEffortLabel(effort) {
  return { none: "None", minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra High", max: "Max", ultra: "Ultra" }[effort] ?? effort;
}

export function formatCodexModelName(name) {
  return name.replace(/^gpt/i, "GPT").replace(/-([a-z])/g, (_, letter) => `-${letter.toUpperCase()}`);
}

function codexDefaultReasoningEffortOverride(model) {
  return model === "gpt-6-astra" ? "medium" : undefined;
}

/** model/list as `{models}` in the host's model shape (muse's), one entry per Codex model. */
export function codexModels(response) {
  const data = Array.isArray(response) ? response : (response?.data ?? []);
  const seen = new Set();
  const models = [];
  for (const model of data) {
    if (!model || typeof model.model !== "string" || seen.has(model.model)) continue;
    seen.add(model.model);
    const preferred = codexDefaultReasoningEffortOverride(model.model) ?? model.defaultReasoningEffort;
    const efforts = (Array.isArray(model.supportedReasoningEfforts) ? model.supportedReasoningEfforts : [])
      .map((option) => option?.reasoningEffort)
      .filter((effort) => typeof effort === "string")
      .map((effort) => ({ id: effort, label: reasoningEffortLabel(effort), ...(effort === preferred ? { isDefault: true } : {}) }));
    models.push({
      id: model.model,
      name: typeof model.displayName === "string" && model.displayName !== "" ? formatCodexModelName(model.displayName) : formatCodexModelName(model.model),
      isDefault: model.isDefault === true,
      efforts,
      ...(efforts.some((effort) => effort.isDefault) ? { defaultEffort: preferred } : {}),
    });
  }
  return { models };
}

export function codexPlanLabel(planType) {
  switch (planType) {
    case "free":
      return "ChatGPT Free Subscription";
    case "go":
      return "ChatGPT Go Subscription";
    case "plus":
      return "ChatGPT Plus Subscription";
    case "pro":
      return "ChatGPT Pro 200 Subscription";
    case "prolite":
      return "ChatGPT Pro 100 Subscription";
    case "promax":
      return "ChatGPT Pro 500 Subscription";
    case "self_serve_business_prolite":
      return "ChatGPT Business Premium Subscription";
    case "team":
    case "self_serve_business_usage_based":
    case "business":
      return "ChatGPT Business Subscription";
    case "ent26":
    case "enterprise_cbp_automation":
    case "enterprise_cbp_usage_based":
    case "enterprise":
      return "ChatGPT Enterprise Subscription";
    case "edu":
    case "edu_plus":
    case "edu_pro":
      return "ChatGPT Edu Subscription";
    case "unknown":
      return "ChatGPT Subscription";
    default:
      return undefined;
  }
}

const SESSION_MINS = 5 * 60;
const WEEK_MINS = 7 * 24 * 60;
const MONTH_MINS = 30 * 24 * 60;

function isoFromEpochSeconds(value) {
  if (!finite(value) || value <= 0) return undefined;
  const date = new Date(value * 1000);
  return Number.isNaN(date.getTime()) ? undefined : date.toISOString();
}

function kindForDuration(mins) {
  return mins >= MONTH_MINS ? "monthly" : mins >= WEEK_MINS ? "weekly" : "session";
}

const labelForKind = (kind) => (kind === "session" ? "Session" : kind === "weekly" ? "Weekly" : "Monthly");

function codexRateLimitsToWindows(snapshot) {
  if (!snapshot || (snapshot.limitId && snapshot.limitId !== "codex")) return [];
  const isMonthlyPlan = snapshot.planType === "free" || snapshot.planType === "go";
  const positions = [
    ["primary", snapshot.primary, isMonthlyPlan ? MONTH_MINS : SESSION_MINS],
    ["secondary", snapshot.secondary, WEEK_MINS],
  ];
  const windows = [];
  for (const [id, window, fallbackMins] of positions) {
    if (!window || !finite(window.usedPercent)) continue;
    const windowDurationMins = finite(window.windowDurationMins) ? window.windowDurationMins : fallbackMins;
    const kind = kindForDuration(windowDurationMins);
    const resetsAt = isoFromEpochSeconds(window.resetsAt);
    windows.push({ id, kind, label: labelForKind(kind), usedPercent: clampPercent(window.usedPercent), windowDurationMins, ...(resetsAt ? { resetsAt } : {}) });
  }
  if (snapshot.individualLimit && finite(snapshot.individualLimit.remainingPercent)) {
    const resetsAt = isoFromEpochSeconds(snapshot.individualLimit.resetsAt);
    windows.push({ id: "individual", kind: "monthly", label: "Monthly credit limit", usedPercent: clampPercent(100 - snapshot.individualLimit.remainingPercent), ...(resetsAt ? { resetsAt } : {}) });
  }
  return windows;
}

/** account/rateLimits/read as the host's `{checkedAt, windows, authLabel?}` limit shape. */
export function codexLimits(input) {
  const checkedAt = typeof input?.checkedAt === "string" ? input.checkedAt : new Date().toISOString();
  const byId = input?.rateLimitsByLimitId;
  const snapshot = byId?.codex ?? input?.rateLimits ?? input?.snapshot ?? input;
  const windows = codexRateLimitsToWindows(snapshot);
  const authLabel = codexPlanLabel(snapshot?.planType);
  return { checkedAt, windows, ...(authLabel ? { authLabel } : {}) };
}
