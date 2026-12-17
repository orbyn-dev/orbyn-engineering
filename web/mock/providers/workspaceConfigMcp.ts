/** Round-28 Codex MCP server editing through config ownership: bounded validation, preview changes, read names/transport only. */
import type { ProviderConfigView } from "../../src/generated/ProviderConfigView.ts";
import { err, type MockResponse } from "../api/types.ts";

export type McpTransport = "stdio" | "http" | "unknown";
export interface McpServerView { name: string; transport: McpTransport }
export interface ConfigMcpView { servers: McpServerView[]; server_count: number; editable: boolean; locked_by?: string | null; structured: boolean }
export type McpEditTransport = "stdio" | "http";
export type McpAction = "add" | "update" | "remove";
export interface ConfigMcpEdit { action: McpAction; name: string; rename_to?: string; transport?: McpEditTransport; command?: string; args?: string[]; url?: string }
export interface ConfigMcpChange { action: McpAction; name: string; rename_to?: string; transport?: McpEditTransport; transport_before?: McpTransport; connection_changed: boolean }
export type McpCapableView = ProviderConfigView & { mcp?: ConfigMcpView; read_only?: boolean; locks_unknown?: boolean; read_only_reason?: string | null };

const CONTROL = /[\u0000-\u001f\u007f]/;
const printable = (value: string) => !CONTROL.test(value);
const validName = (value: string) => { const text = value.trim(); return text.length >= 1 && text.length <= 120 && printable(text); };
const validCommand = (value: string) => value.length >= 1 && value.length <= 1024 && printable(value);
const validUrl = (value: string) => value.length >= 1 && value.length <= 2048 && /^https?:\/\/\S+$/.test(value) && printable(value);
const bad = (message: string): MockResponse => err(400, "invalid_input", message);

export const MCP_STRUCTURED_COPY = "The Codex profile's `mcp_servers` has a shape Orbyn cannot edit. Edit MCP servers in the provider's own configuration.";

export function mcpLockRefusal(view: McpCapableView): MockResponse | null {
  const mcp = view.mcp;
  if (!mcp) return null;
  if (mcp.locked_by) return err(409, "config_locked", "Codex admin requirements lock `mcp_servers`. Orbyn cannot change it here.");
  if (mcp.structured) return err(409, "config_mcp_structured", MCP_STRUCTURED_COPY);
  if (view.read_only === true) {
    const reason = view.read_only_reason ?? "This profile is read-only; nothing was written.";
    return err(409, view.locks_unknown ? "config_locks_unknown" : "config_read_only", reason.endsWith("Nothing was changed.") ? reason : `${reason} Nothing was changed.`);
  }
  return null;
}

function transportError(name: string, transport: unknown): MockResponse | null {
  if (transport === undefined) return null;
  if (transport === "stdio" || transport === "http") return null;
  return bad(`Choose a transport for MCP server \`${name}\`: stdio or http.`);
}

function validateConnection(name: string, transport: McpEditTransport | undefined, edit: ConfigMcpEdit, required: boolean): MockResponse | null {
  const command = edit.command?.trim();
  const args = edit.args;
  const url = edit.url?.trim();
  if (edit.transport !== undefined && edit.transport !== transport) return bad(`Choose a transport for MCP server \`${name}\`: stdio or http.`);
  if (transport === "stdio") {
    if (edit.url !== undefined) return bad(`The stdio MCP server \`${name}\` cannot set a URL.`);
    if (required && (command === undefined || command === "")) return bad(`The stdio MCP server \`${name}\` needs a command.`);
    if (command !== undefined && !validCommand(command)) return bad(`The command for MCP server \`${name}\` must be 1 to 1024 printable characters.`);
    if (args !== undefined) {
      if (args.length > 32) return bad(`MCP server \`${name}\` can have at most 32 arguments.`);
      if (args.some((arg) => arg.length > 512 || !printable(arg))) return bad(`Each argument for MCP server \`${name}\` must be at most 512 printable characters.`);
    }
    return null;
  }
  if (edit.command !== undefined || edit.args !== undefined) return bad(`The http MCP server \`${name}\` cannot set a command or arguments.`);
  if (required && (url === undefined || url === "")) return bad(`The http MCP server \`${name}\` needs a URL.`);
  if (url !== undefined && !validUrl(url)) return bad(`The URL for MCP server \`${name}\` must start with http:// or https:// and be at most 2048 characters.`);
  return null;
}

