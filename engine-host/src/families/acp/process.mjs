import { spawn as nodeSpawn } from "node:child_process";
import { homedir } from "node:os";
import { createInterface } from "node:readline";
import { acpAgentHooks } from "../acpAgents.mjs";

/** The ACP protocol generation this host speaks; also the `hello.sdk.version` string. */
export const ACP_PROTOCOL_VERSION = 2;

export const START_TIMEOUT_MS = 20_000;
export const REQUEST_TIMEOUT_MS = 30_000;
export const CLOSE_REQUEST_TIMEOUT_MS = 2_000;
export const CANCEL_GRACE_MS = 5_000;
export const STEER_CANCEL_TIMEOUT_MS = 10_000;
export const STDERR_TAIL_MAX_CHARS = 4_096;
export const MAX_TRACKED_TOOL_CALLS = 256;

export const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
export const text = (value) => (typeof value === "string" && value.trim().length > 0 ? value.trim() : undefined);

export const owned = new WeakSet();
export const hostError = (name, message, kind, cause) => {
  const error = Object.assign(new Error(message, cause ? { cause } : undefined), { name, kind });
  owned.add(error);
  return error;
};

export function deleteEnvKey(env, name, { platform = process.platform, caseInsensitive = platform === "win32" } = {}) {
  if (!caseInsensitive) {
    delete env[name];
    return;
  }
  const target = name.toUpperCase();
  for (const candidate of Object.keys(env)) {
    if (candidate.toUpperCase() === target) delete env[candidate];
  }
}

/**
 * The args a session passes to the agent. Agents with `launchArgs` (Kiro's V3 flags) or
 * `launchArgsFor(command)` (Antigravity's `agy` subcommand) get them when the core leaves the
 * list empty; explicit args are the core's choice and are never replaced.
 */
export function acpAgentArgs(agent) {
  const args = Array.isArray(agent?.args) ? agent.args : [];
  if (args.length > 0) return args;
  const hooks = acpAgentHooks(agent?.id);
  const launchArgs = typeof hooks.launchArgsFor === "function" ? hooks.launchArgsFor(agent?.command) : hooks.launchArgs;
  if (Array.isArray(launchArgs) && launchArgs.length > 0) return [...launchArgs];
  return args;
}

/** The default child: a real process, one per open session. Tests inject a fake instead. */
export function spawnAcpAgent({ command, args, cwd, env }) {
  const child = nodeSpawn(command, args, { cwd, env, stdio: ["pipe", "pipe", "pipe"], windowsHide: true, shell: false });
  let exited = false;
  const exit = new Promise((resolve) => {
    child.on("exit", (code, signal) => {
      exited = true;
      resolve({ code, signal });
    });
    // A failed spawn (ENOENT) emits `error` and no `exit`; closing must not wait forever.
    child.on("error", () => {
      if (exited) return;
      exited = true;
      resolve({ code: null, signal: null });
    });
  });
  return {
    write(line) {
      child.stdin.write(line.endsWith("\n") ? line : `${line}\n`);
    },
    onLine(handler) {
      createInterface({ input: child.stdout }).on("line", handler);
    },
    onStderr(handler) {
      child.stderr.on("data", (chunk) => handler(String(chunk)));
    },
    onError(handler) {
      child.on("error", handler);
    },
    exited: exit,
    async close() {
      if (!exited) child.kill();
      const timer = setTimeout(() => {
        if (!exited) child.kill("SIGKILL");
      }, 2_000);
      timer.unref?.();
      const result = await Promise.race([exit, new Promise((resolve) => setTimeout(() => resolve({ code: null, signal: "SIGKILL" }), 3_000).unref?.())]);
      clearTimeout(timer);
      return result;
    },
  };
}

const ACP_STDERR_MAX_CHARS = STDERR_TAIL_MAX_CHARS;
const PAIRING_URL_PATTERN = /https?:\/\/[^\s]*\/pair#[^\s]*/gi;
const SIGN_IN_URL_PATTERN = /https?:\/\/accounts\.google\.com[^\s]*/gi;
const BEARER_TOKEN_PATTERN = /\bBearer\s+[A-Za-z0-9._\-+=/]+/gi;
const BASIC_AUTH_PATTERN = /\bAuthorization:\s*Basic\s+\S+/gi;
const API_KEY_HEADER_PATTERN = /\bx-api-key:\s*\S+/gi;
const SECRET_TOKEN_PATTERN = /\b(?:sk-[A-Za-z0-9][A-Za-z0-9_-]{7,}|ghp_[A-Za-z0-9]+|xox[a-zA-Z]-[A-Za-z0-9-]+)\b/g;

