// MCP-over-ACP HTTP bridge: translates ACP `mcp/connect`, `mcp/message`, and `mcp/disconnect`
// calls into Streamable HTTP JSON-RPC 2.0 requests (with SSE or JSON responses).

export const MAX_CONNECTIONS = 16;
export const MAX_MESSAGE_BYTES = 8 * 1024 * 1024;
export const DISCONNECT_TIMEOUT_MS = 5_000;
const MCP_TOOL_EXPOSURE_HEADER = "x-mcp-tool-exposure";
const SSE_EVENT_SEPARATOR = /(?:\r\n|\r(?!\n)|\n){2}/u;
const SEPARATOR_OVERLAP = 3;

const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);

export class McpOverAcpError extends Error {
  constructor(message, code = -32603, cause = undefined) {
    super(message, cause === undefined ? undefined : { cause });
    this.name = "McpOverAcpError";
    this.code = code;
  }
}

const toBridgeError = (cause) =>
  cause instanceof McpOverAcpError
    ? cause
    : new McpOverAcpError(cause instanceof Error ? cause.message : String(cause), -32603, cause);

function protocolVersionOf(payload) {
  const result = isRecord(payload) ? payload.result : undefined;
  if (!isRecord(result)) return null;
  return typeof result.protocolVersion === "string" && result.protocolVersion.length > 0
    ? result.protocolVersion
    : null;
}

function errorMessageOf(error) {
  if (!isRecord(error)) return "The MCP server returned an error.";
  return typeof error.message === "string" && error.message.length > 0
    ? error.message
    : "The MCP server returned an error.";
}

function normalizeServerEntry(entry) {
  if (!isRecord(entry)) return undefined;
  const endpoint = typeof entry.endpoint === "string" ? entry.endpoint : typeof entry.url === "string" ? entry.url : undefined;
  if (!endpoint || endpoint.trim().length === 0) return undefined;
  const headers = {};
  if (Array.isArray(entry.headers)) {
    for (const pair of entry.headers) {
      if (isRecord(pair) && typeof pair.name === "string" && typeof pair.value === "string") {
        headers[pair.name.toLowerCase()] = pair.value;
      }
    }
  } else if (isRecord(entry.headers)) {
    for (const [key, value] of Object.entries(entry.headers)) {
      if (typeof value === "string") headers[key.toLowerCase()] = value;
    }
  }
  if (typeof entry.authorization === "string" && entry.authorization.length > 0) {
    headers.authorization = entry.authorization;
  }
  if (typeof entry.toolExposure === "string" && entry.toolExposure.length > 0) {
    headers[MCP_TOOL_EXPOSURE_HEADER] = entry.toolExposure;
  }
  return { endpoint, headers };
}

function buildServerMap(servers) {
  const map = new Map();
  if (servers instanceof Map) {
    for (const [id, entry] of servers.entries()) {
      const normalized = normalizeServerEntry(entry);
      if (typeof id === "string" && id.length > 0 && normalized !== undefined) map.set(id, normalized);
    }
    return map;
  }
  if (Array.isArray(servers)) {
    for (const entry of servers) {
      if (!isRecord(entry)) continue;
      const id = typeof entry.serverId === "string" && entry.serverId.length > 0 ? entry.serverId : undefined;
      const normalized = normalizeServerEntry(entry);
      if (id !== undefined && normalized !== undefined) map.set(id, normalized);
    }
    return map;
  }
  if (isRecord(servers)) {
    for (const [id, entry] of Object.entries(servers)) {
      const normalized = normalizeServerEntry(entry);
      if (id.length > 0 && normalized !== undefined) map.set(id, normalized);
    }
  }
  return map;
}

function sseEventData(rawEvent) {
  const lines = rawEvent.split(/\r\n|\r|\n/u);
  const eventType = lines.findLast((line) => line === "event" || line.startsWith("event:"));
  if (eventType !== undefined && !/^event(?:: ?(?:message)?)?$/u.test(eventType)) return "";
  return lines
    .filter((line) => line.startsWith("data:"))
    .map((line) => line.slice("data:".length).trimStart())
    .join("\n");
}

