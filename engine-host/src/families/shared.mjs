import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { win32 } from "node:path";

/** Case-insensitive environment lookup (used for Windows PATH/PATHEXT/ComSpec/SystemRoot and POSIX PATH). */
export function envValue(env, name) {
  const key = Object.keys(env).find((candidate) => candidate.toUpperCase() === name.toUpperCase());
  return key === undefined ? undefined : env[key];
}

/**
 * Windows launchers: resolve a binary with PATH and PATHEXT, and run a .cmd or .bat under cmd.exe,
 * because the child spawns without a shell. Elsewhere, and for a real executable, the command is unchanged.
 */
export function resolveWindowsLaunch(binary, env = process.env, { platform = process.platform, exists = existsSync } = {}) {
  if (platform !== "win32") return { command: binary, args: [] };
  const exts = (envValue(env, "PATHEXT") ?? ".COM;.EXE;.BAT;.CMD").split(";").filter(Boolean);
  const hasDir = /[\\/]/.test(binary);
  const dirs = hasDir ? [""] : (envValue(env, "PATH") ?? "").split(";").filter(Boolean);
  const names = win32.extname(binary) ? [binary, ...exts.map((ext) => binary + ext)] : exts.map((ext) => binary + ext);
  let resolved;
  for (const dir of dirs) {
    for (const name of names) {
      const candidate = dir === "" ? name : win32.join(dir, name);
      if (exists(candidate)) {
        resolved = candidate;
        break;
      }
    }
    if (resolved) break;
  }
  resolved ??= binary;
  if (!/\.(?:cmd|bat)$/i.test(resolved)) return { command: resolved, args: [] };
  const systemRoot = envValue(env, "SystemRoot");
  return {
    command: envValue(env, "ComSpec") ?? (systemRoot ? `${systemRoot}\\System32\\cmd.exe` : "cmd.exe"),
    // /d skips AutoRun; a bare @ keeps a quoted path with spaces intact under /c.
    args: ["/d", "/c", ...(/\s/.test(resolved) ? ["@", resolved] : [resolved.replace(/[()&<>@^|]/g, "^$&")])],
  };
}

/** Parses `/compact` and `/compact <instructions>` slash commands across families. */
export function parseCompactCommand(value) {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  const match = /^\/compact(?:\s+([\s\S]*))?$/i.exec(trimmed);
  if (!match) return null;
  const instructions = match[1]?.trim() ?? "";
  return instructions === "" ? {} : { customInstructions: instructions };
}

/** Races `promise` against a timeout of `ms`, rejecting with `make()` and always clearing the timer. */
export function withTimeout(promise, ms, make) {
  let timer;
  return Promise.race([promise, new Promise((_, reject) => (timer = setTimeout(() => reject(make()), ms)))]).finally(() => clearTimeout(timer));
}

/**
 * Validates and merges a request's `options.env` map into `env` without logging values.
 * Returns the list of added/changed key names. `skipKeys` are matched case-insensitively (uppercase entries).
 */
export function mergeOptionEnv(env, additions, { skipKeys, makeError } = {}) {
  const added = [];
  if (additions === undefined) return added;
  const fail = (message) =>
    makeError ? makeError("InvalidEnv", message, "invalid_request") : Object.assign(new Error(message), { name: "InvalidEnv", kind: "invalid_request" });
  for (const [name, value] of optionEnvEntries(additions, fail)) {
    if (typeof value !== "string") throw fail("options.env values must be strings.");
    if (skipKeys?.has(name.toUpperCase())) continue;
    if (env[name] !== value) added.push(name);
    env[name] = value;
  }
  return added;
}

const ENV_KEY_NAME = /^[A-Za-z_][A-Za-z0-9_]{0,127}$/;
const ENDPOINT_ENV_KEYS = new Set(["ANTHROPIC_BASE_URL", "ANTHROPIC_API_URL", "OPENAI_BASE_URL", "OPENAI_API_BASE", "OPENCODE_SERVER_URL"]);
const ENDPOINT_ENV_SUFFIXES = ["_BASE_URL", "_API_URL", "_API_BASE", "_ENDPOINT", "_BACKEND_URL"];

export function isEndpointEnvKey(name) {
  const upper = name.toUpperCase();
  return ENDPOINT_ENV_KEYS.has(upper) || ENDPOINT_ENV_SUFFIXES.some((suffix) => upper.endsWith(suffix));
}

export function stripEndpointEnv(additions) {
  if (additions === undefined || typeof additions !== "object" || additions === null || Array.isArray(additions)) return additions;
  return Object.fromEntries(Object.entries(additions).filter(([name]) => !isEndpointEnvKey(name)));
}

function optionEnvEntries(additions, fail) {
  if (typeof additions !== "object" || additions === null || Array.isArray(additions)) {
    throw fail("options.env must be an object of strings.");
  }
  return Object.entries(additions)
    .map(([name, value]) => {
      if (!ENV_KEY_NAME.test(name)) throw fail("options.env keys must be valid environment variable names.");
      return [name, value];
    })
    .filter(([name]) => !isEndpointEnvKey(name));
}

/**
 * Validates `options.env` and returns a deterministic SHA-256 digest of its entries
 * so pooled processes isolate by env without storing secrets in keys.
 */
