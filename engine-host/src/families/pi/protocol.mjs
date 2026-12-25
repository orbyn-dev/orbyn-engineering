import { spawn as spawnProcess } from "node:child_process";
import { KILL_GRACE_MS, MAX_RECORD_CHARS, THINKING_ORDER, owned } from "./launch.mjs";

export const isObject = (v) => typeof v === "object" && v !== null && !Array.isArray(v);
export const str = (record, key) => (isObject(record) && typeof record[key] === "string" ? record[key] : undefined);
export const num = (record, key) => (isObject(record) && typeof record[key] === "number" && Number.isFinite(record[key]) ? record[key] : undefined);

// Pi provider names and model ids may both contain "/", so a slug splits reliably only through the pairs Pi reported (T3 rpc.ts).
export function resolveModelSlug(slug, reported) {
  if (Array.isArray(reported)) {
    for (const model of reported) {
      const provider = str(model, "provider");
      const id = str(model, "id");
      if (provider !== undefined && id !== undefined && `${provider}/${id}` === slug) return { provider, modelId: id };
    }
  }
  const separator = slug.indexOf("/");
  if (separator <= 0 || separator === slug.length - 1) return null;
  return { provider: slug.slice(0, separator), modelId: slug.slice(separator + 1) };
}

const THINKING_LABELS = { off: "Off", minimal: "Minimal", low: "Low", medium: "Medium", high: "High", xhigh: "Extra High", max: "Max" };

/** The levels a model offers (T3 modelCapabilities.ts): none without reasoning; a null in its map removes one; xhigh and max need the map's opt-in. */
export function thinkingLevelsOf(model) {
  if (model.reasoning !== true) return [];
  const map = isObject(model.thinkingLevelMap) ? model.thinkingLevelMap : undefined;
  return THINKING_ORDER.filter((level) => {
    const mapped = map?.[level];
    if (mapped === null) return false;
    return level === "xhigh" || level === "max" ? mapped !== undefined : true;
  });
}

/** True when a Pi model descriptor carries capability metadata for thinking-level validation. */
const hasThinkingMetadata = (model) => isObject(model) && typeof model.reasoning === "boolean";

/** Picks the richest model descriptor from `selected` or the cached `models` catalog, then checks `effort`. */
export function unsupportedThinkingLevelMessage(selected, effort, { models, requestedModel } = {}) {
  let target = isObject(selected) ? selected : undefined;
  if (!hasThinkingMetadata(target) && Array.isArray(models) && isObject(target)) {
    const fromCatalog = models.find((m) => str(m, "provider") === str(target, "provider") && str(m, "id") === str(target, "id"));
    if (fromCatalog !== undefined) target = fromCatalog;
  }
  if (!hasThinkingMetadata(target)) return undefined;
  if (thinkingLevelsOf(target).includes(effort)) return undefined;
  const label = requestedModel ?? `${str(target, "provider")}/${str(target, "id")}`;
  return `Pi model '${label}' does not support thinking level '${effort}'.`;
}

/** The reported level if offered, else the nearest higher one, then the nearest lower, else the first (T3 clampPiThinkingLevel). */
function clampLevel(wanted, levels) {
  const at = THINKING_ORDER.indexOf(wanted);
  if (at < 0) return undefined;
  for (const order of [THINKING_ORDER.slice(at), THINKING_ORDER.slice(0, at).reverse()]) {
    const found = order.find((level) => levels.includes(level));
    if (found !== undefined) return found;
  }
  return levels[0];
}

/**
 * `{models}` from Pi's `get_available_models` and `get_state` (T3 status.ts parseDiscoveredModels), the one catalog for both ways `models` is asked:
 * an unusable inventory is an error. `isDefault` marks the model Pi has selected now; only that model carries a `defaultEffort`.
 */
