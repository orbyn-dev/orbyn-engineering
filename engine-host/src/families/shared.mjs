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
  if (typeof additions !== "object" || additions === null || Array.isArray(additions)) {
    throw fail("options.env must be an object of strings.");
  }
  for (const [name, value] of Object.entries(additions)) {
    if (typeof value !== "string") throw fail("options.env values must be strings.");
    if (skipKeys?.has(name.toUpperCase())) continue;
    if (env[name] !== value) added.push(name);
    env[name] = value;
  }
  return added;
}

/**
 * Validates `options.env` and returns a deterministic SHA-256 digest of its entries
 * so pooled processes isolate by env without storing secrets in keys.
 */
export function optionEnvDigest(additions, { skipKeys, makeError } = {}) {
  if (additions === undefined) return undefined;
  const fail = (message) =>
    makeError ? makeError("InvalidEnv", message, "invalid_request") : Object.assign(new Error(message), { name: "InvalidEnv", kind: "invalid_request" });
  if (typeof additions !== "object" || additions === null || Array.isArray(additions)) {
    throw fail("options.env must be an object of strings.");
  }
  const entries = [];
  for (const [k, v] of Object.entries(additions)) {
    if (typeof v !== "string") throw fail("options.env values must be strings.");
    if (skipKeys?.has(k.toUpperCase())) continue;
    entries.push([k, v]);
  }
  entries.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
  return entries.length === 0 ? undefined : createHash("sha256").update(JSON.stringify(entries)).digest("hex");
}
