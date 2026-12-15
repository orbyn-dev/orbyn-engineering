import { spawn as spawnProcess } from "node:child_process";
import { createInterface } from "node:readline";
import { REQUEST_TIMEOUT_MS, WORKSPACE_WRITE, hostError } from "./errorsAndCatalog.mjs";

export const defaultSpawn = (options) =>
  spawnProcess(options.command, options.args, {
    cwd: options.cwd,
    env: options.env,
    stdio: ["pipe", "pipe", "pipe"],
    windowsHide: true,
  });

// T3 CodexTurnTokenUsage: thread-wide totals, minus the baseline, for the active turn. A late update
// from a finished turn only moves the baseline.
function usageBreakdown(usage) {
  return {
    inputTokens: usage?.inputTokens ?? 0,
    cachedInputTokens: usage?.cachedInputTokens ?? 0,
    ...(usage?.cacheWriteInputTokens !== undefined ? { cacheCreationTokens: usage.cacheWriteInputTokens } : {}),
    outputTokens: usage?.outputTokens ?? 0,
    reasoningTokens: usage?.reasoningOutputTokens ?? 0,
  };
}

export function makeTurnUsageState() {
  return { baseline: undefined, activeTurnId: undefined, byTurnId: new Map() };
}

export function beginTurnUsage(state, turnId) {
  state.activeTurnId = turnId;
  if (!state.byTurnId.has(turnId)) {
    state.byTurnId.set(turnId, { inputTokens: 0, cachedInputTokens: 0, cacheCreationTokens: 0, outputTokens: 0, reasoningTokens: 0, observed: false });
  }
}

function usageDelta(previous, current, last) {
  if (previous === undefined || current.inputTokens < previous.inputTokens || current.cachedInputTokens < previous.cachedInputTokens || current.outputTokens < previous.outputTokens || current.reasoningTokens < previous.reasoningTokens) return last;
  return {
    inputTokens: current.inputTokens - previous.inputTokens,
    cachedInputTokens: current.cachedInputTokens - previous.cachedInputTokens,
    ...(current.cacheCreationTokens !== undefined && previous.cacheCreationTokens !== undefined && current.cacheCreationTokens >= previous.cacheCreationTokens ? { cacheCreationTokens: current.cacheCreationTokens - previous.cacheCreationTokens } : {}),
    outputTokens: current.outputTokens - previous.outputTokens,
    reasoningTokens: current.reasoningTokens - previous.reasoningTokens,
  };
}

export function accumulateTurnUsage(state, turnId, tokenUsage) {
  const current = usageBreakdown(tokenUsage?.total);
  if (state.activeTurnId !== turnId) {
    state.baseline = current;
    return;
  }
  beginTurnUsage(state, turnId);
  const accumulator = state.byTurnId.get(turnId);
  const delta = usageDelta(state.baseline, current, usageBreakdown(tokenUsage?.last));
  state.baseline = current;
  if (delta.inputTokens > 0 || delta.cachedInputTokens > 0 || delta.outputTokens > 0 || delta.reasoningTokens > 0) accumulator.observed = true;
  accumulator.inputTokens += delta.inputTokens;
  accumulator.cachedInputTokens += delta.cachedInputTokens;
  accumulator.outputTokens += delta.outputTokens;
  accumulator.reasoningTokens += delta.reasoningTokens;
  if (delta.cacheCreationTokens === undefined) accumulator.cacheCreationTokens = undefined;
  else if (accumulator.cacheCreationTokens !== undefined) accumulator.cacheCreationTokens += delta.cacheCreationTokens;
}

export function completeTurnUsage(state, turnId) {
  const usage = state.byTurnId.get(turnId);
  state.byTurnId.delete(turnId);
  if (state.activeTurnId === turnId) state.activeTurnId = undefined;
  if (!usage?.observed) return undefined;
  return {
    inputTokens: usage.inputTokens,
    cachedInputTokens: Math.min(usage.inputTokens, usage.cachedInputTokens),
    ...(usage.cacheCreationTokens !== undefined ? { cacheCreationTokens: Math.min(usage.inputTokens, usage.cacheCreationTokens) } : {}),
    outputTokens: usage.outputTokens,
    reasoningTokens: Math.min(usage.outputTokens, usage.reasoningTokens),
  };
}

export const mergeUsage = (left, right) => {
  if (!left) return right;
  if (!right) return left;
  return {
    inputTokens: left.inputTokens + right.inputTokens,
    cachedInputTokens: left.cachedInputTokens + right.cachedInputTokens,
    ...(left.cacheCreationTokens !== undefined && right.cacheCreationTokens !== undefined ? { cacheCreationTokens: left.cacheCreationTokens + right.cacheCreationTokens } : {}),
    outputTokens: left.outputTokens + right.outputTokens,
    reasoningTokens: left.reasoningTokens + right.reasoningTokens,
  };
};

