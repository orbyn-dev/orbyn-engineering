// The connection (newline JSON-RPC 2.0 over stdio), update validation, initialize normalization,
// session metadata, MCP server transport selection, and Kiro/Fx helpers.

import { REQUEST_TIMEOUT_MS, isRecord, text, hostError, acpError } from "./process.mjs";

export function connect({ child, ctx, onRequest, onNotification, onCancel, onExit }) {
  let nextId = 1;
  let closed = false;
  let failure;
  const pending = new Map();

  const write = (frame) => {
    if (closed) throw hostError("AcpClosed", "The agent process is closed.", "engine");
    child.write(JSON.stringify(frame));
  };

  const request = (method, params, { timeoutMs = REQUEST_TIMEOUT_MS } = {}) => {
    if (failure) return Promise.reject(failure);
    const id = nextId++;
    return new Promise((resolve, reject) => {
      const settle = { method, resolve: undefined, reject: undefined };
      let timer;
      const done = (fn) => (value) => {
        if (timer !== undefined) clearTimeout(timer);
        pending.delete(id);
        fn(value);
      };
      settle.resolve = done(resolve);
      settle.reject = done(reject);
      pending.set(id, settle);
      if (timeoutMs > 0) {
        timer = setTimeout(() => {
          pending.delete(id);
          reject(hostError("AcpTimeout", `The agent did not answer ${method}.`, "network"));
        }, timeoutMs);
        timer.unref?.();
      }
      try {
        write({ jsonrpc: "2.0", id, method, params });
      } catch (cause) {
        pending.delete(id);
        if (timer !== undefined) clearTimeout(timer);
        reject(cause);
      }
    });
  };

  const notify = (method, params) => write({ jsonrpc: "2.0", method, params });
  const respond = (id, result) => write({ jsonrpc: "2.0", id, result });
  const respondError = (id, code, message) => write({ jsonrpc: "2.0", id, error: { code, message } });

  const failAll = (cause) => {
    failure ??= cause;
    for (const [id, entry] of pending) {
      pending.delete(id);
      entry.reject(cause);
    }
  };

  const closedPromise = child.exited.then((exit) => {
    if (closed) return exit;
    closed = true;
    // Mark the session before rejecting pending requests, so the prompt's rejection sees a
    // process that is gone and the run ends `broken`.
    onExit?.(exit);
    failAll(hostError("AcpExited", `The agent process exited (${exit?.code ?? exit?.signal ?? "unknown"}).`, "engine"));
    return exit;
  });
  // A child that only has an `error` event (ENOENT) also settles `exited` in most implementations.
  child.onError((cause) => {
    if (closed) return;
    closed = true;
    onExit?.({ code: null, signal: null, error: cause });
    failAll(acpError(cause, "engine"));
  });

  const onLine = (line) => {
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      ctx.log({ type: "malformedAgentLine" });
      return;
    }
    if (!isRecord(message)) {
      ctx.log({ type: "malformedAgentLine" });
      return;
    }
    try {
      if (message.method !== undefined && (message.id === undefined || message.id === "")) {
        if (message.method === "session/cancel") onCancel?.(message.params);
        else onNotification(message.method, isRecord(message.params) ? message.params : {});
        return;
      }
      if (message.method !== undefined) {
        onRequest(message);
        return;
      }
      if (message.id !== undefined) {
        const entry = pending.get(message.id);
        if (!entry) {
          ctx.log({ type: "lateAgentResponse" });
          return;
        }
        pending.delete(message.id);
        if (message.error !== undefined) {
          const error = acpError({ name: "AcpRequestError", ...(isRecord(message.error) ? message.error : { message: String(message.error) }) });
          entry.reject(error);
        } else {
          entry.resolve(message.result);
        }
        return;
      }
      ctx.log({ type: "malformedAgentLine" });
    } catch (cause) {
      ctx.log({ type: "agentFrameFailed", message: String(cause?.message ?? cause) });
    }
  };

  child.onLine(onLine);
  return { request, notify, respond, respondError, failAll, closed: closedPromise, get failed() { return failure; } };
}

