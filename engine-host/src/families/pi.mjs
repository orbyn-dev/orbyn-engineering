import { spawn as spawnProcess } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { lstat, open as openFile, readFile, realpath, stat, unlink } from "node:fs/promises";
import { basename, dirname, extname, isAbsolute, resolve, win32 } from "node:path";

// Pi on the host: a plain-JS client for `pi --mode rpc` of the person's own `pi` binary (never bundled), one process per open
// session. Pi speaks its own newline-delimited JSON RPC (not ACP): commands go in as `{type, id?, ...}`, `response` records
// answer them by id, and every other record is a Pi event. The command set, the run-end rules (`agent_settled` plus an idle
// probe), the steer and abort sequence, compaction and the fork used for rollback follow T3 Code's provider-pi
// (packages/provider-pi/src/server/{adapter,rpc,commands,mcpInjection}.ts; MIT, Copyright (c) 2026 T3 Tools Inc., commit
// 9168ca73d02003557725430b515b44e1551544af); see test/fixtures/NOTICE.
//
// Pi has NO approval gate of its own. T3 adds one by injecting an extension of its own (`--extension`, a permission hook over
// `ctx.ui.confirm`) and driving Pi's built-in tools through it. This host writes no extension and approves nothing, so a Pi session
// runs its tools unattended inside whatever confinement the core puts around the process; there are no `permission` frames from
// this family. Pi extension dialogs (select, confirm, input, editor) are answered `cancelled`. The core must not offer a Supervised
// mode for this family.
//
// Extensions: Pi runs an extension with the person's full rights, so the host loads at most ONE: the file the core names in
// `options.extensionPath` with the sha-256 it expects in `options.extensionSha256` (Orbyn's own, written into its data folder). The
// file is hashed immediately before every launch (open, models, fork) and before a rollback; a missing or changed file is
// `PiExtensionTampered`, and any other `--extension`/`-e` (another path, a second one, a relative path, a symlink that resolves
// elsewhere, or any at all when none is named) is `PiExtensionRefused`. Pi gets the resolved path. The bearer the extension uses
// reaches Pi through the process environment the core allows, never argv, a file or a frame. Pi reads the file after the hash was
// checked, so a swap inside that gap is not caught here; the core's data folder is the boundary for that.

export const SDK_VERSION = "1.0.0"; // the Pi the T3 recordings were made with; there is no SDK, only the person's own binary

const START_TIMEOUT_MS = 60_000;
const REQUEST_TIMEOUT_MS = 30_000;
const PROBE_TIMEOUT_MS = 2_000;
const SETTLE_FALLBACK_MS = 1_500; // Pi 0.73.1 never sends agent_settled: agent_end alone starts the settle probe after this long
const PROBE_ATTEMPTS = 3;
const PROBE_RETRY_MS = 100;
const COMPACT_TIMEOUT_MS = 10 * 60_000;
const CANCEL_GRACE_MS = 5_000;
const KILL_GRACE_MS = 1_000;
const MAX_ATTACHMENTS = 100; // T3 contracts: PROVIDER_SEND_TURN_MAX_ATTACHMENTS
const MAX_IMAGE_BYTES = 10 * 1024 * 1024; // PROVIDER_SEND_TURN_MAX_IMAGE_BYTES
const IMAGE_TYPES = new Map([[".gif", "image/gif"], [".jpg", "image/jpeg"], [".jpeg", "image/jpeg"], [".png", "image/png"], [".webp", "image/webp"]]);
const NATIVE_IMAGES = new Set(IMAGE_TYPES.values()); // PROVIDER_SEND_TURN_SUPPORTED_IMAGE_MIME_TYPES
const HISTORY_BUDGET_BYTES = 6 * 1024 * 1024; // the same limit as the other families' history, under the 8 MiB frame cap
const MAX_RECORD_CHARS = 7 * 1024 * 1024; // a frame over 8 MiB is a protocol error (docs/engine-host-protocol.md)
const THINKING_ORDER = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
const THINKING_LEVELS = new Set(THINKING_ORDER);

const envValue = (env, name) => {
  const key = Object.keys(env).find((candidate) => candidate.toUpperCase() === name.toUpperCase());
  return key === undefined ? undefined : env[key];
};

/**
 * Windows launchers: resolve `pi` with PATH and PATHEXT, and run a .cmd or .bat under cmd.exe, because Pi is spawned without a
 * shell. Elsewhere, and for a real executable, unchanged.
 */
