// Cursor SDK 1.5.5 runtime features: background shell tracking & stop/wait,
// checkpoint rewind (rollback), read-only task subagent projection, generated image surfacing,
// and isolated one_shot text generation.

import { chmod, mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";

const BACKGROUND_SHELL_HOOK = Symbol.for("@cursor/sdk.backgroundShell");
const MAX_INLINE_IMAGE_DATA_CHARS = 4 * 1024 * 1024;
const ONE_SHOT_CLOSE_GRACE_MS = 3000;

const backgroundShellListeners = new Map();

function runtimeError(name, message, kind) {
  return Object.assign(new Error(message), { name, kind });
}

/**
 * Registers a listener for `@cursor/sdk` background shell lifecycle events for `agentId`.
 * Matches T3 Code's `listenForBackgroundShells` hook contract.
 */
export function registerBackgroundShellListener(agentId, listener) {
  if (typeof globalThis[BACKGROUND_SHELL_HOOK] !== "function") {
    globalThis[BACKGROUND_SHELL_HOOK] = ({ conversationId, command, shell }) => {
      const notify = typeof conversationId === "string" ? backgroundShellListeners.get(conversationId) : undefined;
      if (notify === undefined) return false;
      const ref = {
        id: String(shell.id),
        pid: typeof shell.pid === "number" ? shell.pid : undefined,
        command: typeof command === "string" ? command : "",
      };
      notify({ ...ref, type: "started", stop: () => shell.abort?.() });
      shell.onComplete?.((completion) =>
        notify({
          ...ref,
          type: "ended",
          stopped: completion?.aborted === true,
          exitCode: typeof completion?.code === "number" ? completion.code : undefined,
          outputPath: typeof completion?.outputPath === "string" ? completion.outputPath : undefined,
        }),
      );
      return true;
    };
  }
  backgroundShellListeners.set(agentId, listener);
}

export function unregisterBackgroundShellListener(agentId) {
  backgroundShellListeners.delete(agentId);
}

/** Attaches background shell lifecycle forwarding for a session. */
export function attachSessionBackgroundShells(session, { sessions, send }) {
  const agentId = session.agent?.agentId;
  if (!agentId) return;
  registerBackgroundShellListener(agentId, (event) => {
    if (!sessions.has(session.id)) return;
    if (event.type === "started") {
      let resolveEnded;
      const ended = new Promise((r) => (resolveEnded = r));
      session.backgroundShells.set(event.id, {
        id: event.id,
        pid: event.pid,
        command: event.command,
        stop: event.stop,
        ended,
        resolveEnded,
      });
      send({
        type: "background",
        sessionId: session.id,
        event: { type: "started", id: event.id, kind: "shell", pid: event.pid, command: event.command },
      });
      return;
    }
    const entry = session.backgroundShells.get(event.id);
    session.backgroundShells.delete(event.id);
    const status = event.stopped ? "stopped" : event.exitCode === 0 ? "completed" : "failed";
    entry?.resolveEnded?.({ status, ...event });
    send({
      type: "background",
      sessionId: session.id,
      event: {
        type: "ended",
        id: event.id,
        kind: "shell",
        pid: event.pid,
        command: event.command,
        status,
        stopped: event.stopped,
        exitCode: event.exitCode,
        outputPath: event.outputPath,
      },
    });
  });
}

/** Stops and emits `killed` ended frames for any background shells still open on `session`. */
export function cleanupSessionBackgroundShells(session, { send }) {
  if (session.agent?.agentId) unregisterBackgroundShellListener(session.agent.agentId);
  for (const [id, shell] of session.backgroundShells.entries()) {
    try {
      shell.stop?.();
    } catch {
      // best effort
    }
    shell.resolveEnded?.({ status: "killed" });
    send({
      type: "background",
      sessionId: session.id,
      event: { type: "ended", id, kind: "shell", pid: shell.pid, command: shell.command, status: "killed" },
    });
  }
  session.backgroundShells.clear();
}

/** Projects a `task` tool call start/completion into a read-only `background` agent lifecycle event. */
export function projectTaskBackgroundEvent(update) {
  if (typeof update !== "object" || update === null) return null;
  if (update.type === "tool-call-started" && update.toolCall?.type === "task") {
    const args = update.toolCall.args ?? {};
    return {
      type: "started",
      id: String(update.callId ?? args.agentId ?? "task"),
      kind: "agent",
      toolCallId: update.callId,
      ...(typeof args.agentId === "string" ? { agentId: args.agentId } : {}),
      ...(typeof args.description === "string" ? { description: args.description } : {}),
      readOnly: true,
    };
  }
  if (update.type === "tool-call-completed" && update.toolCall?.type === "task") {
    const args = update.toolCall.args ?? {};
    const status = update.toolCall.result?.status === "error" ? "failed" : "completed";
    return {
      type: "ended",
      id: String(update.callId ?? args.agentId ?? "task"),
      kind: "agent",
      toolCallId: update.callId,
      ...(typeof args.agentId === "string" ? { agentId: args.agentId } : {}),
      status,
      readOnly: true,
    };
  }
  return null;
}

/**
 * Extracts a clean `generated-image` event when a `generateImage` tool call succeeds.
 * Returns null for all other updates.
 */
export function extractGeneratedImageEvent(update) {
  if (update?.type !== "tool-call-completed" || update.toolCall?.type !== "generateImage") return null;
  const result = update.toolCall.result;
  if (result?.status !== "success") return null;
  const value = result.value ?? {};
  const filePath = typeof value.filePath === "string" && value.filePath !== "" ? value.filePath : update.toolCall.args?.filePath;
  const description = typeof update.toolCall.args?.description === "string" ? update.toolCall.args.description : undefined;
  const imageData = typeof value.imageData === "string" && value.imageData !== "" ? value.imageData : undefined;
  const includeInline = imageData !== undefined && imageData.length <= MAX_INLINE_IMAGE_DATA_CHARS;
  return {
    type: "generated-image",
    callId: update.callId,
    ...(filePath ? { filePath } : {}),
    ...(description ? { description } : {}),
    ...(includeInline ? { imageData } : {}),
    ...(imageData && !includeInline ? { inlineDataOmitted: true } : {}),
  };
}

/** Prevents oversized inline `imageData` on `generateImage` updates from exceeding the 8 MiB frame cap. */
export function sanitizeDeltaUpdate(update) {
  if (
    update?.type === "tool-call-completed" &&
    update.toolCall?.type === "generateImage" &&
    update.toolCall.result?.status === "success" &&
    typeof update.toolCall.result.value?.imageData === "string" &&
    update.toolCall.result.value.imageData.length > MAX_INLINE_IMAGE_DATA_CHARS
  ) {
    return {
      ...update,
      toolCall: {
        ...update.toolCall,
        result: {
          ...update.toolCall.result,
          value: {
            ...update.toolCall.result.value,
            imageData: "",
            inlineDataOmitted: true,
          },
        },
      },
    };
  }
  return update;
}

/**
 * Rewinds a Cursor session to the checkpoint right after `toTurn` (runId).
 * Supports direct `agent.rewind(toTurn)` / `agent.rollback(toTurn)` and store-backed checkpoint rewind.
 */
export async function rewindSessionAfterRun({ agent, agentId, toTurn, store, checkpointStore, sdkModule, cwd }) {
  if (typeof toTurn !== "string" || toTurn.trim() === "") {
    throw runtimeError("InvalidRequest", "rollback requires a non-empty toTurn (runId).", "invalid_request");
  }
  if (typeof agent?.rewind === "function") {
    const res = await agent.rewind(toTurn);
    return { ok: res !== false };
  }
  if (typeof agent?.rollback === "function") {
    const res = await agent.rollback(toTurn);
    return { ok: res !== false };
  }

  let runStore = store;
  let cpStore = checkpointStore;
  if ((!runStore || !cpStore) && typeof sdkModule?.createAgentPlatform === "function") {
    const platform = await sdkModule.createAgentPlatform(cwd ? { workspaceRef: cwd } : {});
    runStore = runStore ?? platform?.runStore ?? platform?.store;
    cpStore = cpStore ?? platform?.checkpointStore ?? platform?.store?.checkpoints;
  }

  if (!runStore || typeof runStore.listRuns !== "function" || !cpStore) {
    return { ok: false };
  }

  const runs = [];
  let cursor;
  do {
    const page = await runStore.listRuns(agentId, cursor === undefined ? {} : { cursor });
    if (Array.isArray(page?.items)) runs.push(...page.items);
    cursor = page?.nextCursor;
  } while (cursor !== undefined);

  const kept = runs.find((candidate) => candidate.runId === toTurn);
  if (!kept) {
    return { ok: false };
  }
  const unwound = runs
    .filter((candidate) => candidate.turnNumber > kept.turnNumber)
    .sort((a, b) => a.turnNumber - b.turnNumber)[0];
  if (!unwound) {
    // Already at the requested turn; nothing to unwind.
    return { ok: true };
  }
  const anchor = unwound.startCheckpointRef?.blobId;
  if (typeof anchor !== "string" || anchor === "") {
    throw runtimeError("RollbackFailed", `Cursor run ${unwound.runId} has no starting checkpoint.`, "engine");
  }
  const blobStore = await cpStore.getBlobStore(agentId);
  if (typeof blobStore?.getBlob !== "function") {
    throw runtimeError("RollbackFailed", "Cursor checkpoint store cannot read blobs.", "engine");
  }
  const bytes = await blobStore.getBlob(undefined, Buffer.from(anchor, "hex"));
  if (!(bytes instanceof Uint8Array)) {
    throw runtimeError("RollbackFailed", `Cursor checkpoint ${anchor} is missing.`, "engine");
  }
  await cpStore.saveCheckpoint(agentId, { toBinary: () => bytes });
  if (typeof agent?.reload === "function") {
    await agent.reload();
  }
  return { ok: true };
}

function isSandboxUnsupportedError(cause) {
  const seen = new Set();
  let current = cause;
  while (typeof current === "object" && current !== null && !seen.has(current)) {
    seen.add(current);
    if (typeof current.message === "string" && current.message.includes("sandboxing is not supported")) {
      return true;
    }
    current = current.cause;
  }
  return false;
}

async function closeWithGrace(agent) {
  let timer;
  try {
    const dispose = typeof agent?.[Symbol.asyncDispose] === "function"
      ? () => agent[Symbol.asyncDispose]()
      : () => agent?.close?.();
    await Promise.race([
      Promise.resolve(dispose()),
      new Promise((resolve) => (timer = setTimeout(resolve, ONE_SHOT_CLOSE_GRACE_MS))),
    ]);
  } catch {
    // best-effort cleanup
  } finally {
    clearTimeout(timer);
  }
}

/**
 * Isolated toolless one-shot text generation using `@cursor/sdk` `Agent.create({ tools: [] })`.
 * Retries with `sandboxOptions: { enabled: false }` if the host lacks sandbox support.
 */
export async function runCursorOneShot({ sdkModule, apiKey, prompt, model, cwd, env, platform = process.platform }) {
  if (typeof prompt !== "string" || prompt.trim() === "") {
    throw runtimeError("InvalidRequest", "one_shot requires a non-empty prompt.", "invalid_request");
  }
  const Agent = sdkModule?.Agent;
  if (typeof Agent?.create !== "function") {
    throw runtimeError("UnsupportedRequest", "Cursor SDK Agent.create is not available.", "unsupported");
  }

  let tempCwd;
  const effectiveCwd = cwd ?? (tempCwd = await mkdtemp(path.join(tmpdir(), "orbyn-cursor-oneshot-")));
  if (tempCwd && process.platform !== "win32") {
    await chmod(tempCwd, 0o700).catch(() => {});
  }

  const execute = async (sandboxEnabled) => {
    const agent = await Agent.create({
      ...(apiKey ? { apiKey } : {}),
      ...(model ? { model: typeof model === "string" ? { id: model } : model } : {}),
      mode: "agent",
      tools: [],
      local: {
        cwd: effectiveCwd,
        ...(env !== undefined ? { env } : {}),
        autoReview: false,
        sandboxOptions: { enabled: sandboxEnabled },
        settingSources: [],
        enableAgentRetries: true,
      },
    });
    try {
      const run = await agent.send(prompt);
      const result = await run.wait();
      if (result?.status !== "finished") {
        const msg = result?.error?.message ?? `Cursor one_shot ended with status ${result?.status ?? "unknown"}.`;
        throw result?.error ?? runtimeError("CursorOneShotError", msg, "engine");
      }
      return {
        text: typeof result.result === "string" ? result.result : "",
        status: "finished",
        ...(result.usage ? { usage: result.usage } : {}),
      };
    } finally {
      await closeWithGrace(agent);
    }
  };

  try {
    const defaultSandbox = platform !== "win32";
    try {
      return await execute(defaultSandbox);
    } catch (cause) {
      if (defaultSandbox && isSandboxUnsupportedError(cause)) {
        return await execute(false);
      }
      throw cause;
    }
  } finally {
    if (tempCwd) {
      await rm(tempCwd, { recursive: true, force: true }).catch(() => {});
    }
  }
}