// Resilience checks for `session/update` payloads. A malformed one is dropped and logged by
// method only (the recorded malformed `usage_update`); unknown update kinds pass through, as the
// protocol keeps the engine's event untouched.
export function wellFormedUpdate(update) {
  if (!isRecord(update) || typeof update.sessionUpdate !== "string" || update.sessionUpdate.length === 0) return false;
  switch (update.sessionUpdate) {
    case "usage_update":
      return typeof update.used === "number" && Number.isFinite(update.used) && typeof update.size === "number" && Number.isFinite(update.size);
    case "tool_call":
    case "tool_call_update":
      return typeof update.toolCallId === "string" && update.toolCallId.length > 0;
    case "plan":
      return Array.isArray(update.entries);
    case "config_option_update":
      return Array.isArray(update.configOptions);
    case "agent_message_chunk":
    case "agent_thought_chunk":
    case "user_message_chunk":
      return isRecord(update.content);
    case "compaction_update":
    case "compaction_summary_chunk":
    case "session_info_update":
      return true;
    default:
      return true;
  }
}

export function normalizeInitialize(result) {
  const v2 = isRecord(result) && result.info !== undefined;
  if (!v2) {
    return {
      generation: 1,
      protocolVersion: result?.protocolVersion,
      ...(isRecord(result?.agentInfo) ? { agentInfo: result.agentInfo } : {}),
      agentCapabilities: isRecord(result?.agentCapabilities) ? result.agentCapabilities : {},
      authMethods: Array.isArray(result?.authMethods) ? result.authMethods : [],
      hasAuthMethods: Array.isArray(result?.authMethods),
    };
  }
  const session = isRecord(result.capabilities?.session) ? result.capabilities.session : undefined;
  const prompt = isRecord(session?.prompt) ? session.prompt : {};
  const mcp = isRecord(session?.mcp) ? session.mcp : {};
  // Kiro keeps its extension methods under `_meta.kiro` on the agent capabilities, even when it
  // otherwise answers with the v1 shape. Preserve the meta either way.
  const meta = isRecord(result.agentCapabilities?._meta) ? result.agentCapabilities._meta : isRecord(result.capabilities?._meta) ? result.capabilities._meta : undefined;
  const agentInfo = isRecord(result.agentInfo) ? result.agentInfo : isRecord(result.info) ? result.info : undefined;
  return {
    generation: 2,
    protocolVersion: result.protocolVersion,
    ...(agentInfo === undefined ? {} : { agentInfo }),
    agentCapabilities: {
      ...(meta === undefined ? {} : { _meta: meta }),
      loadSession: session !== undefined,
      promptCapabilities: {
        image: prompt.image != null,
        audio: prompt.audio != null,
        embeddedContext: prompt.embeddedContext != null,
      },
      mcpCapabilities: {
        stdio: mcp.stdio != null,
        http: mcp.http != null,
        acp: mcp.acp != null,
      },
      ...(session === undefined
        ? {}
        : {
            sessionCapabilities: {
              list: {},
              resume: {},
              close: {},
              ...(session.delete == null ? {} : { delete: {} }),
              ...(session.fork == null ? {} : { fork: {} }),
              ...(session.additionalDirectories == null ? {} : { additionalDirectories: {} }),
            },
          }),
    },
    authMethods: Array.isArray(result.authMethods)
      ? result.authMethods.flatMap((method) => {
          const id = text(method?.methodId) ?? text(method?.id);
          return id === undefined ? [] : [{ ...method, id }];
        })
      : [],
    hasAuthMethods: Array.isArray(result.authMethods),
  };
}

export function sessionManagementMetadata(caps) {
  if (!isRecord(caps)) return undefined;
  const hasLoad = typeof caps.loadSession === "boolean";
  const sessionCaps = isRecord(caps.sessionCapabilities) ? caps.sessionCapabilities : undefined;
  if (!hasLoad && sessionCaps === undefined) return undefined;
  const offered = (name) => isRecord(sessionCaps?.[name]);
  return {
    loadSession: caps.loadSession === true,
    list: offered("list"),
    resume: offered("resume"),
    fork: offered("fork"),
    close: offered("close"),
    delete: offered("delete"),
  };
}

export function withInitializeMetadata(catalog, init) {
  if (!isRecord(init)) return catalog;
  const agentVersion = text(init.agentInfo?.version);
  const authMethods = init.hasAuthMethods && Array.isArray(init.authMethods) ? init.authMethods : undefined;
  const sessionManagement = sessionManagementMetadata(init.agentCapabilities);
  return {
    ...catalog,
    ...(agentVersion === undefined ? {} : { agentVersion }),
    ...(authMethods === undefined ? {} : { authMethods }),
    ...(sessionManagement === undefined ? {} : { sessionManagement }),
  };
}

