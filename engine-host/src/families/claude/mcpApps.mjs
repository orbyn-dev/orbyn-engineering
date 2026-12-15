// MCP Apps and MCP OAuth request handlers for the Claude family.

const hostError = (name, message, kind) => Object.assign(new Error(message), { name, ...(kind ? { kind } : {}) });
const invalidRequest = (message) => hostError("InvalidRequest", message, "invalid_request");
const unsupportedSdkMethod = (method) => hostError("UnsupportedRequest", `${method} is not available in this SDK`);

function requireLiveQuery(sessions, sessionId) {
  if (sessionId !== undefined && sessionId !== null) {
    let session = sessions.get(sessionId);
    if (!session) {
      for (const candidate of sessions.values()) {
        if (candidate.engineSessionId === sessionId) {
          session = candidate;
          break;
        }
      }
    }
    if (!session) throw hostError("UnknownSession", "unknown session");
    if (!session.query) throw hostError("NoLiveQuery", "no live query for this session");
    return session.query;
  }
  let latest;
  for (const candidate of sessions.values()) {
    if (candidate.query) latest = candidate;
  }
  if (!latest) throw hostError("NoLiveQuery", "no live query for this session");
  return latest.query;
}

async function sendControlRequest(query, payload) {
  const send = query?.request;
  if (typeof send !== "function") {
    throw hostError("UnsupportedRequest", `This Claude Agent SDK cannot send ${payload.subtype}.`);
  }
  const reply = await send.call(query, payload);
  return reply && typeof reply === "object" && "response" in reply ? reply.response : reply;
}

function requireNonEmptyString(value, fieldName) {
  if (typeof value !== "string" || value.length === 0) {
    throw invalidRequest(`${fieldName} must be a non-empty string.`);
  }
  return value;
}

export async function handleMcpCall(sessions, request) {
  const query = requireLiveQuery(sessions, request.sessionId);
  const tool = requireNonEmptyString(request.tool, "tool");
  const server = request.server ?? request.serverName;
  const includeServer = typeof server === "string" && server.length > 0 && !tool.startsWith("mcp__");
  return await sendControlRequest(query, {
    subtype: "mcp_call",
    ...(includeServer ? { server } : {}),
    tool,
    arguments: request.arguments ?? {},
    result_not_for_model: request.resultNotForModel ?? true,
  });
}

export async function handleMcpReadResource(sessions, request) {
  const query = requireLiveQuery(sessions, request.sessionId);
  const server = requireNonEmptyString(request.server, "server");
  const uri = requireNonEmptyString(request.uri, "uri");
  if (typeof query.readMcpResource === "function") {
    return await query.readMcpResource(server, uri);
  }
  return await sendControlRequest(query, {
    subtype: "mcp_read_resource_v1",
    server,
    uri,
  });
}

export async function handleMcpToolInfo(sessions, request) {
  const query = requireLiveQuery(sessions, request.sessionId);
  const server = requireNonEmptyString(request.server, "server");
  const tool = requireNonEmptyString(request.tool, "tool");
  const meta = await sendControlRequest(query, {
    subtype: "mcp_tool_ui_meta_v1",
    server,
    tool,
  });
  return {
    name: tool,
    inputSchema: meta?.inputSchema ?? { type: "object", properties: {} },
    uiMeta: meta,
  };
}

export async function handleMcpAuthenticate(sessions, request) {
  const query = requireLiveQuery(sessions, request.sessionId);
  const serverName = requireNonEmptyString(request.serverName ?? request.server, "serverName");
  const res = await sendControlRequest(query, {
    subtype: "mcp_authenticate",
    serverName,
  });
  return {
    requiresUserAction: Boolean(res?.requiresUserAction),
    authUrl: typeof res?.authUrl === "string" ? res.authUrl : null,
  };
}

export async function handleMcpSubmitOAuthCallback(sessions, request) {
  const query = requireLiveQuery(sessions, request.sessionId);
  const serverName = requireNonEmptyString(request.serverName ?? request.server, "serverName");
  if (typeof query.mcpServerStatus === "function") {
    const statuses = await query.mcpServerStatus();
    if (Array.isArray(statuses) && statuses.some((s) => s?.name === serverName && s?.status === "connected")) {
      return { connected: true };
    }
  }
  let callbackUrl;
  try {
    if (typeof request.callbackUrl !== "string" || !request.callbackUrl.trim()) {
      throw new Error("empty");
    }
    callbackUrl = new URL(request.callbackUrl.trim()).toString();
  } catch {
    throw invalidRequest("callbackUrl must be a valid URL.");
  }
  await sendControlRequest(query, {
    subtype: "mcp_oauth_callback_url",
    serverName,
    callbackUrl,
  });
  if (typeof query.reconnectMcpServer !== "function") {
    throw unsupportedSdkMethod("reconnectMcpServer");
  }
  await query.reconnectMcpServer(serverName);
  return { connected: true };
}

export async function handleMcpReconnect(sessions, request) {
  const query = requireLiveQuery(sessions, request.sessionId);
  const serverName = requireNonEmptyString(request.serverName ?? request.server, "serverName");
  if (typeof query.reconnectMcpServer !== "function") {
    throw unsupportedSdkMethod("reconnectMcpServer");
  }
  await query.reconnectMcpServer(serverName);
  return { reconnected: true };
}
