import {
  ONE_SHOT_TIMEOUT_MS,
  THINKING_LEVELS,
  checkLaunchArgs,
  hostError,
  owned,
  withoutToolAndExtensionArgs,
} from "./launch.mjs";
import { accumulateUsage, isObject, kindOf, resolveModelSlug, str, usageOf } from "./protocol.mjs";
import { createPiRpcChannel, piSpawnError, preparePiLaunch, pumpPiStdout } from "./rpc.mjs";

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
  const safeArgs = withoutToolAndExtensionArgs(checkLaunchArgs(request.args));
  const { command, head, env, cwd } = preparePiLaunch({
    confinement: request.confinement,
    optEnv: request.options?.env ?? request.env,
    piPath: request.piPath,
  });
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
    proc = spawn({ command, args, cwd: cwd ?? request.cwd, env });
  } catch (cause) {
    throw piSpawnError(cause);
  }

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

  const rpc = createPiRpcChannel({
    getProc: () => proc,
    idPrefix: "orbyn-oneshot",
    defaultTimeoutMs: requestTimeoutMs,
    getClosedError: () => lostError,
    unrefTimers: true,
  });

  const failAll = (error) => {
    lostError ??= error;
    rpc.failPending(error);
    rejectSettled(error);
  };

  const onRecord = (record) => {
    const type = str(record, "type");
    if (type === "response") {
      rpc.handleResponse(record);
      return;
    }
    if (type === "extension_ui_request") {
      const method = str(record, "method");
      const id = str(record, "id");
      if (id !== undefined && (method === "select" || method === "confirm" || method === "input" || method === "editor")) {
        try {
          rpc.write({ type: "extension_ui_response", id, cancelled: true });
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

  void pumpPiStdout(proc.stdout, {
    onRecord,
    onError: (cause) => {
      if (!closing) failAll(hostError("PiServerLost", String(cause?.message ?? cause), "engine"));
    },
    onClose: () => {
      if (!closing) failAll(hostError("PiServerLost", "Pi closed its output.", "engine"));
    },
  });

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
      const inventory = await rpc.call({ type: "get_available_models" }).catch(() => {
        if (lostError !== undefined) throw lostError;
        return undefined;
      });
      const parsed = resolveModelSlug(request.model, inventory?.models);
      if (parsed === null) {
        throw hostError("InvalidModel", `Pi model '${request.model}' must use provider/model format.`, "invalid_request");
      }
      await rpc.call({ type: "set_model", provider: parsed.provider, modelId: parsed.modelId });
    }
    if (effort !== undefined) {
      await rpc.call({ type: "set_thinking_level", level: effort }).catch(() => {
        if (lostError !== undefined) throw lostError;
      });
    }
    await rpc.call({ type: "prompt", message: prompt });
    await settled;
    if (turnError !== undefined) {
      throw hostError("PiOneShotError", turnError, kindOf(rawTurnError ?? turnError));
    }
    let text = "";
    try {
      const data = await rpc.call({ type: "get_last_assistant_text" });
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
    rpc.clearPending();
    await Promise.resolve(proc.kill()).catch(() => {});
  }
}
