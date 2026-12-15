// Clean delegation layer wiring ACP registry capabilities (MCP-over-ACP, client terminals/FS,
// URL elicitation, Copilot/Devin/OpenCode/Kimi flavors, generic subagent sessions) into the ACP family.

import { makeAcpClientPolicyGrants } from "./clientPolicy.mjs";
import { createClientTerminals, resolveEmbeddedTerminalContent } from "./clientTerminals.mjs";
import {
  COPILOT_SESSION_EVENT,
  extractAcpSubagentSessionEvent,
  makeCopilotSubagentRouting,
} from "./flavors.mjs";
import { createMcpOverAcpBridge } from "./mcpOverAcpBridge.mjs";
import {
  handleUrlElicitationComplete,
  publishUrlElicitation,
  resolveUrlElicitationDecision,
} from "./urlElicitation.mjs";

const isRecord = (value) => typeof value === "object" && value !== null && !Array.isArray(value);

function bridgeServersFromOptions(options) {
  if (!isRecord(options)) return [];
  const explicit = options.mcpBridgeServers;
  if (explicit instanceof Map || Array.isArray(explicit) || isRecord(explicit)) {
    const entries = explicit instanceof Map
      ? [...explicit.entries()].map(([serverId, value]) => ({ ...(isRecord(value) ? value : {}), serverId }))
      : Array.isArray(explicit)
        ? explicit
        : Object.entries(explicit).map(([serverId, value]) => ({ ...(isRecord(value) ? value : {}), serverId }));
    if (entries.length > 0) return entries;
  }
  const servers = Array.isArray(options.mcpServers) ? options.mcpServers : [];
  return servers.filter(
    (entry) =>
      isRecord(entry) &&
      typeof entry.serverId === "string" &&
      entry.serverId.length > 0 &&
      (typeof entry.endpoint === "string" || typeof entry.url === "string"),
  );
}

export function initSessionRegistry(session) {
  const options = isRecord(session.options) ? session.options : {};
  const bridgeServers = bridgeServersFromOptions(options);
  const mcpBridge =
    bridgeServers.length > 0
      ? createMcpOverAcpBridge({
          servers: bridgeServers,
          ...(typeof options.mcpFetch === "function" ? { fetchImpl: options.mcpFetch } : {}),
        })
      : undefined;

  const clientCaps = isRecord(options.clientCapabilities) ? options.clientCapabilities : {};
  const needsTerminals =
    clientCaps.terminal === true ||
    clientCaps.fs === true ||
    isRecord(clientCaps.fs) ||
    isRecord(options.clientPolicy);
  const grants = needsTerminals ? makeAcpClientPolicyGrants() : undefined;
  const terminals = needsTerminals
    ? createClientTerminals({
        cwd: session.cwd,
        policy: options.clientPolicy,
        grants,
        shellCommands: session.hooks?.shellCommands === true,
        env: session.spawn?.env,
        getTurnKey: () => session.run?.sendId ?? null,
      })
    : undefined;

  const copilotRouting = session.agent?.id === "copilot" ? makeCopilotSubagentRouting() : undefined;
  session.registry = { mcpBridge, terminals, grants, copilotRouting };
  return session.registry;
}

export function buildInitializeCapabilities(session) {
  const options = isRecord(session.options) ? session.options : {};
  const clientCaps = isRecord(options.clientCapabilities) ? options.clientCapabilities : {};
  const wantsUrlElicitation =
    clientCaps.urlElicitation === true ||
    options.urlElicitation === true ||
    isRecord(clientCaps.elicitation?.url) ||
    clientCaps.elicitation?.url === true;
  const capabilities = {
    elicitation: wantsUrlElicitation ? { form: {}, url: {} } : { form: {} },
  };
  if (clientCaps.terminal === true) {
    capabilities.terminal = true;
  }
  if (clientCaps.fs === true) {
    capabilities.fs = { readTextFile: true, writeTextFile: true };
  } else if (isRecord(clientCaps.fs)) {
    capabilities.fs = {
      ...(clientCaps.fs.readTextFile === true ? { readTextFile: true } : {}),
      ...(clientCaps.fs.writeTextFile === true ? { writeTextFile: true } : {}),
    };
  }
  const hookMeta = isRecord(session.hooks?.clientCapabilitiesMeta) ? session.hooks.clientCapabilitiesMeta : undefined;
  const optionMeta = isRecord(clientCaps._meta) ? clientCaps._meta : undefined;
  if (hookMeta !== undefined || optionMeta !== undefined) {
    capabilities._meta = { ...(hookMeta ?? {}), ...(optionMeta ?? {}) };
  }
  return capabilities;
}

function respondAsync(session, message, promise) {
  promise.then(
    (result) => {
      try {
        session.connection.respond(message.id, result);
      } catch {
        // ignore closed connection
      }
    },
    (cause) => {
      const code = typeof cause?.code === "number" ? cause.code : -32603;
      const msg = typeof cause?.message === "string" && cause.message.length > 0 ? cause.message : "Internal error";
      try {
        session.connection.respondError(message.id, code, msg);
      } catch {
        // ignore closed connection
      }
    },
  );
  return true;
}