async function readSsePayloads(body, signal) {
  const reader = body.getReader();
  const onAbort = () => {
    void reader.cancel().catch(() => {});
  };
  signal?.addEventListener("abort", onAbort, { once: true });
  const decoder = new TextDecoder();
  const payloads = [];
  let eventParts = [];
  let unscanned = "";
  try {
    while (true) {
      if (signal?.aborted) throw new McpOverAcpError("The MCP call was stopped.");
      const { done, value } = await reader.read();
      if (done) break;
      let text = unscanned + decoder.decode(value, { stream: true });
      let separator = SSE_EVENT_SEPARATOR.exec(text);
      while (separator !== null) {
        eventParts.push(text.slice(0, separator.index));
        const data = sseEventData(eventParts.join(""));
        eventParts = [];
        text = text.slice(separator.index + separator[0].length);
        if (data.length > 0) payloads.push(JSON.parse(data));
        separator = SSE_EVENT_SEPARATOR.exec(text);
      }
      const scannedLength = Math.max(0, text.length - SEPARATOR_OVERLAP);
      eventParts.push(text.slice(0, scannedLength));
      unscanned = text.slice(scannedLength);
    }
    const trailing = sseEventData(eventParts.join("") + unscanned + decoder.decode());
    if (trailing.length > 0) payloads.push(JSON.parse(trailing));
    return payloads;
  } finally {
    signal?.removeEventListener("abort", onAbort);
    try {
      await reader.cancel().catch(() => {});
      reader.releaseLock();
    } catch {
      // ignore
    }
  }
}

async function readResponsePayloads(response, signal) {
  if (response.status === 202 || response.status === 204) {
    await response.body?.cancel?.().catch(() => {});
    return [];
  }
  const mediaType = (response.headers?.get?.("content-type") ?? "").split(";", 1)[0].trim().toLowerCase();
  if (mediaType === "text/event-stream" && response.body && typeof response.body.getReader === "function") {
    return readSsePayloads(response.body, signal);
  }
  if (response.body === null) return [];
  if (typeof response.text === "function") {
    const raw = await response.text();
    if (raw.trim().length === 0) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : [parsed];
  }
  return [];
}

function createMutex() {
  let tail = Promise.resolve();
  return async (fn) => {
    const prev = tail;
    let release;
    tail = new Promise((resolve) => {
      release = resolve;
    });
    await prev;
    try {
      return await fn();
    } finally {
      release();
    }
  };
}

