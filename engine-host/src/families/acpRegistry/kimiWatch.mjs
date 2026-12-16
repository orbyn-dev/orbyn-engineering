// Kimi `wire.jsonl` prompt outcome watcher and generic ACP v2 subagent session event extraction.

import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";

const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);

// ---------------------------------------------------------------------------------------------
// Kimi ACP (`wire.jsonl` prompt outcome watcher)
// ---------------------------------------------------------------------------------------------

const KIMI_NATIVE_SESSION_ID = /^[\w-]+$/;
const KIMI_READ_CHUNK_BYTES = 65_536;

function decodeKimiTurnEnded(line) {
  let parsed;
  try {
    parsed = JSON.parse(line);
  } catch {
    return undefined;
  }
  if (!isRecord(parsed) || parsed.type !== "turn.ended" || parsed.agentId !== "main" || typeof parsed.reason !== "string") {
    return undefined;
  }
  return parsed;
}

function kimiTurnFailure(ended) {
  if (ended.reason !== "failed") return undefined;
  const err = isRecord(ended.error) ? ended.error : {};
  const code = typeof err.code === "string" ? err.code : null;
  return {
    message: typeof err.message === "string" && err.message.length > 0 ? err.message : "Kimi stopped this turn because of an error.",
    code,
    class:
      code === "provider.rate_limit"
        ? "usage_limit"
        : code === "provider.connection_error"
          ? "transport_error"
          : "provider_error",
    retryable: typeof err.retryable === "boolean" ? err.retryable : null,
  };
}

async function readFileFromOffset(filePath, startOffset) {
  const handle = await fs.open(filePath, "r");
  try {
    const chunks = [];
    let position = startOffset;
    while (true) {
      const buf = Buffer.allocUnsafe(KIMI_READ_CHUNK_BYTES);
      const { bytesRead } = await handle.read(buf, 0, KIMI_READ_CHUNK_BYTES, position);
      if (bytesRead === 0) break;
      chunks.push(buf.subarray(0, bytesRead));
      position += bytesRead;
    }
    return Buffer.concat(chunks);
  } finally {
    await handle.close();
  }
}

export function makeKimiPromptOutcomeWatch({
  configuredHome,
  homeDir = os.homedir(),
  pollIntervalMs = 50,
  maxPolls = 40,
} = {}) {
  const sessionsDirectory = path.join(configuredHome || path.join(homeDir, ".kimi-code"), "sessions");

  return async function watch(sessionId) {
    if (typeof sessionId !== "string" || !KIMI_NATIVE_SESSION_ID.test(sessionId)) {
      return async () => undefined;
    }
    const wirePathFor = (workspace) => path.join(sessionsDirectory, workspace, sessionId, "agents", "main", "wire.jsonl");
    const findWire = async () => {
      let entries;
      try {
        entries = await fs.readdir(sessionsDirectory, { withFileTypes: true });
      } catch {
        return undefined;
      }
      for (const entry of entries) {
        if (!entry.isDirectory() && !entry.isSymbolicLink()) continue;
        const candidate = wirePathFor(entry.name);
        try {
          await fs.access(candidate);
          return candidate;
        } catch {
          // continue
        }
      }
      return undefined;
    };

    const before = await findWire();
    let startOffset = 0;
    if (before !== undefined) {
      try {
        startOffset = (await fs.stat(before)).size;
      } catch {
        startOffset = 0;
      }
    }

    return async function check(result) {
      if (result?.stopReason !== "end_turn") return undefined;
      const wire = before ?? (await findWire());
      if (wire === undefined) return undefined;
      let offset = startOffset;
      for (let attempt = 0; attempt <= maxPolls; attempt += 1) {
        try {
          const bytes = await readFileFromOffset(wire, offset);
          const complete = bytes.lastIndexOf(0x0a) + 1;
          if (complete > 0) {
            offset += complete;
            let ended;
            for (const line of bytes.subarray(0, complete).toString("utf8").split("\n")) {
              if (!line.includes('"turn.ended"')) continue;
              const decoded = decodeKimiTurnEnded(line);
              if (decoded !== undefined) ended = decoded;
            }
            if (ended !== undefined) return kimiTurnFailure(ended);
          }
        } catch {
          return undefined;
        }
        if (attempt < maxPolls) {
          await new Promise((resolve) => setTimeout(resolve, pollIntervalMs));
        }
      }
      return undefined;
    };
  };
}

// ---------------------------------------------------------------------------------------------
// Generic ACP v2 subagent sessions (`subagent_update` + `session_message`)
// ---------------------------------------------------------------------------------------------

function unfinishedStopMessage(stopReason) {
  if (stopReason === "max_tokens") return "Subagent reached max_tokens.";
  if (stopReason === "max_turn_requests") return "Subagent reached max_turn_requests.";
  if (stopReason === "refusal") return "Subagent refused to continue.";
  return undefined;
}

export function extractAcpSubagentSessionEvent(notification) {
  if (!isRecord(notification) || typeof notification.sessionId !== "string" || !isRecord(notification.update)) {
    return undefined;
  }
  const update = notification.update;
  const kind = update.sessionUpdate === "_t3_unknown" ? update.originalSessionUpdate : update.sessionUpdate;
  const raw = update.sessionUpdate === "_t3_unknown" ? update.raw : update;
  if (!isRecord(raw)) return undefined;

  if (kind === "subagent_update") {
    if (typeof raw.sessionId !== "string") return undefined;
    const state = isRecord(raw.state) && typeof raw.state.state === "string" ? raw.state : null;
    const stopReason = typeof state?.stopReason === "string" ? state.stopReason : undefined;
    const unfinished = unfinishedStopMessage(stopReason);
    const errorMsg = isRecord(state?.error) && typeof state.error.message === "string" ? state.error.message : undefined;
    return {
      type: "state",
      childSessionId: raw.sessionId,
      parentSessionId: notification.sessionId,
      ...(state === null
        ? {}
        : {
            status:
              state.state === "running" || state.state === "requires_action"
                ? "running"
                : stopReason === "error" || unfinished !== undefined
                  ? "failed"
                  : stopReason === "cancelled" || state.state === "unknown"
                    ? "cancelled"
                    : "completed",
          }),
      result: errorMsg ?? unfinished ?? null,
      ...(raw.title === undefined && raw.description === undefined
        ? {}
        : { title: (typeof raw.title === "string" ? raw.title : typeof raw.description === "string" ? raw.description : null) }),
    };
  }

  if (kind === "session_message") {
    if (typeof raw.messageId !== "string" || !Array.isArray(raw.content)) return undefined;
    const senderSessionId = typeof raw.senderSessionId === "string" ? raw.senderSessionId : undefined;
    const recipientSessionId = typeof raw.recipientSessionId === "string" ? raw.recipientSessionId : null;
    if (
      senderSessionId === notification.sessionId ||
      (recipientSessionId !== null && recipientSessionId !== notification.sessionId)
    ) {
      return {
        type: "message",
        senderSessionId: senderSessionId ?? null,
        recipientSessionId,
      };
    }
    return {
      type: "delegation",
      childSessionId: notification.sessionId,
      parentSessionId: senderSessionId ?? null,
      delegationId: raw.messageId,
      prompt: raw.content
        .flatMap((block) => (isRecord(block) && block.type === "text" && typeof block.text === "string" ? [block.text] : []))
        .join("\n"),
    };
  }

  return undefined;
}
