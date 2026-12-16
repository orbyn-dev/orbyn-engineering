import { withTimeout } from "../shared.mjs";
import { ASK_EVERYTHING, INVENTORY_TIMEOUT_MS, hostError } from "./server.mjs";

const isPlainObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);

/** Strips trailing slashes from a directory path while keeping root `/` intact. */
export function stripTrailingSlash(directory) {
  if (typeof directory !== "string") return directory;
  return directory.length > 1 ? directory.replace(/\/+$/, "") : directory;
}

function stringRecord(input) {
  if (!isPlainObject(input)) return undefined;
  const out = {};
  for (const [k, v] of Object.entries(input)) {
    if (typeof v === "string") out[k] = v;
  }
  return Object.keys(out).length > 0 ? out : undefined;
}

/** Converts a session MCP server spec into OpenCode's `local` or `remote` config shape. */
export function mcpServerConfig(spec) {
  if (!isPlainObject(spec)) return undefined;
  const transport = isPlainObject(spec.transport) ? spec.transport : spec;
  const kind = transport.type;
  if (kind === "local" || kind === "stdio") {
    const command = Array.isArray(transport.command)
      ? transport.command.filter((x) => typeof x === "string" && x.length > 0)
      : typeof transport.command === "string" && transport.command.length > 0
        ? [transport.command, ...(Array.isArray(transport.args) ? transport.args.filter((x) => typeof x === "string") : [])]
        : [];
    if (command.length === 0) return undefined;
    const environment = stringRecord(transport.environment ?? transport.env);
    return { type: "local", command, ...(environment ? { environment } : {}) };
  }
  if (kind === "remote" || kind === "http" || kind === "sse") {
    if (typeof transport.url !== "string" || transport.url.trim().length === 0) return undefined;
    const headers = stringRecord(transport.headers);
    return { type: "remote", url: transport.url.trim(), ...(headers ? { headers } : {}) };
  }
  return undefined;
}

function sanitizeSegment(value) {
  return String(value ?? "")
    .replace(/[^a-zA-Z0-9_-]+/g, "-")
    .replace(/^-+|-+$/g, "") || "s";
}

/** Builds a deterministic per-session MCP server name prefix for permission isolation. */
export function sessionMcpPrefix(sessionId) {
  return `orbyn-${sanitizeSegment(sessionId)}`;
}

/**
 * Registers per-session MCP servers via `client.mcp.add({ server, location: { directory }, config })`.
 * Accepts either an array of `{ name, ... }` entries or a record `{ [name]: config }`.
 */
export async function registerSessionMcp(client, sessionId, directory, mcpServers, ctx) {
  if (!mcpServers || typeof client?.mcp?.add !== "function") return { registered: [], names: [] };
  const entries = Array.isArray(mcpServers)
    ? mcpServers
    : isPlainObject(mcpServers)
      ? Object.entries(mcpServers).map(([name, spec]) => ({ name, ...spec }))
      : [];
  if (entries.length === 0) return { registered: [], names: [] };

  const dir = stripTrailingSlash(directory);
  const prefix = sessionMcpPrefix(sessionId);
  const registered = [];
  const names = [];

  for (const entry of entries) {
    if (!entry || typeof entry.name !== "string" || entry.name.trim().length === 0) continue;
    const config = mcpServerConfig(entry);
    if (!config) continue;
    const name = `${prefix}-${sanitizeSegment(entry.name)}`;
    registered.push({ name, directory: dir });
    try {
      await withTimeout(
        Promise.resolve().then(() => client.mcp.add({ server: name, location: { directory: dir }, config })),
        INVENTORY_TIMEOUT_MS,
        () => new Error("Timed out adding MCP server."),
      );
      names.push(name);
    } catch (cause) {
      ctx?.log?.({ type: "mcpAddFailed", server: name, message: String(cause?.message ?? cause) });
    }
  }
  return { registered, names };
}

function isNotFoundError(cause) {
  if (!cause) return false;
  if (cause.name === "McpServerNotFoundError" || cause._tag === "McpServerNotFoundError") return true;
  if (cause.status === 404) return true;
  return /not\s+found/i.test(String(cause.message ?? ""));
}

/** Removes registered per-session MCP servers via `client.mcp.remove`, ignoring not-found errors. */
export async function removeSessionMcp(client, registered, ctx) {
  if (!Array.isArray(registered) || registered.length === 0 || typeof client?.mcp?.remove !== "function") return;
  await Promise.allSettled(
    registered.map(async ({ name, directory }) => {
      try {
        await withTimeout(
          Promise.resolve().then(() => client.mcp.remove({ server: name, location: { directory } })),
          5_000,
          () => new Error("Timed out removing MCP server."),
        );
      } catch (cause) {
        if (isNotFoundError(cause)) return;
        ctx?.log?.({ type: "mcpRemoveFailed", server: name, message: String(cause?.message ?? cause) });
      }
    }),
  );
}

/**
 * Builds session permission rules with:
 * - base rules (`options.permissions ?? ASK_EVERYTHING`),
 * - per-session MCP isolation (`orbyn-*` denied, then this session's `${name}_*` allowed sorted by length),
 * - `disabledSkills` deny rules appended after all allow rules.
 */
export function buildSessionPermissions({ basePermissions, mcpNames = [], disabledSkills = [] } = {}) {
  const rules = Array.isArray(basePermissions) ? [...basePermissions] : [...ASK_EVERYTHING];
  if (Array.isArray(mcpNames) && mcpNames.length > 0) {
    rules.push({ action: "orbyn-*", resource: "*", effect: "deny" });
    const allowRules = mcpNames
      .map((name) => ({ action: `${name}_*`, resource: "*", effect: "allow" }))
      .sort((a, b) => a.action.length - b.action.length);
    rules.push(...allowRules);
  }
  if (Array.isArray(disabledSkills) && disabledSkills.length > 0) {
    for (const skillName of disabledSkills) {
      if (typeof skillName === "string" && skillName.trim().length > 0) {
        rules.push({ action: "skill", resource: skillName, effect: "deny" });
      }
    }
  }
  return rules;
}

/** Lists skills for a directory via `client.skill.list({ location: { directory } })`. */
export async function listSkills(client, directory) {
  if (typeof client?.skill?.list !== "function") {
    throw hostError("UnsupportedSkills", "This version of OpenCode does not support listing skills.", "unsupported");
  }
  const input = directory ? { location: { directory: stripTrailingSlash(directory) } } : {};
  const res = await withTimeout(
    Promise.resolve().then(() => client.skill.list(input)),
    INVENTORY_TIMEOUT_MS,
    () => hostError("OpenCodeTimeout", "Timed out reading OpenCode's skills.", "network"),
  );
  return Array.isArray(res?.data) ? res.data : Array.isArray(res) ? res : [];
}

/** Lists commands for a directory via `client.command.list({ location: { directory } })`. */
export async function listCommands(client, directory) {
  if (typeof client?.command?.list !== "function") {
    throw hostError("UnsupportedCommands", "This version of OpenCode does not support listing commands.", "unsupported");
  }
  const input = directory ? { location: { directory: stripTrailingSlash(directory) } } : {};
  const res = await withTimeout(
    Promise.resolve().then(() => client.command.list(input)),
    INVENTORY_TIMEOUT_MS,
    () => hostError("OpenCodeTimeout", "Timed out reading OpenCode's commands.", "network"),
  );
  return Array.isArray(res?.data) ? res.data : Array.isArray(res) ? res : [];
}