export function mergeSessionMeta(base, addition) {
  if (!isRecord(addition)) return isRecord(base) ? { ...base } : undefined;
  const out = isRecord(base) ? { ...base } : {};
  for (const [key, value] of Object.entries(addition)) {
    if (isRecord(value) && isRecord(out[key])) {
      out[key] = mergeSessionMeta(out[key], value);
    } else if (out[key] === undefined) {
      out[key] = isRecord(value) ? mergeSessionMeta(undefined, value) : value;
    }
  }
  return out;
}

const headerPairs = (value) => {
  if (Array.isArray(value)) return value.filter((entry) => isRecord(entry) && typeof entry.name === "string" && typeof entry.value === "string");
  if (!isRecord(value)) return [];
  return Object.entries(value).filter(([, header]) => typeof header === "string").map(([name, header]) => ({ name, value: header }));
};

const envPairs = (value) => {
  if (Array.isArray(value)) return value.filter((entry) => isRecord(entry) && typeof entry.name === "string" && typeof entry.value === "string");
  if (!isRecord(value)) return [];
  return Object.entries(value).filter(([, env]) => typeof env === "string").map(([name, env]) => ({ name, value: env }));
};

/** `options.mcpServers` to ACP `mcpServers`, picking only transports the agent advertised. */
export function acpMcpServers(session, servers, log) {
  const capabilities = session.caps?.mcpCapabilities ?? {};
  const out = [];
  for (const server of Array.isArray(servers) ? servers : []) {
    if (!isRecord(server) || typeof server.name !== "string" || server.name.length === 0) continue;
    const kind = server.type ?? (typeof server.url === "string" ? "http" : typeof server.serverId === "string" ? "acp" : typeof server.command === "string" ? "stdio" : undefined);
    if (kind === "http") {
      if ((capabilities.http !== true && session.hooks?.acceptsUnadvertisedHttpMcp !== true) || typeof server.url !== "string") {
        log({ type: "mcpServerSkipped", name: server.name, transport: "http" });
        continue;
      }
      const headers = headerPairs(server.headers);
      out.push({
        ...(server.type === undefined && session.generation !== 2 ? {} : { type: "http" }),
        name: server.name,
        url: server.url,
        headers,
      });
    } else if (kind === "acp") {
      if (capabilities.acp !== true || typeof server.serverId !== "string") {
        log({ type: "mcpServerSkipped", name: server.name, transport: "acp" });
        continue;
      }
      out.push({ ...(server.type === undefined && session.generation !== 2 ? {} : { type: "acp" }), name: server.name, serverId: server.serverId });
    } else if (kind === "stdio") {
      if (typeof server.command !== "string") continue;
      const args = Array.isArray(server.args) ? server.args.filter((arg) => typeof arg === "string") : [];
      const env = envPairs(server.env);
      out.push({
        ...(server.type === undefined && session.generation !== 2 ? {} : { type: "stdio" }),
        name: server.name,
        command: server.command,
        args,
        env,
      });
    } else {
      log({ type: "mcpServerSkipped", name: server.name, transport: "unknown" });
    }
  }
  return out;
}

export const modeStateOf = (setup) => {
  const modeOption = Array.isArray(setup?.configOptions) ? setup.configOptions.find((option) => option?.category === "mode" && option.type === "select" && Array.isArray(option.options)) : undefined;
  if (modeOption !== undefined) {
    const currentModeId = text(modeOption.currentValue);
    if (currentModeId === undefined) return undefined;
    const availableModes = modeOption.options.flatMap((entry) => {
      if (isRecord(entry) && typeof entry.value === "string") return [{ id: entry.value, ...(text(entry.name) ? { name: text(entry.name) } : {}) }];
      if (isRecord(entry) && Array.isArray(entry.options)) {
        return entry.options
          .filter((nested) => isRecord(nested) && typeof nested.value === "string")
          .map((nested) => ({ id: nested.value, ...(text(nested.name) ? { name: text(nested.name) } : {}) }));
      }
      return [];
    });
    return { currentModeId, ...(availableModes.length > 0 ? { availableModes } : {}) };
  }
  const modes = setup?.modes;
  return isRecord(modes) && text(modes.currentModeId) !== undefined ? modes : undefined;
};

export const isKiro = (session) => session.agent?.id === "kiro";
export const isFx = (session) => session.agent?.id === "fx";
export const isAntigravity = (session) => session.agent?.id === "antigravity";
export const kiroExtensionMethods = (session) =>
  Array.isArray(session.init?.agentCapabilities?._meta?.kiro?.extensionMethods)
    ? session.init.agentCapabilities._meta.kiro.extensionMethods.filter((method) => typeof method === "string")
    : [];
export const kiroAdvertises = (session, method) => kiroExtensionMethods(session).includes(method);