export function piLaunch(binary, env = process.env, { platform = process.platform, exists = existsSync } = {}) {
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

// Launch arguments the core may add (T3 mcpInjection.ts, minus what policy keeps in Rust). The host owns the mode, the session and
// the extension set; `--approve` is refused because the host never approves for Pi (its effect on Pi is unobserved here), and
// `--api-key` is refused because a secret in argv is visible to every process: credentials arrive in the environment the core allows.
const RESERVED_ARGS = new Set([
  "--continue", "-c", "--export", "--fork", "--help", "-h", "--list-models", "--mode", "--no-session", "--print", "-p",
  "--resume", "-r", "--session", "--session-id", "--version", "-v", "--approve", "-a", "--api-key",
]);
const ARGS_WITH_VALUES = new Set([
  "--append-system-prompt", "--exclude-tools", "-xt", "--extension", "-e", "--model", "--models", "--name", "-n", "--prompt-template",
  "--provider", "--session-dir", "--skill", "--system-prompt", "--theme", "--thinking", "--tools", "-t", "--tui-mode", "--use-theme",
]);
const ARGS_WITHOUT_VALUES = new Set([
  "--no-approve", "-na", "--no-builtin-tools", "-nbt", "--no-context-files", "-nc", "--no-extensions", "-ne", "--no-prompt-templates", "-np",
  "--no-skills", "-ns", "--no-themes", "--no-tools", "-nt", "--offline", "--verbose",
]);

const owned = new WeakSet();
const hostError = (name, message, kind, cause) => {
  const error = Object.assign(new Error(message, cause ? { cause } : undefined), { name, kind });
  owned.add(error);
  return error;
};

/** Checks the core's extra launch arguments; returns them split into option/value tokens. */
export function checkLaunchArgs(args) {
  if (args === undefined) return [];
  if (!Array.isArray(args) || !args.every((a) => typeof a === "string")) throw hostError("InvalidArgs", "options.args must be a list of strings.", "invalid_request");
  const out = [];
  let hasProvider = false;
  let hasModel = false;
  for (let i = 0; i < args.length; i += 1) {
    let arg = args[i];
    const equals = arg.indexOf("=");
    if (equals > 0 && ARGS_WITH_VALUES.has(arg.slice(0, equals))) {
      out.push(arg.slice(0, equals), arg.slice(equals + 1));
      arg = arg.slice(0, equals);
      if (RESERVED_ARGS.has(arg)) throw hostError("ReservedArg", `Pi launch argument '${arg}' is controlled by Orbyn.`, "invalid_request");
      if (arg === "--provider") hasProvider = true;
      if (arg === "--model") hasModel = true;
      continue;
    }
    const base = equals > 0 && arg.startsWith("--") ? arg.slice(0, equals) : arg;
    if (RESERVED_ARGS.has(base)) throw hostError("ReservedArg", `Pi launch argument '${base}' is controlled by Orbyn.`, "invalid_request");
    if (arg === "--") throw hostError("InvalidArgs", "Pi launch arguments cannot include positional prompts.", "invalid_request");
    if (ARGS_WITH_VALUES.has(arg)) {
      const value = args[i + 1];
      if (value === undefined) throw hostError("InvalidArgs", `Pi launch argument '${arg}' requires a value.`, "invalid_request");
      if (arg === "--provider") hasProvider = true;
      if (arg === "--model") hasModel = true;
      out.push(arg, value);
      i += 1;
      continue;
    }
    if (ARGS_WITHOUT_VALUES.has(arg) || (arg.startsWith("--") && arg.includes("="))) {
      out.push(arg);
      continue;
    }
    if (arg.startsWith("--")) {
      // An extension flag may take one following value.
      out.push(arg);
      const next = args[i + 1];
      if (next !== undefined && !next.startsWith("-") && !next.startsWith("@")) {
        out.push(next);
        i += 1;
      }
      continue;
    }
    if (arg.startsWith("-")) throw hostError("InvalidArgs", `Pi launch argument '${arg}' is not supported.`, "invalid_request");
    throw hostError("InvalidArgs", "Pi launch arguments cannot include positional prompts.", "invalid_request");
  }
  if (hasProvider && !hasModel) throw hostError("InvalidArgs", "Pi launch argument '--provider' requires '--model'.", "invalid_request");
  return out;
}

const EXTENSION_FLAGS = new Set(["--extension", "-e"]);
const sameFile = (a, b) => (process.platform === "win32" ? a.toLowerCase() === b.toLowerCase() : a === b);

/** The extension flags in checked launch tokens (`checkLaunchArgs` output), and the tokens without them. */
function splitExtensions(tokens) {
  const rest = [];
  const paths = [];
  for (let i = 0; i < tokens.length; i += 1) {
    const token = tokens[i];
    if (EXTENSION_FLAGS.has(token)) {
      paths.push(tokens[i + 1]);
      i += 1;
      continue;
    }
    rest.push(token);
    if (ARGS_WITH_VALUES.has(token)) {
      rest.push(tokens[i + 1]);
      i += 1;
    }
  }
  return { rest, paths };
}

const refused = (why) => hostError("PiExtensionRefused", `Pi extension refused: ${why}`, "engine");
const tampered = (why) => hostError("PiExtensionTampered", `The Pi extension file ${why}; Orbyn will not start Pi with it.`, "engine");
const MAX_EXTENSION_BYTES = 4 * 1024 * 1024;

/**
 * Checks the launch arguments and the one allowed extension, now: returns the arguments without extension flags and the resolved path
 * of the verified file (undefined when none is named). Call it right before every launch.
 */
export async function verifyLaunch({ args, extensionPath, extensionSha256, extensionEnv } = {}) {
  const { rest, paths } = splitExtensions(checkLaunchArgs(args));
  if (extensionPath === undefined && extensionSha256 === undefined) {
    if (paths.length > 0) throw refused("no extension is allowed for this session.");
    if (extensionEnv !== undefined) throw refused("an extension environment needs the extension it is for.");
    return { args: rest, extensionPath: undefined };
  }
  const env = checkExtensionEnv(extensionEnv);
  if (typeof extensionPath !== "string" || !isAbsolute(extensionPath)) throw refused("the allowed extension needs an absolute path.");
  if (typeof extensionSha256 !== "string" || !/^[0-9a-f]{64}$/i.test(extensionSha256)) throw refused("the allowed extension needs a sha-256 as 64 hex digits.");
  if (paths.length > 1) throw refused("only one extension is allowed.");
  let real;
  try {
    if ((await lstat(extensionPath)).isSymbolicLink()) throw refused("the allowed extension path is a symlink.");
    real = await realpath(extensionPath);
  } catch (cause) {
    if (owned.has(cause)) throw cause;
    throw tampered("is missing");
  }
  if (paths.length === 1) {
    const given = paths[0];
    let givenReal;
    try {
      givenReal = isAbsolute(given) ? await realpath(given) : undefined;
    } catch {
      givenReal = undefined;
    }
    if (givenReal === undefined || !sameFile(givenReal, real)) throw refused("that path is not the extension Orbyn wrote.");
  }
  let bytes;
  try {
    const info = await stat(real);
    if (!info.isFile() || info.size > MAX_EXTENSION_BYTES) throw tampered("is not a regular file of a sensible size");
    bytes = await readFile(real);
  } catch (cause) {
    if (owned.has(cause)) throw cause;
    throw tampered("cannot be read");
  }
  if (createHash("sha256").update(bytes).digest("hex") !== extensionSha256.toLowerCase()) throw tampered("changed");
  return { args: rest, extensionPath: real, extensionEnv: env };
}

/** The one variable the core may hand the extension: the path of the owner-only file that holds its endpoint (never the endpoint itself). */
export const EXTENSION_ENDPOINT_FILE_ENV = "ORBYN_PI_MCP_ENDPOINT_FILE";

function checkExtensionEnv(extensionEnv) {
  if (extensionEnv === undefined) return {};
  const entries = extensionEnv !== null && typeof extensionEnv === "object" && !Array.isArray(extensionEnv) ? Object.entries(extensionEnv) : undefined;
  if (entries === undefined) throw refused("the extension environment must be an object.");
  for (const [name, value] of entries) {
    if (name !== EXTENSION_ENDPOINT_FILE_ENV) throw refused(`the extension environment may only name ${EXTENSION_ENDPOINT_FILE_ENV}.`);
    if (typeof value !== "string" || !isAbsolute(value)) throw refused(`${name} must be an absolute path.`);
  }
  return Object.fromEntries(entries);
}

/** Launch arguments without tool selection and explicit extensions: a forking Pi must not run tools or extensions (T3 mcpInjection.ts). */
function withoutToolAndExtensionArgs(args) {
  const out = [];
  for (let i = 0; i < args.length; i += 1) {
    const arg = args[i];
    if (["--tools", "-t", "--exclude-tools", "-xt", "--extension", "-e"].includes(arg)) {
      i += 1;
      continue;
    }
    if (["--no-tools", "-nt", "--no-builtin-tools", "-nbt"].includes(arg)) continue;
    out.push(arg);
  }
  return out;
}

/** `/compact` and `/compact <instructions>` run Pi's own compaction (T3 commands.ts); anything else is a prompt. */
export function parseCompactCommand(text) {
  const trimmed = text.trim();
  if (trimmed === "/compact") return {};
  if (!trimmed.startsWith("/compact")) return null;
  const rest = trimmed.slice("/compact".length);
  if (!/^\s/.test(rest)) return null;
  const customInstructions = rest.trim();
  return customInstructions === "" ? {} : { customInstructions };
}

const isObject = (v) => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (record, key) => (isObject(record) && typeof record[key] === "string" ? record[key] : undefined);
const num = (record, key) => (isObject(record) && typeof record[key] === "number" && Number.isFinite(record[key]) ? record[key] : undefined);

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
function thinkingLevelsOf(model) {
  if (model.reasoning !== true) return [];
  const map = isObject(model.thinkingLevelMap) ? model.thinkingLevelMap : undefined;
  return THINKING_ORDER.filter((level) => {
    const mapped = map?.[level];
    if (mapped === null) return false;
    return level === "xhigh" || level === "max" ? mapped !== undefined : true;
  });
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

const kindOf = (message) => (LIMIT.test(message) ? "rate_limit" : AUTH.test(message) ? "auth" : "engine");
const retryFor = (message) => (LIMIT.test(message) ? { why: "rate_limit" } : OVERLOADED.test(message) ? { why: "overloaded" } : undefined);

function piError(operation, detail, kind = kindOf(detail ?? "")) {
  const message = `Pi ${operation} failed${detail ? `: ${detail}` : "."}`;
  const error = Object.assign(new Error(message), { name: "PiRpcError", kind });
  owned.add(error);
  return error;
}

const summarize = (value) => {
  const text = typeof value === "string" ? value : JSON.stringify(value);
  if (text === undefined) return "unknown error";
  return text.length > 200 ? `${text.slice(0, 200)}...` : text;
};

const usageOf = (u, contextWindow) =>
  isObject(u)
    ? {
        inputTokens: num(u, "input"),
        outputTokens: num(u, "output"),
        cachedInputTokens: num(u, "cacheRead"),
        reasoningTokens: num(u, "reasoning"),
        ...(contextWindow !== undefined ? { contextWindow } : {}),
      }
    : undefined;

const recordContextWindow = (session, candidate) => {
  const window = num(candidate, "contextWindow");
  if (window !== undefined && window > 0) session.contextWindow = window;
};

/** The counters of a `get_session_stats` reply that have the expected type; null when there is none. */
function piStats(data) {
  const stats = {};
  if (isObject(data?.tokens)) stats.tokens = data.tokens;
  if (typeof data?.cost === "number" && Number.isFinite(data.cost)) stats.cost = data.cost;
  if (isObject(data?.contextUsage)) stats.contextUsage = data.contextUsage;
  return Object.keys(stats).length === 0 ? null : stats;
}

const delay = (ms) => new Promise((r) => setTimeout(r, ms));

/** `promise`, or undefined after `ms`; the timer never outlives either. */
async function within(promise, ms) {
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

export function piFamily({ spawn = defaultSpawn, startTimeoutMs = START_TIMEOUT_MS, requestTimeoutMs = REQUEST_TIMEOUT_MS, probeTimeoutMs = PROBE_TIMEOUT_MS, settleFallbackMs = SETTLE_FALLBACK_MS, cancelGraceMs = CANCEL_GRACE_MS } = {}) {
  return {
    name: "pi",
    sdk: { name: "pi --mode rpc", version: SDK_VERSION },
    capabilities: ["steer", "fork", "rollback", "models", "usage", "readHistory"],
    create(ctx) {
      const sessions = new Map(); // host sessionId -> session

      // Frames for a run wait until the send response is written, so a fast engine never lets a delta or runDone overtake the
      // response that announces the run.
      const emit = (run, frame) => (run.open ? ctx.send(frame) : run.buffer.push(frame));

      const sessionOf = (id) => {
        const session = sessions.get(id);
        if (!session) throw hostError("UnknownSession", "unknown session", "invalid_request");
        return session;
      };
      const runOf = (sendId) => [...sessions.values()].find((s) => s.run?.sendId === sendId);

      // ---- wire ---------------------------------------------------------------------------------------------------------
      const failPending = (session, error) => {
        for (const [, p] of session.pending) {
          clearTimeout(p.timer);
          p.reject(error);
        }
        session.pending.clear();
      };

      const write = (session, record) => {
        try {
          session.proc.write(`${JSON.stringify(record)}\n`);
        } catch (cause) {
          throw piError("write", String(cause?.message ?? cause), "engine");
        }
      };

      /** One command and its `response`; the data of a success, or a PiRpcError. */
      const call = (session, record, timeoutMs = requestTimeoutMs) => {
        if (session.broken || session.closing) return Promise.reject(hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost"));
        const id = `orbyn-${++session.nextId}`;
        return new Promise((resolveCall, rejectCall) => {
          const timer = setTimeout(() => {
            session.pending.delete(id);
            rejectCall(piError(record.type, `timed out after ${timeoutMs}ms`, "network"));
          }, timeoutMs);
          session.pending.set(id, { command: record.type, resolve: resolveCall, reject: rejectCall, timer });
          try {
            write(session, { ...record, id });
          } catch (cause) {
            clearTimeout(timer);
            session.pending.delete(id);
            rejectCall(cause);
          }
        });
      };

      const onResponse = (session, record) => {
        const command = str(record, "command");
        let id = str(record, "id");
        // Pi echoes the id; a response without one belongs to the oldest request of that command (T3 answers prompts this way).
        if (id === undefined || !session.pending.has(id)) {
          id = [...session.pending].find(([, p]) => p.command === command && str(record, "id") === undefined)?.[0];
        }
        const pending = id === undefined ? undefined : session.pending.get(id);
        if (!pending) return ctx.log({ type: "unmatchedResponse", command });
        session.pending.delete(id);
        clearTimeout(pending.timer);
        if (record.success === true) pending.resolve(record.data);
        else pending.reject(piError(command ?? "request", summarize(record.error)));
      };

      // ---- run end ------------------------------------------------------------------------------------------------------
      const failFrame = (error, extra = {}) => {
        const retry = retryFor(error.message);
        return {
          ok: false,
          result: { reason: "failed", threadDisposition: "reusable", ...(retry ? { retry } : {}), ...extra },
          error: { method: "send", cause: { name: error.name ?? "Error", message: error.message ?? String(error), kind: error.kind } },
        };
      };

      const finish = (session, frame) => {
        const run = session.run;
        if (!run || run.done) return;
        run.done = true;
        clearTimeout(run.settleTimer);
        session.run = null;
        const usage = run.compactUsage ?? usageOf(run.usage, session.contextWindow);
        const withUsage = usage && frame.result ? { ...frame, result: { ...frame.result, usage } } : frame;
        if (withUsage.result?.usage) session.lastUsage = withUsage.result.usage;
        emit(run, { type: "runDone", sendId: run.sendId, ...withUsage });
        run.ended?.();
      };

      const resultFrame = (run) => {
        if (run.cancelling || run.nativeAborted) return { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } };
        if (run.failure !== null) {
          const error = Object.assign(new Error(run.failure), { name: "PiTurnError", kind: kindOf(run.failure) });
          return failFrame(error);
        }
        return { ok: true, result: { reason: "completed", threadDisposition: "reusable" } };
      };

      const lose = (session, cause, error = hostError("PiServerLost", "Pi stopped. Your work in the project is kept; send your message again.", "engine")) => {
        if (session.closing || session.broken) return;
        session.broken = true;
        ctx.log({ type: "piLost", message: String(cause?.message ?? cause) });
        failPending(session, error);
        if (session.run) finish(session, failFrame(error, { threadDisposition: "broken" }));
        void Promise.resolve(session.proc.kill()).catch(() => {});
      };

      /**
       * Reads the entries the run added: the first user message is the run's turn id (Pi exposes no native turn id), and the
       * leaf moves on. A failed read leaves the leaf unknown, so the next capture only re-syncs it and names no turn.
       */
      const capture = async (session) => {
        const since = session.leaf;
        try {
          const data = await call(session, { type: "get_entries", ...(since === undefined ? {} : { since }) }, 5_000);
          if (typeof data?.leafId === "string") session.leaf = data.leafId;
          if (since === undefined) return undefined;
          const users = (Array.isArray(data?.entries) ? data.entries : []).filter(isUserEntry);
          return users[0]?.id;
        } catch (cause) {
          ctx.log({ type: "entriesFailed", message: String(cause?.message ?? cause) });
          session.leaf = undefined;
          return undefined;
        }
      };

      const finalize = async (session, run, frame) => {
        if (session.run !== run || run.finalizing) return;
        run.finalizing = true;
        const turnId = await capture(session);
        if (session.run !== run) return;
        if (turnId !== undefined) session.turns.push(turnId);
        if (turnId !== undefined || run.sessionChanged) emit(run, { type: "session", sendId: run.sendId, engineSessionId: session.engineSessionId, ...(turnId === undefined ? {} : { turnId }) });
        finish(session, frame ?? resultFrame(run));
      };

      /** After `agent_settled`: Pi is done only when it says it is idle with nothing queued (T3 settle probe). */
      const probeState = async (session, run) => {
        for (let attempt = 1; ; attempt += 1) {
          try {
            const state = await call(session, { type: "get_state" }, probeTimeoutMs);
            recordContextWindow(session, state?.model);
            return state;
          } catch (cause) {
            if (session.run !== run) return undefined;
            if (attempt >= PROBE_ATTEMPTS) {
              ctx.log({ type: "settleProbeFailed", message: String(cause?.message ?? cause) });
              const error = hostError("PiSettleProbe", "Pi did not answer after the turn; its process was stopped.", "engine");
              session.broken = true;
              failPending(session, error);
              finish(session, failFrame(error, { threadDisposition: "broken" }));
              void Promise.resolve(session.proc.kill()).catch(() => {});
              return undefined;
            }
            await delay(PROBE_RETRY_MS);
          }
        }
      };

      const settle = async (session, run) => {
        if (run.settling) {
          run.settleAgain = true;
          return;
        }
        run.settling = true;
        try {
          for (;;) {
            run.settleAgain = false;
            const state = await probeState(session, run);
            if (state === undefined || session.run !== run) return;
            const busy = state.isStreaming === true || state.isCompacting === true || (num(state, "pendingMessageCount") ?? 0) > 0;
            const file = str(state, "sessionFile");
            // An extension may move the thread to another session file (ctx.newSession); the core is told.
            if (file !== undefined && file !== session.engineSessionId) {
              session.engineSessionId = file;
              run.sessionChanged = true;
            }
            if (run.settleAgain) continue;
            if (busy || run.pendingPrompts > 0) {
              run.settleWhenAcked = run.pendingPrompts > 0; // otherwise the next agent_settled probes again
              return;
            }
            return void (await finalize(session, run));
          }
        } finally {
          run.settling = false;
        }
      };

      // ---- events -------------------------------------------------------------------------------------------------------
      const handleEvent = (session, event) => {
        const type = str(event, "type");
        if (type === "response") return onResponse(session, event);
        if (type === "extension_ui_request") return onExtensionUi(session, event);
        const run = session.run;
        if (type === "compaction_start") session.compacting = true;
        if (type === "compaction_end") session.compacting = false;
        if (!run) {
          // Agent work Pi began on its own (an extension): its tools would run unseen, so the session is stopped (T3).
          if (type === "agent_start") {
            lose(session, new Error("Pi started agent work outside a run."));
          }
          return;
        }
        if (type === "compaction_end") {
          const errorMessage = str(event, "errorMessage")?.trim();
          if (event.aborted === true) {
            if (run.cancelling) run.nativeAborted = true;
            else run.failure ??= errorMessage || "Context compaction was aborted.";
          } else if (errorMessage) {
            run.failure = errorMessage;
          } else if (run.kind === "compact") {
            const afterTokens = num(event.result, "estimatedTokensAfter") ?? num(event.result, "tokensAfter");
            const compactUsage = {
              compacted: true,
              ...(afterTokens !== undefined ? { totalTokens: afterTokens } : {}),
              ...(session.contextWindow !== undefined ? { contextWindow: session.contextWindow } : {}),
            };
            if (compactUsage.totalTokens !== undefined || compactUsage.contextWindow !== undefined) {
              run.compactUsage = compactUsage;
            }
          }
        }
        if (type === "agent_start") {
          run.sawActivity = true;
          run.nativeAborted = false;
          clearTimeout(run.settleTimer);
        }
        if (type === "message_end" && str(event.message, "role") === "assistant") {
          const u = event.message.usage;
          if (isObject(u)) {
            const sum = (run.usage ??= { input: 0, output: 0, cacheRead: 0, reasoning: 0 });
            sum.input += num(u, "input") ?? 0;
            sum.output += num(u, "output") ?? 0;
            sum.cacheRead += num(u, "cacheRead") ?? 0;
            sum.reasoning += num(u, "reasoning") ?? 0;
          }
          if (str(event.message, "stopReason") === "error") run.failure = str(event.message, "errorMessage") ?? "Pi reported a model error.";
        }
        // Pi retries a failed provider request itself; a retry that succeeds supersedes the failure.
        if (type === "auto_retry_end") run.failure = event.success === true ? null : (str(event, "finalError") ?? "Pi auto-retry failed.");
        // agent_end repeats the whole conversation (every message already streamed as its own event): it would grow without
        // bound toward the 8 MiB frame limit, so only its type is forwarded.
        const update = type === "agent_end" ? { type: "agent_end" } : event;
        emit(run, { type: "delta", sendId: run.sendId, update });
        if (type === "agent_end" && run.kind === "prompt") {
          // An older Pi (0.73.1 was observed) has no agent_settled; if none follows, the settle probe still decides whether Pi is idle.
          clearTimeout(run.settleTimer);
          run.settleTimer = setTimeout(() => void settle(session, run), settleFallbackMs);
          run.settleTimer.unref?.();
        }
        if (type === "agent_settled") {
          clearTimeout(run.settleTimer);
          if (event.aborted === true) run.nativeAborted = true;
          if (run.kind === "prompt") void settle(session, run);
        }
      };

      // Dialogs wait for an answer from a person; this host has none to ask, so they are cancelled and never auto-confirmed.
      const onExtensionUi = (session, event) => {
        const method = str(event, "method");
        if (method === "select" || method === "confirm" || method === "input" || method === "editor") {
          ctx.log({ type: "extensionDialogCancelled", method });
          const id = str(event, "id");
          if (id !== undefined) {
            try {
              write(session, { type: "extension_ui_response", id, cancelled: true });
            } catch {
              // the exit path reports the loss
            }
          }
          return;
        }
        if (method === "notify" && session.run) emit(session.run, { type: "delta", sendId: session.run.sendId, update: event });
      };

      const pump = async (session) => {
        const frame = recordFramer();
        try {
          for await (const chunk of session.proc.stdout) {
            const { lines, dropped } = frame(String(chunk));
            if (dropped > 0) ctx.log({ type: "recordDropped", count: dropped });
            for (const line of lines) {
              let record;
              try {
                record = JSON.parse(line);
              } catch {
                ctx.log({ type: "nonJsonLine", length: line.length });
                continue;
              }
              if (isObject(record)) handleEvent(session, record);
            }
          }
        } catch (cause) {
          return lose(session, cause);
        }
        lose(session, new Error("Pi closed its output."));
      };

      // ---- session ------------------------------------------------------------------------------------------------------
      const startProcess = (request, session, launched) => {
        const { cwd, confinement } = request;
        const prefix = confinement?.argvPrefix;
        if (prefix !== undefined && !(Array.isArray(prefix) && prefix.length > 0 && prefix.every((p) => typeof p === "string" && p.length > 0))) {
          throw hostError("InvalidConfinement", "confinement.argvPrefix must be a list of non-empty strings.", "invalid_request");
        }
        const forking = session.forkFrom !== undefined;
        const extra = forking ? withoutToolAndExtensionArgs(launched.args) : [...launched.args, ...(launched.extensionPath === undefined ? [] : ["--extension", launched.extensionPath])];
        const fromCore = confinement?.env !== undefined;
        const env = {};
        for (const [name, value] of Object.entries(fromCore ? confinement.env : process.env)) if (typeof value === "string") env[name] = value;
        // The extension's own variable (the path of its endpoint file); a fork runs no extension.
        if (!forking) Object.assign(env, launched.extensionEnv);
        const binary = request.options?.piPath ?? "pi";
        const launch = prefix === undefined ? piLaunch(binary, env) : { command: binary, args: [] };
        const [command, ...head] = prefix === undefined ? [launch.command, ...launch.args] : [...prefix, binary];
        // A throwaway process (the model list) keeps no session file and stays off the network of its own (T3 mcpInjection.ts).
        const args = [
          ...head,
          "--mode",
          "rpc",
          ...(session.ephemeral === true ? ["--no-session"] : session.resumeFile === undefined ? [] : ["--session", session.resumeFile]),
          ...extra,
          ...((session.ephemeral === true || forking) && !extra.includes("--offline") ? ["--offline"] : []),
          // A fork reads and writes a session file only: no extension, no tool (T3 forkSessionIntoCwd, `--fork` uses Pi's own session copy).
          ...(forking ? ["--no-extensions", "--no-tools", "--fork", session.forkFrom] : []),
        ];
        try {
          return spawn({ command, args, cwd: confinement?.cwd ?? cwd, env });
        } catch (cause) {
          throw spawnError(cause);
        }
      };

      const spawnError = (cause) => {
        if (owned.has(cause)) return cause;
        if (cause?.code === "ENOENT") return hostError("PiNotFound", "Pi is not installed or not on PATH.", "engine");
        return hostError("PiStartFailed", `Pi did not start${cause?.message ? `: ${cause.message}` : "."}`, "engine", cause);
      };

      /**
       * The session tree at open and rollback. A Pi without `get_entries` (observed on 0.73.1, which answers "Unknown command" without an id)
       * cannot give the turn list, so it is refused by name instead of failing as a bare RPC error.
       */
      const readEntries = async (session) => {
        try {
          return await call(session, { type: "get_entries" });
        } catch (cause) {
          if (/unknown command/i.test(String(cause?.message))) {
            throw hostError("PiTooOld", "This Pi does not support get_entries, which Orbyn reads the session tree with. Update Pi.", "engine", cause);
          }
          throw cause;
        }
      };

      const isUserEntry = (entry) => entry?.type === "message" && str(entry.message, "role") === "user" && typeof entry.id === "string";

      /** Every user message on the active branch, oldest first: after a resume each counts as a turn (steered ones too). */
      const branchTurns = (data) => {
        const entries = Array.isArray(data?.entries) ? data.entries : [];
        const byId = new Map(entries.filter((e) => typeof e?.id === "string").map((e) => [e.id, e]));
        const chain = [];
        for (let id = str(data, "leafId"); id !== undefined && byId.has(id) && chain.length <= entries.length; ) {
          chain.push(byId.get(id));
          id = byId.get(id).parentId ?? undefined;
        }
        return chain.reverse().filter(isUserEntry).map((e) => e.id);
      };

      /** Makes Pi use the model and thinking level asked for, comparing with what Pi reports now (an extension can change either). */
      const applySelection = async (session, selection = {}, known) => {
        const model = selection.model ?? session.options.model;
        const effort = selection.effort ?? session.options.effort;
        if (model === undefined && effort === undefined) return;
        if (effort !== undefined && !THINKING_LEVELS.has(effort)) throw hostError("InvalidEffort", `Pi does not know the thinking level '${effort}'.`, "invalid_request");
        const state = known ?? (await call(session, { type: "get_state" }));
        recordContextWindow(session, state?.model);
        let resetThinking = false;
        if (model !== undefined) {
          const live = `${str(state.model, "provider")}/${str(state.model, "id")}`;
          if (live !== model) {
            let parsed = resolveModelSlug(model, session.models);
            if (parsed === null || !session.models?.some((m) => `${str(m, "provider")}/${str(m, "id")}` === model)) {
              session.models = (await call(session, { type: "get_available_models" }))?.models;
              parsed = resolveModelSlug(model, session.models);
            }
            if (parsed === null) throw hostError("InvalidModel", `Pi model '${model}' must use provider/model format.`, "invalid_request");
            const selected = await call(session, { type: "set_model", provider: parsed.provider, modelId: parsed.modelId });
            recordContextWindow(session, selected);
            resetThinking = true; // Pi resets thinking to the new model's default (T3)
          }
        }
        if (effort !== undefined && (resetThinking || str(state, "thinkingLevel") !== effort)) await call(session, { type: "set_thinking_level", level: effort });
      };

      /**
       * The prompt text with each attachment's path listed after it, and the native images (T3 adapter.ts resolvePromptPayload and
       * provider-core attachmentPrompt.ts): a gif, jpeg, png or webp also goes to Pi as `{type: "image", data: base64, mimeType}`.
       */
      const promptPayload = async (text, attachments) => {
        if (attachments === undefined) return { text, images: [] };
        if (!Array.isArray(attachments)) throw hostError("InvalidMessage", "message.attachments must be a list.", "invalid_request");
        if (attachments.length > MAX_ATTACHMENTS) throw hostError("InvalidAttachment", `At most ${MAX_ATTACHMENTS} attachments are allowed.`, "invalid_request");
        const images = [];
        let message = text;
        for (const attachment of attachments) {
          const path = typeof attachment === "string" ? attachment : attachment?.path;
          if (typeof path !== "string" || path === "") throw hostError("InvalidAttachment", "an attachment needs a path.", "invalid_request");
          const given = typeof attachment === "object" ? attachment.mimeType : undefined;
          const mimeType = (typeof given === "string" && given !== "" ? given : IMAGE_TYPES.get(extname(path).toLowerCase()))?.toLowerCase();
          const native = mimeType !== undefined && NATIVE_IMAGES.has(mimeType);
          const name = typeof attachment === "object" && typeof attachment.name === "string" && attachment.name !== "" ? attachment.name : basename(path);
          if (native) {
            try {
              if ((await stat(path)).size > MAX_IMAGE_BYTES) throw hostError("InvalidAttachment", `The image ${name} is over 10 MiB.`, "invalid_request");
              images.push({ type: "image", data: (await readFile(path)).toString("base64"), mimeType });
            } catch (cause) {
              throw owned.has(cause) ? cause : hostError("InvalidAttachment", `Could not read attachment ${name}.`, "invalid_request");
            }
          } else {
            // Pi gets only the path of a file; it must at least exist so the model is not pointed at nothing.
            await stat(path).catch(() => {
              throw hostError("InvalidAttachment", `Could not read attachment ${name}.`, "invalid_request");
            });
          }
          const context = `[Attached ${native ? "image" : "file"} "${name}" is saved at: ${path}]`;
          message = message ? `${message}\n\n${context}` : context;
        }
        return { text: message, images };
      };

      /** A short-lived Pi process (the model list, a fork) with its own pending table, started now and read by `pump`. */
      const throwaway = async (request, flags) => {
        const launched = await verifyLaunch(request.options);
        const session = {
          id: undefined, cwd: request.cwd, options: {}, proc: undefined, pending: new Map(), nextId: 0, run: null, compacting: false,
          closing: false, broken: false, ...flags,
        };
        session.proc = startProcess(request, session, launched);
        void pump(session);
        void Promise.resolve(session.proc.exited).then((exit) =>
          exit?.error ? lose(session, exit.error, spawnError(exit.error)) : lose(session, new Error(`Pi exited (${exit?.code ?? exit?.signal ?? "unknown"}).`)),
        );
        return session;
      };

      /**
       * Removes the uncut copy a `pi --fork` leaves beside the cut file (issue #2732). Only a regular file in the source's own sessions
       * folder that is a session of its own (a header id that is neither the source's nor the kept file's) and is not the kept file or
       * the source is ever removed; anything else is left and logged.
       */
      const removeUncutCopy = async (uncut, source, kept) => {
        const skip = (reason) => ctx.log({ type: "forkCopyKept", reason });
        try {
          if (uncut === source || uncut === kept || !uncut.endsWith(".jsonl")) return skip("not a separate copy");
          const folder = await realpath(dirname(uncut));
          if (!sameFile(folder, await realpath(dirname(source)))) return skip("outside the session folder");
          if (!(await lstat(uncut)).isFile()) return skip("not a regular file");
          const headerId = async (file) => {
            const handle = await openFile(file, "r");
            try {
              const { bytesRead, buffer } = await handle.read(Buffer.alloc(65_536), 0, 65_536, 0);
              const header = JSON.parse(buffer.toString("utf8", 0, bytesRead).split("\n")[0]);
              return header?.type === "session" && typeof header.id === "string" ? header.id : undefined;
            } finally {
              await handle.close();
            }
          };
          const id = await headerId(uncut);
          if (id === undefined) return skip("no session header");
          if (id === (await headerId(source).catch(() => undefined)) || (kept !== undefined && id === (await headerId(kept).catch(() => undefined)))) return skip("same session id");
          await unlink(uncut);
        } catch (cause) {
          skip(cause?.code ?? "unreadable");
        }
      };

      const closeProcess = async (session) => {
        session.closing = true;
        failPending(session, hostError("PiServerLost", "Pi was closed.", "session_lost"));
        await Promise.resolve(session.proc.kill()).catch(() => {});
      };

      /** Sends a prompt (Pi queues it as a steer if the agent is running) and waits for Pi to accept or refuse it. */
      const promptAck = async (session, run, text, images = []) => {
        run.pendingPrompts += 1;
        try {
          return await call(session, { type: "prompt", message: text, streamingBehavior: "steer", ...(images.length === 0 ? {} : { images }) });
        } finally {
          run.pendingPrompts -= 1;
          if (run.pendingPrompts === 0 && run.settleWhenAcked && session.run === run && !run.done) {
            run.settleWhenAcked = false;
            void settle(session, run);
          }
        }
      };

      return {
        async handle(request) {
          switch (request.type) {
            case "open": {
              const { sessionId, cwd, options = {}, operation } = request;
              if (sessions.has(sessionId)) throw hostError("SessionOpen", "this session is already open", "invalid_request");
              if (operation === "fork") throw hostError("UnsupportedFork", "Pi forks through the fork request on an open session, not through open.", "unsupported");
              if (operation === "resume" && typeof request.engineSessionId !== "string") throw hostError("InvalidOpen", "resume needs engineSessionId.", "invalid_request");
              const session = {
                id: sessionId, cwd, options, proc: undefined, pending: new Map(), nextId: 0, engineSessionId: undefined, leaf: undefined, turns: [],
                run: null, compacting: false, closing: false, broken: false, models: undefined, contextWindow: undefined, confinement: request.confinement,
                resumeFile: operation === "resume" ? request.engineSessionId : undefined,
              };
              const launched = await verifyLaunch(options); // immediately before the launch
              session.proc = startProcess(request, session, launched);
              void pump(session);
              void Promise.resolve(session.proc.exited).then((exit) =>
                exit?.error ? lose(session, exit.error, spawnError(exit.error)) : lose(session, new Error(`Pi exited (${exit?.code ?? exit?.signal ?? "unknown"}).`)),
              );
              try {
                const state = await call(session, { type: "get_state" }, startTimeoutMs);
                recordContextWindow(session, state?.model);
                const file = str(state, "sessionFile");
                if (file === undefined) throw hostError("PiSession", "Pi returned no persisted session file.", "engine");
                if (session.resumeFile !== undefined && resolve(cwd ?? ".", file) !== resolve(cwd ?? ".", session.resumeFile)) {
                  throw hostError("PiSessionLost", "Pi opened a different session than the one asked for.", "session_lost");
                }
                session.engineSessionId = file;
                const entries = await readEntries(session);
                session.leaf = str(entries, "leafId");
                session.turns = branchTurns(entries);
                await applySelection(session, {}, state);
              } catch (cause) {
                await closeProcess(session);
                throw owned.has(cause) ? cause : spawnError(cause);
              }
              sessions.set(sessionId, session);
              return { engineSessionId: session.engineSessionId };
            }
            case "send": {
              const session = sessionOf(request.sessionId);
              const message = request.message;
              const text = typeof message === "string" ? message : message?.text;
              if (typeof text !== "string") throw hostError("InvalidMessage", "message must be text.", "invalid_request");
              const compact = parseCompactCommand(text);
              const wanted = typeof message === "object" ? message.attachments : undefined;
              if (compact && Array.isArray(wanted) && wanted.length > 0) throw hostError("InvalidAttachment", "/compact takes no attachments.", "invalid_request");
              const plain = compact || wanted === undefined || (Array.isArray(wanted) && wanted.length === 0); // no await then: a send stays one synchronous step
              const payload = plain ? { text, images: [] } : await promptPayload(text, wanted);
              // The files are read first; the checks and the run follow with no await between them, so two sends cannot both pass.
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              if (session.run) throw hostError("RunInProgress", "a run is already open on this session", "invalid_request");
              const run = {
                sendId: request.id, kind: compact ? "compact" : "prompt", open: false, buffer: [], done: false, failure: null, usage: undefined,
                cancelling: false, nativeAborted: false, sawActivity: false, pendingPrompts: 0, settling: false, settleAgain: false, settleWhenAcked: false,
              };
              session.run = run;
              try {
                if (compact) {
                  // The response to `compact` comes when compaction ends, so it settles the run and is not awaited here.
                  const record = { type: "compact", ...(compact.customInstructions === undefined ? {} : { customInstructions: compact.customInstructions }) };
                  const pending = call(session, record, COMPACT_TIMEOUT_MS);
                  void pending.then(
                    (data) => {
                      if (run.failure === null && !run.cancelling && !run.nativeAborted && run.compactUsage === undefined) {
                        const afterTokens = num(data, "estimatedTokensAfter") ?? num(data, "tokensAfter");
                        const compactUsage = {
                          compacted: true,
                          ...(afterTokens !== undefined ? { totalTokens: afterTokens } : {}),
                          ...(session.contextWindow !== undefined ? { contextWindow: session.contextWindow } : {}),
                        };
                        if (compactUsage.totalTokens !== undefined || compactUsage.contextWindow !== undefined) {
                          run.compactUsage = compactUsage;
                        }
                      }
                      return finalize(session, run);
                    },
                    // a cancel that stopped Pi ends the run itself
                    (cause) => (run.stopped ? undefined : finalize(session, run, run.cancelling ? { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } } : failFrame(cause))),
                  );
                } else {
                  await applySelection(session, request.options);
                  const ack = await promptAck(session, run, payload.text, payload.images);
                  if (str(ack, "disposition") === "handled" && !run.sawActivity) void settle(session, run); // an extension command: no agent run follows
                }
              } catch (cause) {
                if (session.run === run) session.run = null;
                throw owned.has(cause) ? cause : spawnError(cause);
              }
              setImmediate(() => {
                run.open = true;
                for (const frame of run.buffer.splice(0)) ctx.send(frame);
              });
              return { runId: `run-${request.id}`, engineSessionId: session.engineSessionId };
            }
            case "steer": {
              const session = runOf(request.sendId);
              if (!session || session.broken || session.run.kind !== "prompt" || session.run.cancelling) return { outcome: "rejected", messageId: request.messageId };
              try {
                const ack = await promptAck(session, session.run, request.text);
                return { outcome: str(ack, "disposition") === "queued" ? "queued" : "accepted", messageId: request.messageId };
              } catch (cause) {
                ctx.log({ type: "steerRejected", kind: cause?.kind });
                return { outcome: "rejected", messageId: request.messageId };
              }
            }
            case "cancel": {
              const session = runOf(request.sendId);
              if (!session || session.broken) return { cancelled: false };
              const run = session.run;
              run.cancelling = true;
              if (run.kind === "compact" || session.compacting) {
                // A plain abort misses compaction, so Pi is stopped; the session reopens from its file (T3).
                run.stopped = true;
                session.broken = true;
                failPending(session, hostError("PiServerLost", "Pi was stopped.", "cancelled"));
                await Promise.resolve(session.proc.kill()).catch(() => {});
                finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "broken" } });
                return { cancelled: true };
              }
              const ended = new Promise((resolveEnded) => (run.ended = resolveEnded));
              // Abort leaves queued steers for Pi's next prompt, so Stop clears them first; older Pi rejects clear_queue.
              await call(session, { type: "clear_queue" }, probeTimeoutMs).catch(() => {});
              try {
                await call(session, { type: "abort" });
              } catch (cause) {
                run.cancelling = false;
                throw cause;
              }
              await within(ended, cancelGraceMs);
              if (session.run === run) await finalize(session, run, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
              return { cancelled: true };
            }
            case "respond": {
              // Pi has no permission or question frames here (see the header); nothing is ever pending.
              ctx.log({ type: "lateRespond", requestId: request.requestId });
              return null;
            }
            case "rollback": {
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              if (session.run) throw hostError("RunInProgress", "Cannot roll back while a run is active.", "invalid_request");
              let entryId;
              let keptCount;
              if (request.beforeTurn !== undefined) {
                if (request.toTurn !== undefined) throw hostError("InvalidRollback", "Specify either toTurn or beforeTurn, not both.", "invalid_request");
                const index = session.turns.indexOf(request.beforeTurn);
                if (index < 0) throw hostError("UnknownTurn", "Pi does not know that turn.", "invalid_request");
                entryId = request.beforeTurn;
                keptCount = index;
              } else {
                const index = session.turns.indexOf(request.toTurn);
                if (index < 0) throw hostError("UnknownTurn", "Pi does not know that turn.", "invalid_request");
                if (index === session.turns.length - 1) return { ok: true, engineSessionId: session.engineSessionId };
                entryId = session.turns[index + 1];
                keptCount = index + 1;
              }
              await verifyLaunch(session.options); // Pi may reload its extensions on a fork: the file is checked again first
              // Pi's fork starts a new session just before the named user message.
              const forked = await call(session, { type: "fork", entryId }, 60_000);
              if (forked?.cancelled === true) return { ok: false };
              const state = await call(session, { type: "get_state" });
              const file = str(state, "sessionFile");
              if (file === undefined) {
                lose(session, new Error("Pi fork returned no session file."));
                throw hostError("PiSession", "Pi fork did not return a persisted session file.", "engine");
              }
              session.engineSessionId = file;
              const entries = await readEntries(session);
              session.leaf = str(entries, "leafId");
              session.turns = branchTurns(entries).slice(0, keptCount);
              return { ok: true, engineSessionId: file };
            }
            case "models": {
              if (request.sessionId !== undefined) {
                // An open session answers from its own Pi.
                const session = sessionOf(request.sessionId);
                if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
                const [listed, state] = await Promise.all([call(session, { type: "get_available_models" }), call(session, { type: "get_state" })]);
                session.models = listed?.models;
                return piModels(listed, state);
              }
              // Without a session, host-wide like Muse: a throwaway `pi --mode rpc --no-session --offline` lists what Pi reports and is stopped.
              const session = await throwaway(
                { cwd: request.cwd, options: { piPath: request.piPath, args: request.args, extensionPath: request.extensionPath, extensionSha256: request.extensionSha256 }, confinement: request.confinement },
                { ephemeral: true },
              );
              try {
                const state = await call(session, { type: "get_state" }, startTimeoutMs);
                const inventory = await call(session, { type: "get_available_models" });
                return piModels(inventory, state);
              } catch (cause) {
                throw owned.has(cause) ? cause : spawnError(cause);
              } finally {
                await closeProcess(session);
              }
            }
            case "fork": {
              // A copy of the session in a new file (T3 adapter.ts forkThread and forkSessionIntoCwd): a throwaway `pi --fork <file>` is cut
              // before the turn after `atTurn` (or not cut at all), and its session file is the result. The open session is left alone.
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              if (session.run) throw hostError("RunInProgress", "Cannot fork while a run is active.", "invalid_request");
              let before;
              if (request.atTurn !== undefined) {
                const index = session.turns.indexOf(request.atTurn);
                if (index < 0) throw hostError("UnknownTurn", "Pi does not know that turn.", "invalid_request");
                before = session.turns[index + 1]; // nothing after the latest turn: the whole session is copied
              }
              const source = session.engineSessionId;
              const copy = await throwaway({ cwd: session.cwd, options: session.options, confinement: session.confinement }, { forkFrom: source });
              let uncut; // the full copy Pi's own `--fork` writes before the cut; only this process's, only when a cut follows
              let kept;
              try {
                if (before !== undefined) {
                  uncut = str(await call(copy, { type: "get_state" }), "sessionFile");
                  const forked = await call(copy, { type: "fork", entryId: before }, 60_000);
                  if (forked?.cancelled === true) throw hostError("PiForkCancelled", "A Pi extension cancelled the session fork.", "engine");
                }
                const file = str(await call(copy, { type: "get_state" }), "sessionFile");
                if (file === undefined || file === source) throw hostError("PiSession", "Pi fork did not create a distinct session file.", "engine");
                kept = file;
                return { engineSessionId: file };
              } catch (cause) {
                throw owned.has(cause) ? cause : spawnError(cause);
              } finally {
                await closeProcess(copy);
                if (uncut !== undefined) await removeUncutCopy(uncut, source, kept);
              }
            }
            case "usage": {
              // The last finished run's total, plus Pi's own counters from `get_session_stats` (T3 adapter.ts tokenUsageFromStats).
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              let stats = null;
              try {
                stats = piStats(await call(session, { type: "get_session_stats" }, probeTimeoutMs));
                recordContextWindow(session, stats?.contextUsage);
              } catch (cause) {
                if (session.broken) throw cause; // a lost Pi is an error; an older Pi without the command, or a slow one, only has no counters
              }
              return { usage: session.lastUsage ?? null, limits: null, stats };
            }
            case "readHistory": {
              // `get_messages` holds only the active branch (T3 adapter.ts readThreadSnapshot); the messages go back as Pi shaped them.
              const session = sessionOf(request.sessionId);
              if (session.broken) throw hostError("PiServerLost", "Pi stopped. Open the session again.", "session_lost");
              const data = await call(session, { type: "get_messages" });
              if (!Array.isArray(data?.messages)) throw hostError("PiHistory", "Pi returned no message list.", "engine");
              if (JSON.stringify(data.messages).length > HISTORY_BUDGET_BYTES) throw hostError("HistoryTooLarge", "This conversation is too large to read in one piece.", "host");
              return data.messages;
            }
            case "closeSession": {
              const session = sessions.get(request.sessionId);
              if (!session) return null;
              sessions.delete(request.sessionId);
              if (session.run && !session.broken) {
                const run = session.run;
                run.cancelling = true;
                if (run.kind === "prompt") {
                  await call(session, { type: "clear_queue" }, probeTimeoutMs).catch(() => {});
                  await call(session, { type: "abort" }, probeTimeoutMs).catch(() => {});
                }
                finish(session, { ok: true, result: { reason: "cancelled", threadDisposition: "reusable" } });
              }
              await closeProcess(session);
              return null;
            }
            default:
              throw hostError("UnsupportedRequest", `unsupported request ${request.type}`, "unsupported");
          }
        },
        async close() {
          for (const session of sessions.values()) await closeProcess(session);
          sessions.clear();
        },
      };

    },
  };
}
