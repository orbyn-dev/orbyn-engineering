import { realpath } from "node:fs/promises";
import {
  AUTH,
  LIMIT,
  ONE_SHOT_TIMEOUT_MS,
  START_TIMEOUT_MS,
  hostError,
  museError,
} from "./helpers.mjs";
import { startMuseProcess } from "./lifecycle.mjs";

function mapTurnFailure(completed) {
  const error = completed?.error;
  const message = error?.message ?? completed?.reason ?? `Muse oneShot turn ${String(completed?.terminal ?? "failed")}.`;
  if (completed?.terminal === "cancelled") {
    return hostError("MuseOneShotCancelled", message, "cancelled");
  }
  if (error?.quota !== undefined || LIMIT.test(message)) {
    return hostError("MuseOneShotRateLimit", message, "rate_limit");
  }
  if (error?.kind === "authRequired" || AUTH.test(message)) {
    return hostError("MuseOneShotAuth", message, "auth");
  }
  return hostError("MuseOneShotFailed", message, "engine");
}

/**
 * Runs a single read-only, non-interactive `oneShot` text generation turn against `muse serve`.
 * Uses `--disable-shell --disable-write` WITHOUT `--no-session-log` (Muse derives SDK turn/item
 * notifications from its session log), `requestedCapabilities: []`, and `approvalMode: "denyUnmatched"`.
 */
