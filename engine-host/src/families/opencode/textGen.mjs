import { withTimeout } from "../shared.mjs";
import { ASK_EVERYTHING, ONE_SHOT_TIMEOUT_MS, clientError, hostError, kindOfStatus } from "./server.mjs";

const REJECT_MESSAGE = "Tools are not available while generating text.";

/**
 * Runs a one-shot text generation against an OpenCode server using a temporary session.
 * Subscribes to SSE events *before* creating the session, auto-rejects any `permission.asked`,
 * accumulates `session.text.ended` chunks keyed by `${assistantMessageID}:${ordinal}`,
 * resolves joined trimmed text on `session.execution.succeeded`, and always removes the
 * temporary session in `finally`.
 */
export async function runOneShot({ client, subscribe, cwd, prompt, model, title, timeoutMs = ONE_SHOT_TIMEOUT_MS }) {
  if (typeof prompt !== "string" || prompt.length === 0) {
    throw hostError("InvalidPrompt", "oneShot requires a non-empty prompt.", "invalid_request");
  }

  let sessionID;
  const chunks = new Map();
  let resolveOutcome;
  let rejectOutcome;
  let settled = false;
  const outcome = new Promise((resolve, reject) => {
    resolveOutcome = (v) => {
      if (!settled) {
        settled = true;
        resolve(v);
      }
    };
    rejectOutcome = (e) => {
      if (!settled) {
        settled = true;
        reject(e);
      }
    };
  });
  outcome.catch(() => {});

  const handleEvent = (event) => {
    if (!event || sessionID === undefined) return;
    if (event.type === "__server_lost__") {
      rejectOutcome(hostError("OpenCodeServerLost", "The OpenCode event stream was lost.", "network", event.cause));
      return;
    }
    const data = event.data;
    if (!data || data.sessionID !== sessionID) return;
    switch (event.type) {
      case "session.text.ended": {
        const key = `${data.assistantMessageID ?? ""}:${data.ordinal ?? chunks.size}`;
        if (typeof data.text === "string") chunks.set(key, data.text);
        return;
      }
      case "permission.asked":
        void Promise.resolve()
          .then(() =>
            client.permission.reply({
              sessionID,
              requestID: data.id,
              decision: "reject",
              message: REJECT_MESSAGE,
            }),
          )
          .catch(() => {});
        return;
      case "session.execution.succeeded":
        resolveOutcome([...chunks.values()].join("\n").trim());
        return;
      case "session.execution.failed": {
        const error = data.error ?? {};
        const text = String(error.message ?? "OpenCode could not generate the text.");
        const kind = kindOfStatus(error.status, text);
        rejectOutcome(
          Object.assign(new Error(text), {
            name: "OpenCodeExecutionError",
            kind,
            ...(error.type ? { code: error.type } : {}),
            ...(typeof error.status === "number" ? { status: error.status } : {}),
          }),
        );
        return;
      }
      case "session.execution.interrupted":
        rejectOutcome(hostError("OpenCodeInterrupted", "OpenCode stopped the generation.", "engine"));
        return;
      default:
        return;
    }
  };

  // Subscribe to SSE events *before* creating the temporary session.
  const abort = new AbortController();
  let unsubscribe;
  if (typeof subscribe === "function") {
    unsubscribe = subscribe(handleEvent);
  } else {
    const stream = client.event.subscribe({}, { signal: abort.signal });
    void (async () => {
      try {
        for await (const event of stream) handleEvent(event);
        rejectOutcome(hostError("OpenCodeServerLost", "The OpenCode event stream ended.", "network"));
      } catch (cause) {
        if (!abort.signal.aborted) {
          rejectOutcome(hostError("OpenCodeServerLost", "The OpenCode event stream was lost.", "network", cause));
        }
      }
    })();
    unsubscribe = () => abort.abort();
  }

  try {
    const run = (async () => {
      const created = await client.session.create({
        location: { directory: cwd },
        permissions: ASK_EVERYTHING,
        ...(model ? { model } : {}),
        ...(title ? { title } : {}),
      });
      sessionID = created?.id;
      if (!sessionID) throw hostError("OpenCodeSessionError", "OpenCode session.create returned no session id.", "engine");
      await client.session.prompt({ sessionID, text: prompt });
      return outcome;
    })();

    const text = await withTimeout(run, timeoutMs, () => {
      if (sessionID && typeof client.session?.interrupt === "function") {
        void Promise.resolve().then(() => client.session.interrupt({ sessionID })).catch(() => {});
      }
      return hostError("OpenCodeTimeout", "OpenCode did not finish generating in time.", "network");
    });

    if (text.length === 0) {
      throw hostError("OpenCodeEmptyOutput", "OpenCode returned empty output.", "engine");
    }
    return { text };
  } catch (cause) {
    throw clientError(cause);
  } finally {
    unsubscribe?.();
    if (sessionID && typeof client.session?.remove === "function") {
      await withTimeout(
        Promise.resolve().then(() => client.session.remove({ sessionID })),
        5_000,
        () => new Error("timeout"),
      ).catch(() => {});
    }
  }
}