export function handleRegistryAgentRequest(session, message, helpers) {
  const method = message?.method;
  const params = isRecord(message?.params) ? message.params : {};
  const registry = session.registry;

  if (
    (method === "elicitation/create" || method === "session/elicitation" || method === "unstable_session/elicitation") &&
    params.mode === "url"
  ) {
    return publishUrlElicitation(session, message, helpers);
  }

  if (registry?.mcpBridge !== undefined) {
    if (method === "mcp/connect") return respondAsync(session, message, registry.mcpBridge.connect(params));
    if (method === "mcp/message") return respondAsync(session, message, registry.mcpBridge.message(params));
    if (method === "mcp/disconnect") return respondAsync(session, message, registry.mcpBridge.disconnect(params));
  }

  if (registry?.terminals !== undefined) {
    if (method === "terminal/create") return respondAsync(session, message, registry.terminals.create(params));
    if (method === "terminal/output") return respondAsync(session, message, registry.terminals.output(params));
    if (method === "terminal/wait_for_exit") return respondAsync(session, message, registry.terminals.waitForExit(params));
    if (method === "terminal/kill") return respondAsync(session, message, registry.terminals.kill(params));
    if (method === "terminal/release") return respondAsync(session, message, registry.terminals.release(params));
    if (method === "fs/read_text_file") return respondAsync(session, message, registry.terminals.readTextFile(params));
    if (method === "fs/write_text_file") return respondAsync(session, message, registry.terminals.writeTextFile(params));
  }

  return false;
}

export function handleRegistryAgentNotification(session, method, params, helpers) {
  if (handleUrlElicitationComplete(session, method, params, helpers)) {
    return true;
  }
  if (method === "mcp/message" && session.registry?.mcpBridge !== undefined) {
    void session.registry.mcpBridge.notification(params).catch((cause) => {
      helpers.ctx?.log?.({ type: "mcpNotificationFailed", message: String(cause?.message ?? cause) });
    });
    return true;
  }
  if (method === COPILOT_SESSION_EVENT && session.registry?.copilotRouting !== undefined) {
    session.registry.copilotRouting.handleSessionEvent(params, {
      finishSubagent: (update) => {
        helpers.forSession(session, { type: "subagentUpdate", ...helpers.sendIdOf(session), update });
      },
      markSessionCompacted: () => {
        if (session.run && !session.run.done) {
          session.run.sawCompactionCompleted = true;
          helpers.emit(session.run, {
            type: "delta",
            sendId: session.run.sendId,
            update: { sessionUpdate: "compaction_update", status: "completed" },
          });
        }
      },
      reportForegroundWork: (work) => {
        helpers.forSession(session, { type: "foregroundWork", ...helpers.sendIdOf(session), ...work });
      },
    });
    return true;
  }
  return false;
}

export function normalizeRegistrySessionUpdate(session, params, helpers) {
  let normalized = params;
  if (session.registry?.copilotRouting !== undefined) {
    normalized = session.registry.copilotRouting.normalizeSessionUpdate(normalized);
  }
  if (typeof session.hooks?.normalizeSessionUpdate === "function") {
    normalized = session.hooks.normalizeSessionUpdate(normalized);
  }
  if (session.registry?.terminals !== undefined && isRecord(normalized?.update)) {
    const updated = resolveEmbeddedTerminalContent(
      normalized.update,
      normalized.sessionId ?? session.engineSessionId ?? "",
      session.registry.terminals.readOutputSnapshot,
    );
    if (updated !== normalized.update) normalized = { ...normalized, update: updated };
  }
  const subagentEvent = extractAcpSubagentSessionEvent(normalized);
  if (subagentEvent !== undefined && helpers?.forSession) {
    helpers.forSession(session, { type: "subagentSession", ...helpers.sendIdOf(session), event: subagentEvent });
  }
  return normalized;
}

export function filterPermissionOptions(session, params) {
  if (typeof session.hooks?.answerablePermissionOptions === "function") {
    return session.hooks.answerablePermissionOptions(params);
  }
  return Array.isArray(params?.options) ? params.options : [];
}

export function respondRegistryAsk(entry, decision, answerAsk) {
  if (entry?.kind !== "elicitationUrl") return false;
  answerAsk(entry, resolveUrlElicitationDecision(decision));
  return true;
}

export function stopSessionRegistryCalls(session) {
  session?.registry?.mcpBridge?.stopCalls();
}

export async function disposeSessionRegistry(session) {
  const registry = session?.registry;
  if (!registry) return;
  registry.mcpBridge?.stopCalls();
  await Promise.allSettled([
    registry.mcpBridge?.dispose(),
    registry.terminals?.dispose(),
  ]);
}