export function createMcpOverAcpBridge({
  servers = [],
  fetchImpl = fetch,
  allocateConnectionId,
  disconnectTimeoutMs = DISCONNECT_TIMEOUT_MS,
} = {}) {
  const serverMap = buildServerMap(servers);
  const connections = new Map();
  let nextConnectionNumber = 0;
  let callsController = new AbortController();

  const nextId = () =>
    typeof allocateConnectionId === "function" ? allocateConnectionId() : `mcp-conn-${++nextConnectionNumber}`;

  const connectionFor = (connectionId) => {
    if (typeof connectionId !== "string" || connectionId.length === 0) {
      throw new McpOverAcpError("MCP-over-ACP request requires a connectionId.");
    }
    const connection = connections.get(connectionId);
    if (connection === undefined) {
      throw new McpOverAcpError(`Unknown MCP-over-ACP connection "${connectionId}".`);
    }
    return connection;
  };

  // Serialize calls on a connection until protocolVersion is negotiated; afterwards run freely.
  const untilNegotiated = (connection, fn) =>
    connection.protocolVersion === null ? connection.withInitLock(fn) : fn();

  const send = async (connection, payload) => {
    const controller = callsController;
    if (controller.signal.aborted) {
      throw new McpOverAcpError("The MCP call was stopped.");
    }
    const run = untilNegotiated(connection, async () => {
      if (controller.signal.aborted) {
        throw new McpOverAcpError("The MCP call was stopped.");
      }
      const body = JSON.stringify(payload);
      if (Buffer.byteLength(body, "utf8") > MAX_MESSAGE_BYTES) {
        throw new McpOverAcpError("MCP-over-ACP message exceeds 8 MiB.");
      }
      const headers = {
        ...connection.server.headers,
        "content-type": "application/json",
        accept: "application/json, text/event-stream",
        ...(connection.sessionId === null ? {} : { "mcp-session-id": connection.sessionId }),
        ...(connection.protocolVersion === null ? {} : { "mcp-protocol-version": connection.protocolVersion }),
      };
      let response;
      try {
        response = await fetchImpl(connection.server.endpoint, {
          method: "POST",
          signal: controller.signal,
          headers,
          body,
        });
      } catch (cause) {
        if (controller.signal.aborted) throw new McpOverAcpError("The MCP call was stopped.", -32603, cause);
        throw toBridgeError(cause);
      }
      const nextSessionId = response.headers?.get?.("mcp-session-id");
      if (typeof nextSessionId === "string" && nextSessionId.length > 0) {
        connection.sessionId = nextSessionId;
      }
      if (!response.ok) {
        await response.body?.cancel?.().catch(() => {});
        throw new McpOverAcpError(`MCP endpoint responded with HTTP ${response.status}.`);
      }
      let payloads;
      try {
        payloads = await readResponsePayloads(response, controller.signal);
      } catch (cause) {
        if (controller.signal.aborted) throw new McpOverAcpError("The MCP call was stopped.", -32603, cause);
        throw toBridgeError(cause);
      }
      for (const item of payloads) {
        connection.protocolVersion = protocolVersionOf(item) ?? connection.protocolVersion;
      }
      return payloads;
    });

    return await new Promise((resolve, reject) => {
      const onAbort = () => reject(new McpOverAcpError("The MCP call was stopped."));
      if (controller.signal.aborted) {
        onAbort();
        return;
      }
      controller.signal.addEventListener("abort", onAbort, { once: true });
      run.then(
        (value) => {
          controller.signal.removeEventListener("abort", onAbort);
          resolve(value);
        },
        (cause) => {
          controller.signal.removeEventListener("abort", onAbort);
          reject(toBridgeError(cause));
        },
      );
    });
  };

  const connect = async (request) => {
    const serverId = isRecord(request) && typeof request.serverId === "string" ? request.serverId : "";
    const server = serverMap.get(serverId);
    if (server === undefined) {
      throw new McpOverAcpError(`Unknown ACP MCP server "${serverId}".`);
    }
    if (connections.size >= MAX_CONNECTIONS) {
      throw new McpOverAcpError("Too many MCP-over-ACP connections.");
    }
    const connectionId = String(await nextId());
    connections.set(connectionId, {
      server,
      withInitLock: createMutex(),
      sessionId: null,
      protocolVersion: null,
      nextRequestId: 0,
    });
    return { connectionId };
  };

  const message = async (request) => {
    if (!isRecord(request) || typeof request.method !== "string" || request.method.length === 0) {
      throw new McpOverAcpError("MCP-over-ACP message requires a method.");
    }
    const connection = connectionFor(request.connectionId);
    const id = ++connection.nextRequestId;
    const payloads = await send(connection, {
      jsonrpc: "2.0",
      id,
      method: request.method,
      ...(request.params == null ? {} : { params: request.params }),
    });
    const envelope = payloads.find((payload) => isRecord(payload) && payload.id === id);
    if (!isRecord(envelope)) {
      throw new McpOverAcpError("MCP server did not return a matching response.");
    }
    if (envelope.error !== undefined) {
      throw new McpOverAcpError(errorMessageOf(envelope.error), -32603);
    }
    return envelope.result ?? null;
  };

  const notification = async (request) => {
    if (!isRecord(request) || typeof request.method !== "string" || request.method.length === 0) {
      throw new McpOverAcpError("MCP-over-ACP notification requires a method.");
    }
    const connection = connectionFor(request.connectionId);
    await send(connection, {
      jsonrpc: "2.0",
      method: request.method,
      ...(request.params == null ? {} : { params: request.params }),
    });
  };

  const disconnect = async (request) => {
    const connectionId = isRecord(request) ? request.connectionId : undefined;
    const connection = connectionFor(connectionId);
    connections.delete(connectionId);
    const timeoutController = new AbortController();
    const timer = setTimeout(() => timeoutController.abort(), disconnectTimeoutMs);
    try {
      await new Promise((resolve, reject) => {
        const onTimeout = () => reject(new McpOverAcpError("MCP endpoint did not answer disconnect."));
        timeoutController.signal.addEventListener("abort", onTimeout, { once: true });
        untilNegotiated(connection, async () => {
          const sessionId = connection.sessionId;
          if (sessionId === null) return;
          const headers = {
            ...connection.server.headers,
            "mcp-session-id": sessionId,
            ...(connection.protocolVersion === null ? {} : { "mcp-protocol-version": connection.protocolVersion }),
          };
          const response = await fetchImpl(connection.server.endpoint, {
            method: "DELETE",
            signal: timeoutController.signal,
            headers,
          });
          if (!response.ok && response.status !== 404) {
            await response.body?.cancel?.().catch(() => {});
            throw new McpOverAcpError(`MCP endpoint rejected disconnect with HTTP ${response.status}.`);
          }
          await response.body?.cancel?.().catch(() => {});
        }).then(
          (value) => {
            timeoutController.signal.removeEventListener("abort", onTimeout);
            resolve(value);
          },
          (cause) => {
            timeoutController.signal.removeEventListener("abort", onTimeout);
            reject(toBridgeError(cause));
          },
        );
      });
      return {};
    } catch (cause) {
      connections.set(connectionId, connection);
      throw toBridgeError(cause);
    } finally {
      clearTimeout(timer);
    }
  };

  const stopCalls = () => {
    const previous = callsController;
    callsController = new AbortController();
    previous.abort();
  };

  const dispose = async () => {
    const ids = [...connections.keys()];
    await Promise.allSettled(ids.map((connectionId) => disconnect({ connectionId })));
  };

  return {
    connect,
    message,
    notification,
    disconnect,
    stopCalls,
    dispose,
    hasServer: (serverId) => serverMap.has(serverId),
    get connectionCount() {
      return connections.size;
    },
  };
}