/** Validate MCP edits against the current names/transports; returns 400/409 or the name/transport-only diff and next view. */
export function mcpEditResult(view: McpCapableView, rawEdits: ConfigMcpEdit[], scenario: string): { error?: MockResponse; changes?: ConfigMcpChange[]; next?: ConfigMcpView } {
  const mcp = view.mcp;
  if (!mcp) return { error: err(400, "invalid_input", "MCP server editing is not available for this profile.") };
  if (rawEdits.length === 0) return { changes: [], next: mcp };
  const lock = mcpLockRefusal(view);
  if (lock) return { error: lock };
  if (scenario === "providers-codex-mcp-validation" && rawEdits.some((edit) => edit.action === "add" && edit.name.trim() === "new-server")) {
    return { error: bad("MCP server `new-server` already exists.") };
  }
  const current = new Map(mcp.servers.map((server) => [server.name, server.transport] as const));
  const effective = new Map(current);
  const changes: ConfigMcpChange[] = [];
  const seen = new Set<string>();
  for (const raw of rawEdits) {
    const action = raw.action;
    if (action !== "add" && action !== "update" && action !== "remove") return { error: bad("Choose an MCP server action: add, update or remove.") };
    const name = typeof raw.name === "string" ? raw.name.trim() : "";
    if (action !== "update" && raw.rename_to !== undefined) return { error: bad("Only an update can rename an MCP server.") };
    if (action === "remove" && (raw.transport !== undefined || raw.command !== undefined || raw.args !== undefined || raw.url !== undefined)) return { error: bad(`A removal cannot set other fields for MCP server \`${name}\`.`) };
    if (!validName(name)) return { error: bad("An MCP server name must be 1 to 120 printable characters.") };
    if (seen.has(name)) return { error: bad(`MCP server \`${name}\` is listed twice.`) };
    seen.add(name);
    if (action === "add") {
      if (effective.has(name)) return { error: bad(`MCP server \`${name}\` already exists.`) };
      if (effective.size >= 64) return { error: bad("The Codex profile can have at most 64 MCP servers.") };
      const transport = raw.transport;
      const tErr = transportError(name, transport);
      if (tErr) return { error: tErr };
      const chosen = transport as McpEditTransport;
      const cErr = validateConnection(name, chosen, raw, true);
      if (cErr) return { error: cErr };
      effective.set(name, chosen);
      changes.push({ action: "add", name, transport: chosen, connection_changed: true });
      continue;
    }
    if (!effective.has(name)) return { error: bad(`MCP server \`${name}\` was not found.`) };
    const before = effective.get(name)!;
    if (action === "remove") {
      effective.delete(name);
      changes.push({ action: "remove", name, transport_before: before, connection_changed: false });
      continue;
    }
    let renamed: string | undefined;
    if (raw.rename_to !== undefined) {
      const candidate = raw.rename_to.trim();
      if (candidate !== name) {
        if (!validName(candidate)) return { error: bad(`Use a 1 to 120 character printable name when renaming MCP server \`${name}\`.`) };
        if (effective.has(candidate)) return { error: bad(`MCP server \`${candidate}\` already exists.`) };
        renamed = candidate;
      }
    }
    const tErr = transportError(name, raw.transport);
    if (tErr) return { error: tErr };
    const nextTransport = (raw.transport ?? before) as McpEditTransport;
    const transportChanged = raw.transport !== undefined && raw.transport !== before;
    if (before === "unknown") return { error: bad("This MCP server shape cannot be edited here.") };
    const cErr = validateConnection(name, nextTransport, raw, transportChanged);
    if (cErr) return { error: cErr };
    const connectionChanged = raw.command !== undefined || raw.args !== undefined || raw.url !== undefined || transportChanged;
    if (!renamed && !transportChanged && !connectionChanged) return { error: bad("An MCP server update must change the name, transport, command, arguments or URL.") };
    effective.delete(name);
    effective.set(renamed ?? name, nextTransport);
    changes.push({ action: "update", name, ...(renamed ? { rename_to: renamed } : {}), transport: nextTransport, transport_before: before, connection_changed: connectionChanged });
  }
  const servers = [...effective.entries()].map(([serverName, transport]) => ({ name: serverName, transport })).sort((a, b) => a.name.localeCompare(b.name));
  return { changes, next: { ...mcp, servers, server_count: servers.length } };
}

/** Restore diff for names/transports only: Add for new names, Remove for gone, Update when transport differs; connection_changed false. */
export function mcpRestoreChanges(current: ConfigMcpView | undefined, restored: ConfigMcpView | undefined): ConfigMcpChange[] {
  const currentMap = new Map((current?.servers ?? []).map((server) => [server.name, server.transport] as const));
  const restoredMap = new Map((restored?.servers ?? []).map((server) => [server.name, server.transport] as const));
  const changes: ConfigMcpChange[] = [];
  for (const [name, transport] of restoredMap) {
    const before = currentMap.get(name);
    if (before === undefined) changes.push({ action: "add", name, transport: transport === "unknown" ? undefined : transport, connection_changed: false });
    else if (before !== transport) changes.push({ action: "update", name, transport: transport === "unknown" ? undefined : transport, transport_before: before, connection_changed: false });
  }
  for (const [name, transport] of currentMap) {
    if (!restoredMap.has(name)) changes.push({ action: "remove", name, transport_before: transport, connection_changed: false });
  }
  return changes;
}