export const appendStderrTail = (current, chunk) => {
  const next = `${current}${chunk}`;
  return next.length <= ACP_STDERR_MAX_CHARS ? next : next.slice(-ACP_STDERR_MAX_CHARS);
};

/** T3 provider-acp/stderr.ts: what an error may say about what the agent printed on stderr. */
export function acpStderrExcerpt(textValue, homeDirectory = homedir(), environment = process.env) {
  let result = String(textValue ?? "").replaceAll("\0", "");
  const homes = [environment.HOME, environment.USERPROFILE, homeDirectory].filter((value) => typeof value === "string" && value.length > 1);
  for (const home of new Set(homes)) result = result.split(home).join("~");
  result = result
    .replace(PAIRING_URL_PATTERN, "[pairing-url]")
    .replace(SIGN_IN_URL_PATTERN, "[sign-in-url]")
    .replace(BEARER_TOKEN_PATTERN, "Bearer [redacted]")
    .replace(BASIC_AUTH_PATTERN, "Authorization: Basic [redacted]")
    .replace(API_KEY_HEADER_PATTERN, "x-api-key: [redacted]")
    .replace(SECRET_TOKEN_PATTERN, "[redacted]");
  // Never let stderr become the frame: a short excerpt only, and the callers add it only to a
  // process-exit error. It can hold prompt text, so tests assert that raw tokens never survive.
  return result.trim().slice(-512);
}

const AUTH = /not logged in|log ?in|sign ?in|unauthori[sz]ed|authentication|credential|api key/i;
const LIMIT = /rate.?limit|usage limit|quota|too many requests|429/i;
const OVERLOAD = /overload|temporarily unavailable|\b529\b|\b503\b/i;
const NETWORK = /\beconn\w*|\benotfound\b|\betimedout\b|\behostunreach\b|\benetunreach\b|provider\.transport|network|fetch failed|socket|connection (?:lost|reset|refused|closed)|\bepipe\b|timed? ?out/i;
const SESSION_LOST = /session (?:not found|lost|expired|unknown|does not exist|no longer)/i;
const CANCELLED = /cancel(?:l)?ed|interrupted|aborted/i;

export function classifyAntigravityError(cause, message, detail, code) {
  const combined = `${message} ${detail} ${typeof cause?.data?.code === "string" ? cause.data.code : ""} ${typeof cause?.data?.reason === "string" ? cause.data.reason : ""} ${typeof cause?.data?.status === "string" ? cause.data.status : ""}`;
  if (code === -32603 && /No browser is available here/i.test(combined)) {
    return {
      kind: "auth",
      message: "Antigravity sign-in is required because no browser is available here. Sign in to Antigravity in Settings or via CLI before continuing.",
    };
  }
  if (/SUBSCRIPTION_REQUIRED/i.test(combined)) {
    return {
      kind: "auth",
      message: "Antigravity requires an active subscription (SUBSCRIPTION_REQUIRED). Verify your Google/Antigravity subscription and sign in again.",
    };
  }
  return undefined;
}

/**
 * Maps a thrown JSON-RPC or transport error to the protocol's closed `kind` set, keeping a retry
 * hint when the core can act on it. The agent's `data` is never copied into a cause (it can hold
 * the prompt).
 */