export class CodexAppServerClient {
  constructor({ child, spawnError, onNotification, onRequest, onExit, onProtocolError }) {
    this.child = child;
    this.onNotification = onNotification;
    this.onRequest = onRequest;
    this.onExit = onExit;
    this.onProtocolError = onProtocolError;
    this.pending = new Map();
    this.nextId = 1;
    this.closed = false;
    this.exited = false;
    this.stderrTail = [];
    this.lines = createInterface({ input: child.stdout });
    this.lines.on("line", (line) => this.onLine(line));
    child.stdout.on("error", () => {});
    child.stderr?.on("data", (chunk) => {
      this.stderrTail.push(String(chunk));
      if (this.stderrTail.length > 20) this.stderrTail.shift();
      process.stderr.write(chunk);
    });
    child.on("error", (cause) => {
      if (this.exited) return;
      const error =
        cause?.code === "ENOENT"
          ? hostError("CodexNotFound", "Codex is not installed or not on PATH.", "engine", spawnError ?? cause)
          : hostError("CodexTransportError", "Codex could not be started.", "network", spawnError ?? cause);
      this.failAll(error);
      this.terminate(-1, null, cause);
    });
    child.on("exit", (code, signal) => this.terminate(code, signal));
  }

  onLine(line) {
    if (line.trim() === "") return;
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      this.onProtocolError?.("Codex wrote a line that is not JSON.");
      return;
    }
    if (typeof message !== "object" || message === null) return;
    if (message.id !== undefined && message.method === undefined) return this.onResponse(message);
    if (message.id !== undefined && typeof message.method === "string") return void this.onServerRequest(message);
    if (typeof message.method === "string") return this.onNotification?.(message);
  }

  onResponse(message) {
    const key = String(message.id);
    const pending = this.pending.get(key);
    if (!pending) return;
    this.pending.delete(key);
    clearTimeout(pending.timer);
    if (message.error !== undefined) {
      pending.reject(Object.assign(new Error(String(message.error?.message ?? "Codex request failed")), { name: "CodexRequestError", code: message.error?.code }));
    } else {
      pending.resolve(message.result);
    }
  }

  async onServerRequest(message) {
    if (!this.onRequest) {
      this.respondError(message.id, -32601, "Method not found");
      return;
    }
    try {
      const result = await this.onRequest(message);
      if (result !== undefined) this.respond(message.id, result);
    } catch {
      this.respondError(message.id, -32603, "Codex request failed");
    }
  }

  failAll(error) {
    for (const pending of this.pending.values()) {
      clearTimeout(pending.timer);
      pending.reject(error);
    }
    this.pending.clear();
  }

  terminate(code, signal, cause) {
    if (this.exited) return;
    this.exited = true;
    this.closed = true;
    const error = hostError("CodexProcessExitedError", code === undefined || code < 0 ? "Codex exited before it answered." : `Codex exited (${code}).`, "engine", cause);
    error.code = code;
    this.failAll(error);
    this.lines.close();
    this.child.stdout.destroy?.();
    this.onExit?.({ code, signal, stderr: this.stderrTail.join("") });
  }

  write(frame) {
    if (this.closed) throw hostError("CodexClosed", "Codex is no longer running.", "engine");
    try {
      this.child.stdin.write(`${JSON.stringify(frame)}\n`);
    } catch (cause) {
      throw hostError("CodexClosed", "Codex is no longer running.", "engine", cause);
    }
  }

  request(method, params, timeoutMs = REQUEST_TIMEOUT_MS) {
    if (this.closed) return Promise.reject(hostError("CodexClosed", "Codex is no longer running.", "engine"));
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(String(id));
        reject(hostError("CodexTimeout", `Codex ${method} timed out.`, "network"));
      }, timeoutMs);
      timer.unref?.();
      this.pending.set(String(id), { resolve, reject, timer, method });
      try {
        this.write({ id, method, ...(params !== undefined ? { params } : {}) });
      } catch (cause) {
        this.pending.delete(String(id));
        clearTimeout(timer);
        reject(cause);
      }
    });
  }

  notify(method, params) {
    this.write({ method, ...(params !== undefined ? { params } : {}) });
  }

  respond(id, result) {
    // A reply to a dead process has nowhere to go; the pending ask is already refused locally.
    try {
      this.write({ id, result });
    } catch {}
  }

  respondError(id, code, message) {
    try {
      this.write({ id, error: { code, message } });
    } catch {}
  }

  async close() {
    if (this.exited) return;
    this.closed = true;
    this.failAll(hostError("CodexClosed", "Codex is no longer running.", "engine"));
    try {
      this.child.stdin.end();
    } catch {}
    try {
      this.child.kill();
    } catch {}
  }
}

export const cancellationResponse = (entry, mode) => {
  switch (entry.method) {
    case "item/commandExecution/requestApproval":
    case "item/fileChange/requestApproval":
      return { decision: mode === "cancel" ? "cancel" : "decline" };
    case "item/permissions/requestApproval":
      return { permissions: {}, scope: "turn" };
    case "applyPatchApproval":
    case "execCommandApproval":
      return { decision: mode === "cancel" ? "abort" : { denied: { rejection: "User declined the request." } } };
    case "mcpServer/elicitation/request":
      return { action: mode === "cancel" ? "cancel" : "decline" };
    case "item/tool/requestUserInput":
      return { answers: Object.fromEntries((entry.params?.questions ?? []).map((question) => [question.id, { answers: [] }])) };
    default:
      return {};
  }
};