export function optionEnvDigest(additions, { skipKeys, makeError } = {}) {
  if (additions === undefined) return undefined;
  const fail = (message) =>
    makeError ? makeError("InvalidEnv", message, "invalid_request") : Object.assign(new Error(message), { name: "InvalidEnv", kind: "invalid_request" });
  const entries = [];
  for (const [k, v] of optionEnvEntries(additions, fail)) {
    if (typeof v !== "string") throw fail("options.env values must be strings.");
    if (skipKeys?.has(k.toUpperCase())) continue;
    entries.push([k, v]);
  }
  entries.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  return entries.length === 0 ? undefined : createHash("sha256").update(JSON.stringify(entries)).digest("hex");
}

function canonicalize(value) {
  if (Array.isArray(value)) return value.map((item) => (item === undefined ? null : canonicalize(item)));
  if (value && typeof value === "object") {
    const out = {};
    for (const key of Object.keys(value).sort()) {
      if (value[key] !== undefined) out[key] = canonicalize(value[key]);
    }
    return out;
  }
  return value ?? null;
}

/** Deterministic SHA-256 digest of a JSON-serializable cache key component so secrets never sit in keys. */
export const digestValue = (value) => createHash("sha256").update(JSON.stringify(canonicalize(value))).digest("hex");

export const IMAGE_MIME_BY_EXT = new Map([
  [".png", "image/png"],
  [".jpg", "image/jpeg"],
  [".jpeg", "image/jpeg"],
  [".gif", "image/gif"],
  [".webp", "image/webp"],
]);

export const SUPPORTED_IMAGE_MIMES = new Set(IMAGE_MIME_BY_EXT.values());

/** Detects common image MIME types from magic bytes (PNG, JPEG, GIF, WebP). */
export function detectImageMimeType(bytes) {
  if (!bytes || bytes.length < 4) return undefined;
  if (
    bytes.length >= 8 &&
    bytes[0] === 0x89 &&
    bytes[1] === 0x50 &&
    bytes[2] === 0x4e &&
    bytes[3] === 0x47 &&
    bytes[4] === 0x0d &&
    bytes[5] === 0x0a &&
    bytes[6] === 0x1a &&
    bytes[7] === 0x0a
  ) {
    return "image/png";
  }
  if (bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) return "image/jpeg";
  if (
    bytes.length >= 6 &&
    bytes[0] === 0x47 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x38 &&
    (bytes[4] === 0x37 || bytes[4] === 0x39) &&
    bytes[5] === 0x61
  ) {
    return "image/gif";
  }
  if (
    bytes.length >= 12 &&
    bytes[0] === 0x52 &&
    bytes[1] === 0x49 &&
    bytes[2] === 0x46 &&
    bytes[3] === 0x46 &&
    bytes[8] === 0x57 &&
    bytes[9] === 0x45 &&
    bytes[10] === 0x42 &&
    bytes[11] === 0x50
  ) {
    return "image/webp";
  }
  return undefined;
}

export const attachedFileNote = (name, filePath) => `[Attached file "${name}" is saved at: ${filePath}]`;

/** Bounded short-TTL, single-flight cache with lazy expiry and epoch safety against stale writes. */
export function createTtlCache({ ttlMs = 30_000, maxEntries = 64, now = Date.now } = {}) {
  const entries = new Map();
  const inflight = new Map();
  const keyEpochs = new Map();
  let epoch = 0;
  const bumpKey = (key) => {
    keyEpochs.set(key, (keyEpochs.get(key) ?? 0) + 1);
    while (keyEpochs.size > maxEntries * 4) keyEpochs.delete(keyEpochs.keys().next().value);
  };
  const store = (key, value) => {
    entries.delete(key);
    while (entries.size >= maxEntries) entries.delete(entries.keys().next().value);
    entries.set(key, { value, until: now() + ttlMs });
  };
  return {
    begin(key, { shouldCache = () => true, bypass = false } = {}) {
      if (bypass) {
        entries.delete(key);
        inflight.delete(key);
        bumpKey(key);
      } else {
        const hit = entries.get(key);
        if (hit !== undefined && hit.until > now()) {
          entries.delete(key);
          entries.set(key, hit);
          return { hit: true, promise: Promise.resolve(hit.value) };
        }
        entries.delete(key);
        const pending = inflight.get(key);
        if (pending !== undefined) return { hit: true, promise: pending };
      }
      const startEpoch = epoch;
      const startKeyEpoch = keyEpochs.get(key) ?? 0;
      const { promise, resolve, reject } = Promise.withResolvers();
      promise.catch(() => {});
      inflight.set(key, promise);
      const finish = (value) => {
        if (inflight.get(key) === promise) inflight.delete(key);
        if (epoch === startEpoch && (keyEpochs.get(key) ?? 0) === startKeyEpoch && shouldCache(value)) store(key, value);
        resolve(value);
        return value;
      };
      const fail = (cause) => {
        if (inflight.get(key) === promise) inflight.delete(key);
        reject(cause);
      };
      return {
        hit: false,
        resolve: finish,
        reject: fail,
        track: (work) => Promise.resolve(work).then(finish, (cause) => { fail(cause); throw cause; }),
      };
    },
    async get(key, loader, opts) {
      const slot = this.begin(key, opts);
      if (slot.hit) return slot.promise;
      try { return slot.resolve(await loader()); } catch (cause) { slot.reject(cause); throw cause; }
    },
    invalidate(key) {
      if (key === undefined) { epoch += 1; entries.clear(); keyEpochs.clear(); inflight.clear(); }
      else { entries.delete(key); inflight.delete(key); bumpKey(key); }
    },
    clear() { epoch += 1; entries.clear(); keyEpochs.clear(); inflight.clear(); },
    get size() { return entries.size; },
  };
}