export function acpError(cause, fallback = "engine") {
  if (owned.has(cause)) return cause;
  const name = typeof cause?.name === "string" ? cause.name : "Error";
  const message = typeof cause?.message === "string" ? cause.message : String(cause);
  const code = typeof cause?.code === "number" ? cause.code : undefined;
  const status = typeof cause?.status === "number" ? cause.status : typeof cause?.data?.http_status === "number" ? cause.data.http_status : undefined;
  const detail =
    typeof cause?.data?.message === "string"
      ? cause.data.message
      : typeof cause?.data?.details === "string"
        ? cause.data.details
        : typeof cause?.data === "string"
          ? cause.data
          : "";
  const textValue = `${message} ${detail}`;
  let kind = fallback;
  let retryWhy;
  let finalMessage = message;
  const antigravity = classifyAntigravityError(cause, message, detail, code);
  if (antigravity !== undefined) {
    kind = antigravity.kind;
    finalMessage = antigravity.message;
  } else if (code === -32000) kind = "auth";
  else if (code === -32601) kind = "unsupported";
  else if (code === -32602 || status === 400 || status === 422) kind = "invalid_request";
  else if (code === -32800) kind = "cancelled";
  else if (status === 401 || status === 403) kind = "auth";
  else if (status === 429) {
    kind = "rate_limit";
    retryWhy = "rate_limit";
  } else if (status === 502 || status === 503 || status === 504) {
    kind = "network";
    retryWhy = "network";
  } else if (SESSION_LOST.test(textValue)) kind = "session_lost";
  else if (CANCELLED.test(textValue) && fallback !== "engine") kind = "cancelled";
  else if (AUTH.test(textValue)) kind = "auth";
  else if (LIMIT.test(textValue)) {
    kind = "rate_limit";
    retryWhy = "rate_limit";
  } else if (OVERLOAD.test(textValue)) {
    kind = "network";
    retryWhy = "overloaded";
  } else if (NETWORK.test(textValue)) {
    kind = "network";
    retryWhy = "network";
  } else if (CANCELLED.test(textValue)) kind = "cancelled";
  const error = Object.assign(new Error(finalMessage), { name, kind, ...(code === undefined ? {} : { code }), ...(status === undefined ? {} : { status }), ...(retryWhy ? { retryWhy } : {}) });
  owned.add(error);
  return error;
}

export const retryFor = (error) =>
  error?.retryWhy === "rate_limit"
    ? { why: "rate_limit" }
    : error?.retryWhy === "network"
      ? { why: "network" }
      : error?.retryWhy === "overloaded"
        ? { why: "overloaded" }
        : undefined;

/** ACP `Usage` to the host's token counters, T3's clamping rules (subset of its parent). */
export function acpUsage(usage) {
  if (!usage || typeof usage !== "object") return undefined;
  const finite = (value) => typeof value === "number" && Number.isFinite(value);
  if (!finite(usage.inputTokens) && !finite(usage.outputTokens)) return undefined;
  const inputTokens = finite(usage.inputTokens) ? usage.inputTokens : 0;
  const outputTokens = finite(usage.outputTokens) ? usage.outputTokens : 0;
  const clamp = (value, parent) => (finite(value) ? Math.min(value, parent) : undefined);
  const cachedInputTokens = clamp(usage.cachedReadTokens, inputTokens);
  const cacheCreationTokens = clamp(usage.cachedWriteTokens, inputTokens - (cachedInputTokens ?? 0));
  const reasoningTokens = clamp(usage.thoughtTokens, outputTokens);
  return {
    inputTokens,
    outputTokens,
    ...(cachedInputTokens === undefined ? {} : { cachedInputTokens }),
    ...(cacheCreationTokens === undefined ? {} : { cacheCreationTokens }),
    ...(reasoningTokens === undefined ? {} : { reasoningTokens }),
  };
}

export function extractRefusalDetail(value) {
  if (!isRecord(value)) return undefined;
  const message =
    text(value?.error?.message) ??
    text(value?.error) ??
    text(value?.message) ??
    text(value?.refusal) ??
    text(value?.refusalReason) ??
    text(value?.reason) ??
    text(value?.detail) ??
    text(value?._meta?.error?.message) ??
    text(value?._meta?.error) ??
    text(value?._meta?.message) ??
    text(value?._meta?.refusal) ??
    text(value?._meta?.reason);
  const rawCode = value?.error?.code ?? value?.code ?? value?._meta?.error?.code ?? value?._meta?.code;
  const code =
    typeof rawCode === "string" && rawCode.trim().length > 0
      ? rawCode.trim()
      : typeof rawCode === "number" && Number.isFinite(rawCode)
        ? String(rawCode)
        : undefined;
  if (message !== undefined) {
    return code !== undefined && !message.includes(code) ? `${message} (${code})` : message;
  }
  return code !== undefined ? `code ${code}` : undefined;
}