export function piModels(inventory, state) {
  if (!Array.isArray(inventory?.models)) throw piError("get_available_models", "Invalid model inventory", "engine");
  const active = isObject(state?.model) ? state.model : undefined;
  const seen = new Set();
  const models = [];
  for (const model of inventory.models) {
    const provider = str(model, "provider");
    const id = str(model, "id");
    if (provider === undefined || id === undefined || provider.trim() === "" || id.trim() === "") throw piError("get_available_models", "Invalid model identity", "engine");
    const slug = `${provider}/${id}`;
    if (seen.has(slug)) continue;
    seen.add(slug);
    const levels = thinkingLevelsOf(model);
    const isActive = str(active, "provider") === provider && str(active, "id") === id;
    const defaultEffort = isActive && levels.length > 0 ? clampLevel(str(state, "thinkingLevel"), levels) : undefined;
    models.push({
      id: slug,
      name: str(model, "name") ?? slug,
      provider,
      isDefault: isActive,
      efforts: levels.map((level) => ({ id: level, label: THINKING_LABELS[level], ...(level === defaultEffort ? { isDefault: true } : {}) })),
      ...(defaultEffort === undefined ? {} : { defaultEffort }),
      ...(typeof model.contextWindow === "number" && Number.isFinite(model.contextWindow) && model.contextWindow > 0 ? { contextWindow: Math.trunc(model.contextWindow) } : {}),
      ...(Array.isArray(model.input) && model.input.length > 0 && model.input.every((item) => typeof item === "string") ? { inputModalities: model.input } : {}),
    });
  }
  return { models };
}

/** LF-delimited records, trailing CR stripped; readline would also split U+2028 and corrupt them (T3 rpc.ts). */
export function recordFramer() {
  let buffer = "";
  let dropping = false;
  return (chunk) => {
    const lines = [];
    let dropped = 0;
    let start = 0;
    while (start < chunk.length) {
      const newline = chunk.indexOf("\n", start);
      const end = newline < 0 ? chunk.length : newline;
      if (!dropping) {
        if (buffer.length + end - start > MAX_RECORD_CHARS) {
          dropped += 1;
          buffer = "";
          dropping = true;
        } else buffer += chunk.slice(start, end);
      }
      if (newline < 0) break;
      if (!dropping && buffer.length > 0) lines.push(buffer.endsWith("\r") ? buffer.slice(0, -1) : buffer);
      buffer = "";
      dropping = false;
      start = newline + 1;
    }
    return { lines, dropped };
  };
}

const AUTH = /not logged in|log ?in|unauthori[sz]ed|authentication|sign in|api key|no api key|invalid.*key/i;
const LIMIT = /rate.?limit|usage limit|quota|too many requests|\b429\b/i;
const OVERLOADED = /overloaded|\b529\b|\b503\b/i;

export const kindOf = (message) => (LIMIT.test(message) ? "rate_limit" : AUTH.test(message) ? "auth" : "engine");
export const retryFor = (message) => (LIMIT.test(message) ? { why: "rate_limit" } : OVERLOADED.test(message) ? { why: "overloaded" } : undefined);

export function piError(operation, detail, kind = kindOf(detail ?? "")) {
  const message = `Pi ${operation} failed${detail ? `: ${detail}` : "."}`;
  const error = Object.assign(new Error(message), { name: "PiRpcError", kind });
  owned.add(error);
  return error;
}

export const summarize = (value) => {
  const text = typeof value === "string" ? value : JSON.stringify(value);
  if (text === undefined) return "unknown error";
  return text.length > 200 ? `${text.slice(0, 200)}...` : text;
};

const costOf = (value) => {
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (isObject(value)) {
    const total = num(value, "total");
    if (total !== undefined) {
      const currency = typeof value.currency === "string" && value.currency.trim() ? value.currency.trim() : undefined;
      return currency ? { total, currency } : { total };
    }
  }
  return undefined;
};

export function accumulateUsage(current, u) {
  if (!isObject(u)) return current;
  const sum = current ?? { input: 0, output: 0, cacheRead: 0, reasoning: 0 };
  sum.input += num(u, "input") ?? 0;
  sum.output += num(u, "output") ?? 0;
  sum.cacheRead += num(u, "cacheRead") ?? 0;
  sum.reasoning += num(u, "reasoning") ?? 0;
  const write = num(u, "cacheWrite");
  if (write !== undefined) sum.cacheWrite = (sum.cacheWrite ?? 0) + write;
  const cost = costOf(u.cost);
  if (cost !== undefined) {
    const add = typeof cost === "number" ? cost : cost.total;
    const currency = typeof cost === "object" ? cost.currency : undefined;
    if (sum.cost === undefined) {
      sum.cost = typeof cost === "number" ? add : { total: add, ...(currency ? { currency } : {}) };
    } else if (typeof sum.cost === "number") {
      sum.cost = currency ? { total: sum.cost + add, currency } : sum.cost + add;
    } else {
      const mergedCurrency = sum.cost.currency ?? currency;
      sum.cost = { total: sum.cost.total + add, ...(mergedCurrency ? { currency: mergedCurrency } : {}) };
    }
  }
  return sum;
}

