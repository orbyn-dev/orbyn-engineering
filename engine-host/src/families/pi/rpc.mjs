import { mergeOptionEnv, resolveWindowsLaunch as piLaunch } from "../shared.mjs";
import { hostError, owned } from "./launch.mjs";
import { isObject, piError, recordFramer, str, summarize } from "./protocol.mjs";

export function piSpawnError(cause) {
  if (owned.has(cause)) return cause;
  if (cause?.code === "ENOENT") return hostError("PiNotFound", "Pi is not installed or not on PATH.", "engine");
  return hostError("PiStartFailed", `Pi did not start${cause?.message ? `: ${cause.message}` : "."}`, "engine", cause);
}

/** Validates confinement, builds the isolated Pi environment, and resolves Windows launch shims. */
export function preparePiLaunch({ confinement, optEnv, piPath, extraEnv } = {}) {
  const prefix = confinement?.argvPrefix;
  if (prefix !== undefined && !(Array.isArray(prefix) && prefix.length > 0 && prefix.every((p) => typeof p === "string" && p.length > 0))) {
    throw hostError("InvalidConfinement", "confinement.argvPrefix must be a list of non-empty strings.", "invalid_request");
  }
  const fromCore = confinement?.env !== undefined;
  const env = {};
  for (const [name, value] of Object.entries(fromCore ? confinement.env : process.env)) {
    if (typeof value === "string") env[name] = value;
  }
  const added = mergeOptionEnv(env, optEnv, { makeError: hostError });
  if (optEnv?.GH_CONFIG_DIR) {
    for (const k of Object.keys(env)) if (/^(GH_TOKEN|GITHUB_TOKEN|GH_ENTERPRISE_TOKEN|GH_HOST)$/i.test(k)) delete env[k];
  }
  if (extraEnv) Object.assign(env, extraEnv);
  const binary = piPath ?? "pi";
  const launch = prefix === undefined ? piLaunch(binary, env) : { command: binary, args: [] };
  const [command, ...head] = prefix === undefined ? [launch.command, ...launch.args] : [...prefix, binary];
  return { command, head, env, added, cwd: confinement?.cwd };
}

/** JSONL RPC request/response channel for a Pi subprocess. */
export function createPiRpcChannel({ getProc, idPrefix, defaultTimeoutMs, getClosedError, unrefTimers = false, onUnmatchedResponse }) {
  const pending = new Map();
  let nextId = 0;

  const write = (record) => {
    try {
      getProc().write(`${JSON.stringify(record)}\n`);
    } catch (cause) {
      throw piError("write", String(cause?.message ?? cause), "engine");
    }
  };

  const call = (record, timeoutMs = defaultTimeoutMs) => {
    const closedError = getClosedError?.();
    if (closedError !== undefined) return Promise.reject(closedError);
    const id = `${idPrefix}-${++nextId}`;
    return new Promise((resolveCall, rejectCall) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        rejectCall(piError(record.type, `timed out after ${timeoutMs}ms`, "network"));
      }, timeoutMs);
      if (unrefTimers) timer.unref?.();
      pending.set(id, { command: record.type, resolve: resolveCall, reject: rejectCall, timer });
      try {
        write({ ...record, id });
      } catch (cause) {
        clearTimeout(timer);
        pending.delete(id);
        rejectCall(cause);
      }
    });
  };

  const handleResponse = (record) => {
    const command = str(record, "command");
    let id = str(record, "id");
    // Pi echoes the id; a response without one belongs to the oldest request of that command (T3 answers prompts this way).
    if (id === undefined || !pending.has(id)) {
      id = [...pending].find(([, p]) => p.command === command && str(record, "id") === undefined)?.[0];
    }
    const entry = id === undefined ? undefined : pending.get(id);
    if (!entry) {
      onUnmatchedResponse?.(command);
      return;
    }
    pending.delete(id);
    clearTimeout(entry.timer);
    if (record.success === true) entry.resolve(record.data);
    else entry.reject(piError(command ?? "request", summarize(record.error)));
  };

  const failPending = (error) => {
    for (const [, p] of pending) {
      clearTimeout(p.timer);
      p.reject(error);
    }
    pending.clear();
  };

  const clearPending = () => {
    for (const [, p] of pending) clearTimeout(p.timer);
    pending.clear();
  };

  return { write, call, handleResponse, failPending, clearPending };
}

/** Reads LF-delimited JSON objects from Pi's stdout via `recordFramer`. */
export async function pumpPiStdout(stdout, { onRecord, onDropped, onNonJsonLine, onError, onClose }) {
  const frame = recordFramer();
  try {
    for await (const chunk of stdout) {
      const { lines, dropped } = frame(String(chunk));
      if (dropped > 0) onDropped?.(dropped);
      for (const line of lines) {
        let record;
        try {
          record = JSON.parse(line);
        } catch {
          onNonJsonLine?.(line.length);
          continue;
        }
        if (isObject(record)) onRecord(record);
      }
    }
  } catch (cause) {
    onError?.(cause);
    return;
  }
  onClose?.();
}