export async function runMuseOneShot({
  sdkModule,
  request,
  ctx,
  startTimeoutMs = START_TIMEOUT_MS,
  oneShotTimeoutMs = ONE_SHOT_TIMEOUT_MS,
  onProcessSpawn,
  onProcessExit,
}) {
  const prompt = typeof request.prompt === "string" ? request.prompt : request.text;
  if (typeof prompt !== "string" || prompt.length === 0) {
    throw hostError("InvalidMessage", "oneShot requires a non-empty prompt.", "invalid_request");
  }
  const cwd = request.cwd ?? process.cwd();
  const options = request.options ?? {};
  const model = request.model ?? options.model;
  const effort = request.effort ?? options.effort;
  const musePath = request.musePath ?? options.musePath;
  const env = options.env ?? request.env;
  const timeoutMs = typeof request.timeoutMs === "number" && request.timeoutMs > 0 ? request.timeoutMs : oneShotTimeoutMs;

  let rejectCompletion = () => {};
  const host = await startMuseProcess({
    sdkModule,
    request: {
      cwd,
      options: {
        ...(musePath !== undefined ? { musePath } : {}),
        ...(env !== undefined ? { env } : {}),
      },
      confinement: request.confinement,
    },
    ctx,
    readOnly: true,
    sessionLogging: true,
    startTimeoutMs,
    onProcessSpawn,
    onProcessExit: (exit) => {
      onProcessExit?.(exit);
      rejectCompletion(hostError("MuseExited", `Muse exited before oneShot completed (${exit?.code ?? exit?.signal}).`, "engine"));
    },
  });

  let timer;
  try {
    const workspaceRoot = await realpath(cwd).catch(() => cwd);
    let sessionId;
    const mintedTurnId = host.connection.mintCommandId();
    let expectedTurnId = mintedTurnId;
    const messages = new Map();

    let settled = false;
    let resolveCompletion = () => {};
    const completion = new Promise((resolve, reject) => {
      resolveCompletion = (value) => {
        if (settled) return;
        settled = true;
        resolve(value);
      };
      rejectCompletion = (err) => {
        if (settled) return;
        settled = true;
        reject(err);
      };
    });
    // Notifications may settle before `turn/start` resolves.
    completion.catch(() => {});

    timer = setTimeout(() => {
      rejectCompletion(hostError("MuseTimeout", "Muse oneShot request timed out.", "network"));
    }, timeoutMs);
    timer.unref?.();

    const rejectInteractive = async (method, params = {}) => {
      if (params.sessionId !== sessionId) return;
      rejectCompletion(hostError("MuseOneShotInteractive", "Muse requested an interactive action during oneShot generation.", "engine"));
      if (method === "approval/requested") {
        const choices = Array.isArray(params.availableChoices) ? params.availableChoices : [];
        const deny = choices.find((c) => c.decision === "denied") ?? choices.find((c) => c.decision === "abort");
        if (deny && params.approvalId !== undefined) {
          await host.connection
            .command("approval/decide", {
              sessionId,
              approvalId: params.approvalId,
              requirementId: params.currentRequirementId,
              choiceId: deny.choiceId,
            })
            .catch(() => {});
        }
      } else if (method === "userInput/requested" && params.userInputId !== undefined) {
        await host.connection
          .command("userInput/cancel", {
            sessionId,
            userInputId: params.userInputId,
            reason: "Orbyn oneShot text generation cannot request user input.",
          })
          .catch(() => {});
      }
    };

    host.connection.onNotification((notification) => {
      try {
        const { method, params = {} } = notification ?? {};
        if (method === "item/started" || method === "item/updated" || method === "item/completed") {
          const item = params.item;
          if (!item || params.sessionId !== sessionId || item.turnId !== expectedTurnId || item.kind !== "agentMessage") return;
          const prev = messages.get(item.itemId);
          const rev = typeof item.revision === "number" ? item.revision : 0;
          const prevRev = typeof prev?.revision === "number" ? prev.revision : -1;
          if (!prev || rev > prevRev) messages.set(item.itemId, item);
          return;
        }
        if (method === "turn/completed") {
          if (params.sessionId !== sessionId || params.turnId !== expectedTurnId) return;
          if (params.terminal === "completed") {
            const answer = [...messages.values()].findLast((item) => !item.retracted);
            if (answer?.truncated) {
              rejectCompletion(hostError("MuseOneShotTruncated", "Muse oneShot returned a truncated response.", "engine"));
            } else if (!answer || typeof answer.text !== "string" || answer.text.trim() === "") {
              rejectCompletion(hostError("MuseOneShotEmpty", "Muse oneShot returned an empty response.", "engine"));
            } else {
              resolveCompletion(answer.text);
            }
          } else {
            rejectCompletion(mapTurnFailure(params));
          }
          return;
        }
        if (method === "approval/requested" || method === "userInput/requested") {
          void rejectInteractive(method, params);
          return;
        }
        if (method === "view/gap" && params.sessionId === sessionId) {
          rejectCompletion(hostError("MuseOneShotGap", "Muse oneShot lost part of its response stream.", "engine"));
        }
      } catch (cause) {
        rejectCompletion(museError(cause));
      }
    });

    host.connection.onProtocolError((err) => rejectCompletion(museError(err)));
    host.connection.onServerRequest(async () => {
      const err = hostError("MuseOneShotInteractive", "Muse oneShot cannot approve interactive server requests.", "engine");
      rejectCompletion(err);
      throw err;
    });
    void host.connection.closed.then(() => {
      rejectCompletion(hostError("MuseClosed", "Muse connection closed before oneShot completed.", "engine"));
    });
    void Promise.resolve(host.exited).then((exit) => {
      rejectCompletion(hostError("MuseExited", `Muse exited before oneShot completed (${exit?.code ?? exit?.signal}).`, "engine"));
    });

    const started = await host.connection.command("session/start", {
      workspaceRoot,
      providerId: "meta",
      ...(model ? { modelId: model } : {}),
      approvalMode: "denyUnmatched",
    });
    sessionId = started?.session?.sessionId;
    if (typeof sessionId !== "string" || sessionId.length === 0) {
      throw hostError("MuseSession", "Muse did not return a session id for oneShot.", "engine");
    }

    const acknowledged = host.connection
      .command(
        "turn/start",
        {
          sessionId,
          input: [{ type: "text", text: prompt }],
          ...(effort ? { reasoningEffort: effort } : {}),
        },
        { commandId: mintedTurnId },
      )
      .then((res) => {
        if (typeof res?.turnId === "string" && res.turnId.length > 0 && messages.size === 0) {
          expectedTurnId = res.turnId;
        }
      });

    const text = await Promise.race([acknowledged.then(() => completion), completion]);
    return { text };
  } catch (cause) {
    throw museError(cause);
  } finally {
    clearTimeout(timer);
    await host.close().catch(() => {});
  }
}