export const usageOf = (u, contextWindow) => {
  if (!isObject(u)) return undefined;
  const cacheWrite = num(u, "cacheWrite");
  const cost = costOf(u.cost);
  return {
    inputTokens: num(u, "input"),
    outputTokens: num(u, "output"),
    cachedInputTokens: num(u, "cacheRead"),
    ...(cacheWrite !== undefined ? { cacheWrite } : {}),
    reasoningTokens: num(u, "reasoning"),
    ...(cost !== undefined ? { cost } : {}),
    ...(contextWindow !== undefined ? { contextWindow } : {}),
  };
};

export const compactUsageOf = (data, contextWindow) => {
  const totalTokens = num(data, "estimatedTokensAfter") ?? num(data, "tokensAfter");
  if (totalTokens === undefined && contextWindow === undefined) return undefined;
  return {
    compacted: true,
    ...(totalTokens !== undefined ? { totalTokens } : {}),
    ...(contextWindow !== undefined ? { contextWindow } : {}),
  };
};

export const recordContextWindow = (session, candidate) => {
  const window = num(candidate, "contextWindow");
  if (window !== undefined && window > 0) session.contextWindow = window;
};

/** The counters of a `get_session_stats` reply that have the expected type; null when there is none. */
export function piStats(data) {
  const stats = {};
  if (isObject(data?.tokens)) stats.tokens = data.tokens;
  if (typeof data?.cost === "number" && Number.isFinite(data.cost)) stats.cost = data.cost;
  if (isObject(data?.contextUsage)) stats.contextUsage = data.contextUsage;
  return Object.keys(stats).length === 0 ? null : stats;
}

export const delay = (ms) => new Promise((r) => setTimeout(r, ms));

/** `promise`, or undefined after `ms`; the timer never outlives either. */
export async function within(promise, ms) {
  let timer;
  try {
    return await Promise.race([promise, new Promise((r) => (timer = setTimeout(r, ms)))]);
  } finally {
    clearTimeout(timer);
  }
}

/** The default process: the person's own `pi`, its stdio piped, in its own process group so a stop reaches its children. */
export function defaultSpawn(options) {
  const child = spawnProcess(options.command, options.args, {
    cwd: options.cwd,
    env: options.env,
    stdio: ["pipe", "pipe", "pipe"],
    detached: process.platform !== "win32",
    windowsHide: true,
  });
  child.stdout.setEncoding("utf8");
  let exitInfo;
  const exited = new Promise((resolveExit) => {
    child.once("error", (cause) => resolveExit({ code: null, signal: null, error: cause }));
    child.once("exit", (code, signal) => resolveExit((exitInfo = { code, signal })));
  });
  // A write after the process died must not crash the host; the exit path reports the loss.
  child.stdin.on("error", () => {});
  child.stderr.on("data", (chunk) => process.stderr.write(chunk));
  const signalTree = (signal) => {
    try {
      if (process.platform === "win32") process.kill(child.pid, signal);
      else process.kill(-child.pid, signal);
    } catch {
      // already gone
    }
  };
  return {
    stdout: child.stdout,
    exited,
    write: (text) => child.stdin.write(text),
    // Pi quits without its SIGTERM handler on stdin EOF, so stdin is left open and the process is signalled (T3 rpc.ts).
    async kill() {
      if (exitInfo) return exitInfo;
      if (process.platform === "win32") {
        await new Promise((done) => spawnProcess("taskkill", ["/PID", String(child.pid), "/T", "/F"], { windowsHide: true }).once("close", done).once("error", done));
      } else {
        signalTree("SIGTERM");
        const timer = setTimeout(() => !exitInfo && signalTree("SIGKILL"), KILL_GRACE_MS);
        timer.unref?.();
        await exited;
        clearTimeout(timer);
      }
      return exited;
    },
  };
}
