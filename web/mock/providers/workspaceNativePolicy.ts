/** Round-25 mock: provider-owned MCP/permission read model (`ProviderBehaviorView.native_policy`) for Codex/Claude; other providers absent. */
export type NativePolicyOwner = "user" | "admin" | "unknown";
export type NativeMcpTransport = "stdio" | "http" | "sse" | "unknown";
export interface NativeMcpServerView { name: string; transport: NativeMcpTransport }
export interface NativePermissionsView {
  source: string;
  configured: boolean;
  approval_policy?: string | null;
  sandbox_mode?: string | null;
  default_mode?: string | null;
  allow_count?: number | null;
  deny_count?: number | null;
  ask_count?: number | null;
  additional_directories_count?: number | null;
}
export interface NativeMcpView {
  source: string;
  scope: "config" | "project";
  server_count: number;
  servers: NativeMcpServerView[];
  servers_omitted: number;
}
export interface NativePolicyView {
  owner: NativePolicyOwner;
  read_only: true;
  admin_managed: boolean;
  locks_unknown: boolean;
  config_pointer: boolean;
  read_only_reason?: string | null;
  source?: string | null;
  admin_source?: string | null;
  permissions?: NativePermissionsView | null;
  mcp?: NativeMcpView | null;
  notes: string[];
}

const ADMIN_READONLY = "Managed by your organization (admin/MDM policy). MCP and permission settings are read-only here and their effective values are not shown.";
const ADMIN_UNREADABLE = "Admin policy settings exist but could not be read, so MCP and permission settings cannot be reported.";
const CLAUDE_UNREADABLE = "The Claude settings could not be read safely; MCP and permission settings are not reported.";
const CODEX_SOURCE = "Codex config.toml";
const CLAUDE_SOURCE = "Claude settings.json";
const PROJECT_MCP = "Project .mcp.json";
const CODEX_ADMIN = "Codex admin requirements";
const CLAUDE_ADMIN = "Claude managed policy settings";
const CODEX_MCP_SERVERS: NativeMcpServerView[] = [
  { name: "filesystem", transport: "stdio" },
  { name: "linear", transport: "sse" },
  { name: "notion", transport: "http" },
];
const CLAUDE_MCP_SERVERS: NativeMcpServerView[] = [
  { name: "atlas-docs", transport: "http" },
  { name: "design-files", transport: "stdio" },
];
const mcpOf = (source: string, scope: "config" | "project", servers: NativeMcpServerView[], omitted = 0): NativeMcpView => ({
  source, scope, server_count: servers.length + omitted, servers, servers_omitted: omitted,
});
const sorted = (servers: NativeMcpServerView[]) => [...servers].sort((a, b) => a.name.localeCompare(b.name));
const omittedServers = (): NativeMcpServerView[] => Array.from({ length: 53 }, (_, index) => ({
  name: `server-${String(index + 1).padStart(2, "0")}`,
  transport: (["stdio", "http", "sse"] as const)[index % 3]!,
})).sort((a, b) => a.name.localeCompare(b.name));
const userPolicy = (source: string, permissions: NativePermissionsView, mcp: NativeMcpView | undefined, notes: string[], configPointer = true): NativePolicyView => ({
  owner: "user", read_only: true, admin_managed: false, locks_unknown: false, config_pointer: configPointer, source, permissions, ...(mcp ? { mcp } : {}), notes,
});
const adminPolicy = (adminSource: string, notes: string[]): NativePolicyView => ({
  owner: "admin", read_only: true, admin_managed: true, locks_unknown: false, config_pointer: false, admin_source: adminSource, read_only_reason: ADMIN_READONLY, notes,
});