export const threadConfig = (options) => {
  const config = {};
  if (options.mcpServers !== undefined) {
    if (typeof options.mcpServers !== "object" || options.mcpServers === null || Array.isArray(options.mcpServers)) {
      throw hostError("InvalidMcpServers", "options.mcpServers must be an object.", "invalid_request");
    }
    for (const [name, server] of Object.entries(options.mcpServers)) config[`mcp_servers.${name}`] = server;
  }
  return Object.keys(config).length > 0 ? config : undefined;
};

export const threadParams = (session) => {
  const options = session.options;
  const config = threadConfig(options);
  return {
    cwd: session.cwd,
    ...(typeof options.model === "string" ? { model: options.model } : {}),
    ...(typeof options.developerInstructions === "string" ? { developerInstructions: options.developerInstructions } : {}),
    ...(config ? { config } : {}),
  };
};

export const turnParams = (session) => {
  const options = session.options;
  const effort = session.effort;
  return {
    threadId: session.engineSessionId,
    cwd: session.cwd,
    ...(typeof options.model === "string" ? { model: options.model } : {}),
    ...(typeof effort === "string" ? { effort } : {}),
    approvalPolicy: session.approvalPolicy,
    approvalsReviewer: "user",
    sandboxPolicy: options.mode === WORKSPACE_WRITE ? { type: "workspaceWrite" } : { type: "readOnly" },
    summary: "auto",
  };
};

export const messageInput = (message) => {
  const text = typeof message === "string" ? message : message?.text;
  const input = [];
  if (typeof text === "string" && text !== "") input.push({ type: "text", text });
  const attachments = typeof message === "object" ? (message.attachments ?? []) : [];
  if (!Array.isArray(attachments)) throw hostError("InvalidMessage", "message.attachments must be a list.", "invalid_request");
  for (const attachment of attachments) {
    const path = typeof attachment === "string" ? attachment : attachment?.path;
    if (typeof path !== "string" || path === "") throw hostError("InvalidAttachment", "an attachment needs a path.", "invalid_request");
    const mime = typeof attachment === "object" ? attachment.mimeType : undefined;
    input.push({ type: typeof mime === "string" && mime.startsWith("audio/") ? "localAudio" : "localImage", path });
  }
  if (input.length === 0) throw hostError("InvalidMessage", "message must be text or attachments by path.", "invalid_request");
  return input;
};

export const answerFor = (entry, decision, ctx) => {
  if (entry.method === "item/tool/requestUserInput") {
    const answers = {};
    for (const question of entry.params.questions ?? []) {
      const raw = decision.answers?.[question.question] ?? decision.answers?.[question.id];
      const values = Array.isArray(raw) ? raw.map(String) : typeof raw === "string" ? raw.split(",").map((part) => part.trim()).filter(Boolean) : [];
      answers[question.id] = { answers: values };
    }
    return { answers };
  }
  if (entry.method === "mcpServer/elicitation/request") {
    if (entry.question) {
      if (decision.behavior === "deny") return { action: "decline" };
      const properties = entry.params.requestedSchema?.properties ?? {};
      const content = {};
      for (const [key, value] of Object.entries(decision.answers ?? {})) {
        const match = Object.hasOwn(properties, key) ? key : Object.keys(properties).find((candidate) => properties[candidate]?.title === key);
        if (match) content[match] = value;
      }
      if (entry.params.requestedSchema?.required?.some((key) => !Object.hasOwn(content, key))) return { action: "decline" };
      return { action: "accept", ...(Object.keys(content).length > 0 ? { content } : {}) };
    }
    if (decision.behavior !== "allow") return { action: "decline" };
    // T3 cannot act on a URL-mode elicitation; accepting would claim it opened the page.
    if (entry.params.mode === "url") {
      ctx.log({ type: "elicitationUrlUnsupported" });
      return { action: "cancel" };
    }
    return { action: "accept" };
  }
  if (decision.behavior === "allow") {
    switch (entry.method) {
      case "item/commandExecution/requestApproval":
      case "item/fileChange/requestApproval":
        return { decision: "accept" };
      case "item/permissions/requestApproval":
        return { permissions: entry.params.permissions ?? {}, scope: "turn" };
      case "applyPatchApproval":
      case "execCommandApproval":
        return { decision: "approved" };
      default:
        return { decision: "accept" };
    }
  }
  const message = typeof decision.message === "string" ? decision.message : "User declined the request.";
  switch (entry.method) {
    case "item/commandExecution/requestApproval":
    case "item/fileChange/requestApproval":
      return { decision: "decline" };
    case "item/permissions/requestApproval":
      return { permissions: {}, scope: "turn" };
    case "applyPatchApproval":
    case "execCommandApproval":
      return { decision: { denied: { rejection: message } } };
    default:
      return { decision: "decline" };
  }
};
