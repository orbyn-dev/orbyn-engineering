import { createHash } from "node:crypto";
import { lstat, readFile, realpath, stat } from "node:fs/promises";
import { isAbsolute } from "node:path";

export const SDK_VERSION = "1.0.0"; // the Pi the T3 recordings were made with; there is no SDK, only the person's own binary

export const START_TIMEOUT_MS = 60_000;
export const REQUEST_TIMEOUT_MS = 30_000;
export const PROBE_TIMEOUT_MS = 2_000;
export const SETTLE_FALLBACK_MS = 1_500; // Pi 0.73.1 never sends agent_settled: agent_end alone starts the settle probe after this long
export const PROBE_ATTEMPTS = 3;
export const PROBE_RETRY_MS = 100;
export const COMPACT_TIMEOUT_MS = 10 * 60_000;
export const CANCEL_GRACE_MS = 5_000;
export const KILL_GRACE_MS = 1_000;
export const ASYNC_SUBAGENT_WAKE_GRACE_MS = 5_000;
export const ONE_SHOT_TIMEOUT_MS = 180_000;
export const RUNTIME_MODE_ENV = "ORBYN_PI_RUNTIME_MODE";
export const T3_RUNTIME_MODE_ENV = "T3_PI_RUNTIME_MODE";
export const EXTENSION_PATH_ENV = "ORBYN_PI_EXTENSION_PATH";
export const RUNTIME_MODE_COMMAND = "orbyn-runtime-mode";
export const SERVICE_TIER_COMMAND = "orbyn-service-tier";
export const PREPARED_COMPACTION_COMMAND = "orbyn-prepared-compaction";
export const COMPACTION_POINT_COMMAND = "orbyn-compaction-point";
export const COMPACTION_POINT_STATUS = "orbyn-compaction-point";
export const T3_COMPACTION_POINT_STATUS = "t3-compaction-point";
export const MAX_ATTACHMENTS = 100; // T3 contracts: PROVIDER_SEND_TURN_MAX_ATTACHMENTS
export const MAX_IMAGE_BYTES = 10 * 1024 * 1024; // PROVIDER_SEND_TURN_MAX_IMAGE_BYTES
export const IMAGE_TYPES = new Map([[".gif", "image/gif"], [".jpg", "image/jpeg"], [".jpeg", "image/jpeg"], [".png", "image/png"], [".webp", "image/webp"]]);
export const NATIVE_IMAGES = new Set(IMAGE_TYPES.values()); // PROVIDER_SEND_TURN_SUPPORTED_IMAGE_MIME_TYPES
export const HISTORY_BUDGET_BYTES = 6 * 1024 * 1024; // the same limit as the other families' history, under the 8 MiB frame cap
export const MAX_RECORD_CHARS = 7 * 1024 * 1024; // a frame over 8 MiB is a protocol error (docs/engine-host-protocol.md)
export const THINKING_ORDER = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
export const THINKING_LEVELS = new Set(THINKING_ORDER);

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
export const PI_ARGUMENTS_WITHOUT_VALUES = new Set([
  "--no-approve", "-na", "--no-builtin-tools", "-nbt", "--no-context-files", "-nc", "--no-extensions", "-ne", "--no-mcp", "--no-prompt-templates", "-np",
  "--no-skills", "-ns", "--no-themes", "--no-tools", "-nt", "--offline", "--verbose",
]);
const ARGS_WITHOUT_VALUES = PI_ARGUMENTS_WITHOUT_VALUES;

export const owned = new WeakSet();
export const hostError = (name, message, kind, cause) => {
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
export const sameFile = (a, b) => (process.platform === "win32" ? a.toLowerCase() === b.toLowerCase() : a === b);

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
export function withoutToolAndExtensionArgs(args) {
  const out = [];
  for (let i = 0; i < args.length; i += 1) {
    const arg = args[i];
    if (["--tools", "-t", "--exclude-tools", "-xt", "--extension", "-e"].includes(arg)) {
      i += 1;
      continue;
    }
    if (["--no-tools", "-nt", "--no-builtin-tools", "-nbt", "--no-extensions", "-ne", "--no-mcp"].includes(arg)) continue;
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

/** Normalizes Orbyn or T3 runtime mode names to Orbyn's canonical set (`supervised`, `auto-edits`, `full-access`). */
export function normalizeRuntimeMode(value) {
  if (value === undefined || value === null) return undefined;
  if (typeof value !== "string") throw hostError("InvalidRuntimeMode", "runtimeMode must be a string.", "invalid_request");
  const raw = value.trim().toLowerCase();
  if (raw === "supervised" || raw === "approval-required" || raw === "auto") return "supervised";
  if (raw === "auto-edits" || raw === "auto-accept-edits") return "auto-edits";
  if (raw === "full-access" || raw === "full") return "full-access";
  throw hostError("InvalidRuntimeMode", `Pi does not know the runtime mode '${value}'.`, "invalid_request");
}

/** Maps Orbyn's canonical runtime mode to T3's `T3_PI_RUNTIME_MODE` value for compatibility. */
export function t3RuntimeMode(mode) {
  if (mode === "supervised") return "approval-required";
  if (mode === "auto-edits") return "auto-accept-edits";
  return mode;
}