function codexPolicy(scenario: string): NativePolicyView | undefined {
  switch (scenario) {
    case "providers-mcp-permissions-locked":
      return adminPolicy(CODEX_ADMIN, ["Admin/MDM policy values are not shown here; this device reports only that a readable admin policy exists."]);
    case "providers-mcp-permissions-unknown":
      return { owner: "unknown", read_only: true, admin_managed: true, locks_unknown: true, config_pointer: false, admin_source: CODEX_ADMIN, read_only_reason: ADMIN_UNREADABLE, notes: ["No MCP or permission values are guessed when the admin policy cannot be read."] };
    case "providers-mcp-permissions-empty":
      return userPolicy(CODEX_SOURCE, { source: CODEX_SOURCE, configured: false }, mcpOf(CODEX_SOURCE, "config", []), ["No MCP servers or approval/sandbox settings are set in Codex config.toml."]);
    case "providers-mcp-permissions-missing":
      return { owner: "user", read_only: true, admin_managed: false, locks_unknown: false, config_pointer: false, notes: ["No Codex config.toml was found; MCP and permission settings are not reported."] };
    case "providers-mcp-permissions-omitted": {
      const servers = omittedServers().slice(0, 50);
      return userPolicy(CODEX_SOURCE, { source: CODEX_SOURCE, configured: true, approval_policy: "on-request", sandbox_mode: "workspace-write" }, mcpOf(CODEX_SOURCE, "config", servers, 3), ["Only the first 50 MCP servers are shown; the rest are counted but not listed."]);
    }
    default:
      return userPolicy(CODEX_SOURCE, { source: CODEX_SOURCE, configured: true, approval_policy: "on-request", sandbox_mode: "workspace-write" }, mcpOf(CODEX_SOURCE, "config", sorted(CODEX_MCP_SERVERS)), ["MCP and permission settings come from the provider's own configuration; Orbyn only reads them.", "Cloud or MDM policies may not be visible from this device."]);
  }
}

function claudePolicy(scenario: string, projectId: string | undefined): NativePolicyView | undefined {
  const hasProject = Boolean(projectId);
  switch (scenario) {
    case "providers-mcp-permissions-locked":
      return adminPolicy(CLAUDE_ADMIN, ["Admin/MDM policy values are not shown here; this device reports only that a readable admin policy exists."]);
    case "providers-mcp-permissions-unknown":
      return { owner: "unknown", read_only: true, admin_managed: false, locks_unknown: false, config_pointer: false, source: CLAUDE_SOURCE, read_only_reason: CLAUDE_UNREADABLE, notes: ["No MCP or permission values are guessed when the config cannot be read safely."] };
    case "providers-mcp-permissions-empty":
      return userPolicy(CLAUDE_SOURCE, { source: CLAUDE_SOURCE, configured: false }, hasProject ? mcpOf(PROJECT_MCP, "project", []) : undefined, hasProject ? ["No permission rules are set in Claude settings.json.", "Project .mcp.json has no MCP servers."] : ["No permission rules are set in Claude settings.json.", "No project is selected, so project .mcp.json cannot be read; MCP servers are not reported."]);
    case "providers-mcp-permissions-missing":
      return { owner: "user", read_only: true, admin_managed: false, locks_unknown: false, config_pointer: false, source: CLAUDE_SOURCE, ...(hasProject ? { mcp: mcpOf(PROJECT_MCP, "project", sorted(CLAUDE_MCP_SERVERS)) } : {}), notes: hasProject ? ["No Claude settings.json was found; permission settings are not reported.", "Project .mcp.json is read independently of Claude settings.json."] : ["No Claude settings.json was found; permission settings are not reported.", "No project is selected, so project .mcp.json cannot be read; MCP servers are not reported."] };
    case "providers-mcp-permissions-claude-no-project":
      return userPolicy(CLAUDE_SOURCE, { source: CLAUDE_SOURCE, configured: true, default_mode: "default", allow_count: 3, deny_count: 1, ask_count: 0, additional_directories_count: 0 }, undefined, ["No project is selected, so project .mcp.json cannot be read; MCP servers are not reported."]);
    default:
      if (!hasProject) return userPolicy(CLAUDE_SOURCE, { source: CLAUDE_SOURCE, configured: true, default_mode: "acceptEdits", allow_count: 4, deny_count: 1, ask_count: 2, additional_directories_count: 1 }, undefined, ["No project is selected, so project .mcp.json cannot be read; MCP servers are not reported."]);
      return userPolicy(CLAUDE_SOURCE, { source: CLAUDE_SOURCE, configured: true, default_mode: "acceptEdits", allow_count: 4, deny_count: 1, ask_count: 2, additional_directories_count: 1 }, mcpOf(PROJECT_MCP, "project", sorted(CLAUDE_MCP_SERVERS)), ["Project MCP servers come from the selected project's .mcp.json.", "Claude permission rules are counted only; rule text is not shown."]);
  }
}

/** Only Codex and Claude report provider-owned MCP/permission policy; every other provider is honestly absent. */
export function nativePolicyFor(scenario: string, family: string, projectId: string | undefined): NativePolicyView | undefined {
  if (family === "codex") return codexPolicy(scenario);
  if (family === "claude") return claudePolicy(scenario, projectId);
  return undefined;
}
