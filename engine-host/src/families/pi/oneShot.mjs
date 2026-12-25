import { mergeOptionEnv, resolveWindowsLaunch as piLaunch } from "../shared.mjs";
import {
  ONE_SHOT_TIMEOUT_MS,
  THINKING_LEVELS,
  checkLaunchArgs,
  hostError,
  owned,
  withoutToolAndExtensionArgs,
} from "./launch.mjs";
import { accumulateUsage, isObject, kindOf, num, piError, recordFramer, resolveModelSlug, str, summarize, usageOf } from "./protocol.mjs";

function extractAssistantText(message) {
  if (!isObject(message)) return "";
  if (typeof message.content === "string") return message.content;
  if (!Array.isArray(message.content)) return "";
  return message.content
    .filter((part) => isObject(part) && part.type === "text" && typeof part.text === "string")
    .map((part) => part.text)
    .join("");
}

function sanitizeTurnError(errorMessage) {
  const status = typeof errorMessage === "string" ? /^([45]\d\d)\b/.exec(errorMessage.trim())?.[1] : undefined;
  return status === undefined
    ? "Pi could not generate text: the model provider reported an error."
    : `Pi could not generate text: the model provider returned HTTP ${status}.`;
}

export async function runPiOneShot(request, { spawn, requestTimeoutMs, settleFallbackMs, oneShotTimeoutMs = ONE_SHOT_TIMEOUT_MS }) {
  const prompt = request?.prompt;
  if (typeof prompt !== "string" || prompt.trim() === "") {
    throw hostError("InvalidRequest", "one_shot requires a non-empty prompt.", "invalid_request");
  }
  const effort = request.effort;
  if (effort !== undefined && !THINKING_LEVELS.has(effort)) {
    throw hostError("InvalidEffort", `Pi does not know the thinking level '${effort}'.`, "invalid_request");
  }
  const confinement = request.confinement;
  const prefix = confinement?.argvPrefix;
  if (prefix !== undefined && !(Array.isArray(prefix) && prefix.length > 0 && prefix.every((p) => typeof p === "string" && p.length > 0))) {
    throw hostError("InvalidConfinement", "confinement.argvPrefix must be a list of non-empty strings.", "invalid_request");
  }
  const safeArgs = withoutToolAndExtensionArgs(checkLaunchArgs(request.args));
  const fromCore = confinement?.env !== undefined;
  const env = {};
  for (const [name, value] of Object.entries(fromCore ? confinement.env : process.env)) {
    if (typeof value === "string") env[name] = value;
  }
  const optEnv = request.options?.env ?? request.env;
  mergeOptionEnv(env, optEnv, { makeError: hostError });
  if (optEnv?.GH_CONFIG_DIR) {
    for (const k of Object.keys(env)) if (/^(GH_TOKEN|GITHUB_TOKEN|GH_ENTERPRISE_TOKEN|GH_HOST)$/i.test(k)) delete env[k];
  }
  const binary = request.piPath ?? "pi";
  const launch = prefix === undefined ? piLaunch(binary, env) : { command: binary, args: [] };
  const [command, ...head] = prefix === undefined ? [launch.command, ...launch.args] : [...prefix, binary];
  const args = [
    ...head,
    "--mode",
    "rpc",
    "--no-session",
    ...safeArgs,
    ...(safeArgs.includes("--offline") ? [] : ["--offline"]),
    "--no-extensions",
    "--no-tools",
    "--no-mcp",
  ];

  const timeoutMs = typeof request.timeoutMs === "number" && Number.isFinite(request.timeoutMs) && request.timeoutMs > 0
    ? request.timeoutMs
    : oneShotTimeoutMs;

  let proc;
  try {
    proc = spawn({ command, args, cwd: confinement?.cwd ?? request.cwd, env });
  } catch (cause) {
    if (cause?.code === "ENOENT") throw hostError("PiNotFound", "Pi is not installed or not on PATH.", "engine");
    throw hostError("PiStartFailed", `Pi did not start${cause?.message ? `: ${cause.message}` : "."}`, "engine", cause);
  }

  const pending = new Map();
  let nextId = 0;
  let closing = false;
  let settleTimer;
  let overallTimer;
  let resolveSettled;
  let rejectSettled;
  const settled = new Promise((res, rej) => {
    resolveSettled = res;
    rejectSettled = rej;
  });
  settled.catch(() => {});
  let turnError;
  let rawTurnError;
  let lostError;
  let lastAssistantText = "";
  let accumulatedUsage;

  const failAll = (error) => {
    lostError ??= error;
    for (const [, p] of pending) {
      clearTimeout(p.timer);
      p.reject(error);
    }
    pending.clear();
    rejectSettled(error);
  };

  const write = (record) => {
    try {
      proc.write(`${JSON.stringify(record)}\n`);
    } catch (cause) {
      throw piError("write", String(cause?.message ?? cause), "engine");
    }
  };

  const call = (record, ms = requestTimeoutMs) => {
    if (lostError !== undefined) return Promise.reject(lostError);
    const id = `orbyn-oneshot-${++nextId}`;
    return new Promise((resolveCall, rejectCall) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        rejectCall(piError(record.type, `timed out after ${ms}ms`, "network"));
      }, ms);
      timer.unref?.();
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

  const onRecord = (record) => {
    const type = str(record, "type");
    if (type === "response") {
      const commandName = str(record, "command");
      let id = str(record, "id");
      if (id === undefined || !pending.has(id)) {
        id = [...pending].find(([, p]) => p.command === commandName && str(record, "id") === undefined)?.[0];
      }
      const entry = id === undefined ? undefined : pending.get(id);
      if (!entry) return;
      pending.delete(id);
      clearTimeout(entry.timer);
      if (record.success === true) entry.resolve(record.data);
      else entry.reject(piError(commandName ?? "request", summarize(record.error)));
      return;
    }
    if (type === "extension_ui_request") {
      const method = str(record, "method");
      const id = str(record, "id");
      if (id !== undefined && (method === "select" || method === "confirm" || method === "input" || method === "editor")) {
        try {
          write({ type: "extension_ui_response", id, cancelled: true });
        } catch {
          // exit path handles transport loss
        }
      }
      return;
    }
    if (type === "message_end" && str(record.message, "role") === "assistant") {
      accumulatedUsage = accumulateUsage(accumulatedUsage, record.message.usage);
      if (str(record.message, "stopReason") === "error") {
        rawTurnError = str(record.message, "errorMessage");
        turnError = sanitizeTurnError(rawTurnError);
      } else {
        rawTurnError = undefined;
        turnError = undefined;
        const text = extractAssistantText(record.message);
        if (text.length > 0) lastAssistantText = text;
      }
      return;
    }
    if (type === "auto_retry_end") {
      if (record.success === true) {
        turnError = undefined;
        rawTurnError = undefined;
      } else {
        rawTurnError = str(record, "finalError");
        turnError = sanitizeTurnError(rawTurnError);
      }
      return;
    }
    if (type === "agent_end") {
      clearTimeout(settleTimer);
      settleTimer = setTimeout(() => resolveSettled(), settleFallbackMs);
      settleTimer.unref?.();
      return;
    }
    if (type === "agent_settled") {
      clearTimeout(settleTimer);
      resolveSettled();
    }
  };

  void (async () => {
    const frame = recordFramer();
    try {
      for await (const chunk of proc.stdout) {
        const { lines } = frame(String(chunk));
        for (const line of lines) {
          let record;
          try {
            record = JSON.parse(line);
          } catch {
            continue;
          }
          if (isObject(record)) onRecord(record);
        }
      }
    } catch (cause) {
      if (!closing) failAll(hostError("PiServerLost", String(cause?.message ?? cause), "engine"));
      return;
    }
    if (!closing) failAll(hostError("PiServerLost", "Pi closed its output.", "engine"));
  })();

  void Promise.resolve(proc.exited).then((exit) => {
    if (closing) return;
    if (exit?.error?.code === "ENOENT") failAll(hostError("PiNotFound", "Pi is not installed or not on PATH.", "engine"));
    else if (exit?.error) failAll(hostError("PiStartFailed", `Pi did not start: ${exit.error.message}`, "engine", exit.error));
    else failAll(hostError("PiServerLost", `Pi exited (${exit?.code ?? exit?.signal ?? "unknown"}).`, "engine"));
  });

  const timeoutPromise = new Promise((_, rejectTimeout) => {
    overallTimer = setTimeout(() => {
      rejectTimeout(hostError("PiOneShotTimeout", `Pi one_shot timed out after ${timeoutMs}ms.`, "network"));
    }, timeoutMs);
    overallTimer.unref?.();
  });

  const execute = async () => {
    if (typeof request.model === "string" && request.model.trim() !== "" && request.model !== "default") {
      const inventory = await call({ type: "get_available_models" }).catch(() => {
        if (lostError !== undefined) throw lostError;
        return undefined;
      });
      const parsed = resolveModelSlug(request.model, inventory?.models);
      if (parsed === null) {
        throw hostError("InvalidModel", `Pi model '${request.model}' must use provider/model format.`, "invalid_request");
      }
      await call({ type: "set_model", provider: parsed.provider, modelId: parsed.modelId });
    }
    if (effort !== undefined) {
      await call({ type: "set_thinking_level", level: effort }).catch(() => {
        if (lostError !== undefined) throw lostError;
      });
    }
    await call({ type: "prompt", message: prompt });
    await settled;
    if (turnError !== undefined) {
      throw hostError("PiOneShotError", turnError, kindOf(rawTurnError ?? turnError));
    }
    let text = "";
    try {
      const data = await call({ type: "get_last_assistant_text" });
      if (typeof data?.text === "string") text = data.text.trim();
    } catch {
      // Older Pi without get_last_assistant_text falls back to message_end text.
    }
    if (!text) text = lastAssistantText.trim();
    if (!text) {
      throw hostError("PiOneShotError", "Pi returned empty output.", "engine");
    }
    const usage = usageOf(accumulatedUsage);
    return {
      text,
      status: "finished",
      ...(usage !== undefined ? { usage } : {}),
    };
  };

  const runPromise = execute();
  runPromise.catch(() => {});
  try {
    return await Promise.race([runPromise, timeoutPromise]);
  } catch (cause) {
    throw owned.has(cause) ? cause : hostError("PiOneShotError", String(cause?.message ?? cause), "engine", cause);
  } finally {
    closing = true;
    clearTimeout(settleTimer);
    clearTimeout(overallTimer);
    for (const [, p] of pending) clearTimeout(p.timer);
    pending.clear();
    await Promise.resolve(proc.kill()).catch(() => {});
  }
}
