/** Round-25: read-only Permissions & MCP section in Behavior. Values come only from W10's native_policy read model; this section never edits. */
import { useId } from "react";
import { Callout, Facts, TonePill } from "../providerReadinessUi";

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
  servers: readonly NativeMcpServerView[];
  servers_omitted: number;
}
export interface NativePolicyView {
  owner: NativePolicyOwner;
  read_only?: boolean;
  admin_managed?: boolean;
  locks_unknown: boolean;
  config_pointer: boolean;
  read_only_reason?: string | null;
  source?: string | null;
  admin_source?: string | null;
  permissions?: NativePermissionsView | null;
  mcp?: NativeMcpView | null;
  notes?: readonly string[] | null;
}

const OWNER_LABEL: Record<NativePolicyOwner, string> = {
  user: "You (user-owned profile)",
  admin: "Your organization (admin/MDM policy)",
  unknown: "Not determined",
};
const SCOPE_LABEL: Record<NativeMcpView["scope"], string> = { config: "Config file", project: "Project .mcp.json" };
const countText = (count: number | null | undefined, configured: boolean, singular: string, plural: string) => {
  if (count === undefined) return configured ? "Not reported" : "Not configured";
  return `${count} ${count === 1 ? singular : plural}`;
};
const sourceLabel = (label: string, accountName?: string) => (accountName && label.startsWith("Codex config.toml") ? `${label} (${accountName} account)` : label);

export function NativePolicySection({ policy, accountName, onOpenConfig }: {
  policy: NativePolicyView | null | undefined;
  accountName?: string;
  onOpenConfig(): void;
}) {
  const headingId = useId();
  const heading = <h3 id={headingId} className="pw-h">Permissions &amp; MCP</h3>;
  if (!policy) {
    return (
      <section className="pw-native-policy" aria-labelledby={headingId} data-policy-section="mcp-permissions" data-owner="absent" data-read-only="true" data-locks-unknown="false" data-config-pointer="false">
        <div className="pw-native-policy-head">{heading}<TonePill tone="muted" label="Read-only" /><small className="pw-muted">Not editable here</small></div>
        <p data-policy-absent="true">Not reported here. Edit MCP and permission settings in the provider&apos;s own configuration.</p>
      </section>
    );
  }
  const ownerAdmin = policy.owner === "admin";
  const ownerUnknown = policy.owner === "unknown";
  const hideValues = ownerAdmin || ownerUnknown;
  const reasonTitle = ownerAdmin ? "Managed by your organization" : "Permissions & MCP not reported";
  const permissionFacts: Array<[string, string]> = policy.permissions ? [
    ["Source", sourceLabel(policy.permissions.source, accountName)],
    ["Default mode", policy.permissions.default_mode ?? (policy.permissions.configured ? "Not reported" : "Not configured")],
    ["Allow rules", countText(policy.permissions.allow_count, policy.permissions.configured, "rule", "rules")],
    ["Deny rules", countText(policy.permissions.deny_count, policy.permissions.configured, "rule", "rules")],
    ["Ask rules", countText(policy.permissions.ask_count, policy.permissions.configured, "rule", "rules")],
    ["Additional directories", countText(policy.permissions.additional_directories_count, policy.permissions.configured, "directory", "directories")],
  ] : [];
  const codexPermissionFacts: Array<[string, string]> = policy.permissions ? [
    ["Source", sourceLabel(policy.permissions.source, accountName)],
    ["Approval policy", policy.permissions.approval_policy ?? (policy.permissions.configured ? "Not reported" : "Not configured")],
    ["Sandbox", policy.permissions.sandbox_mode ?? (policy.permissions.configured ? "Not reported" : "Not configured")],
  ] : [];
  const isClaudeCounts = policy.permissions?.source === "Claude settings.json";
  const permissions = policy.permissions ?? undefined;
  const mcp = policy.mcp ?? undefined;
  const notes = policy.notes ?? [];
  const omitted = mcp?.servers_omitted ?? 0;
  const mcpCountText = mcp ? `${mcp.server_count} server${mcp.server_count === 1 ? "" : "s"}` : "Not reported";
  return (
    <section className="pw-native-policy" aria-labelledby={headingId} data-policy-section="mcp-permissions" data-owner={policy.owner} data-read-only="true" data-locks-unknown={policy.locks_unknown ? "true" : "false"} data-config-pointer={policy.config_pointer ? "true" : "false"} data-admin-managed={policy.admin_managed ? "true" : "false"}>
      <div className="pw-native-policy-head">{heading}<TonePill tone="muted" label="Read-only" /><small className="pw-muted">Not editable here</small></div>
      {policy.read_only_reason ? (
        <Callout title={reasonTitle} tone={ownerAdmin || ownerUnknown ? "warn" : "info"} role="note">
          <p data-policy-reason="true">{policy.read_only_reason}</p>
        </Callout>
      ) : null}
      <div data-policy-row="owner">
        <Facts items={[["Owner", OWNER_LABEL[policy.owner]]]} />
      </div>
      {policy.source || policy.admin_source ? (
        <div data-policy-row="source">
          <Facts items={[
            ...(policy.source ? [["Source", sourceLabel(policy.source, accountName)] as [string, string]] : []),
            ...(policy.admin_source ? [["Managed by", policy.admin_source] as [string, string]] : []),
          ]} />
        </div>
      ) : null}
      {!hideValues ? (
        <>
          {permissions ? (
            <div data-policy-row="permissions" data-permissions-configured={permissions.configured ? "true" : "false"}>
              <h4 className="pw-h">Permissions &amp; approval</h4>
              <Facts items={isClaudeCounts ? permissionFacts : codexPermissionFacts} />
              {permissions.configured ? null : <p className="pw-muted">Reported as not configured in {sourceLabel(permissions.source, accountName)}; Orbyn does not guess a policy value.</p>}
            </div>
          ) : (
            <div data-policy-row="permissions" data-permissions-absent="true">
              <h4 className="pw-h">Permissions &amp; approval</h4>
              <p>Not reported</p>
            </div>
          )}
          {mcp ? (
            <div data-policy-row="mcp" data-mcp-count={mcp.server_count} data-mcp-scope={mcp.scope} data-mcp-omitted={omitted}>
              <h4 className="pw-h">MCP servers</h4>
              <Facts items={[
                ["MCP servers", mcpCountText],
                ["Scope", SCOPE_LABEL[mcp.scope]],
                ["Source", sourceLabel(mcp.source, accountName)],
              ]} />
              {mcp.servers.length > 0 ? (
                <ul className="pw-native-policy-list" aria-label="MCP servers reported by the provider">
                  {mcp.servers.map((server) => (
                    <li key={server.name} data-mcp-server={server.name} data-transport={server.transport}><b>{server.name}</b><small>{server.transport}</small></li>
                  ))}
                </ul>
              ) : (
                <p className="pw-muted">No MCP servers are configured in {sourceLabel(mcp.source, accountName)}.</p>
              )}
              {mcp.servers_omitted > 0 ? (
                <p data-mcp-omitted-note="true">First {mcp.servers.length} shown · +{mcp.servers_omitted} not shown ({mcp.server_count} servers total).</p>
              ) : null}
            </div>
          ) : (
            <div data-policy-row="mcp" data-mcp-absent="true">
              <h4 className="pw-h">MCP servers</h4>
              <p>Not reported</p>
            </div>
          )}
        </>
      ) : null}
      {notes.length > 0 ? (
        <div data-policy-notes="true">
          {notes.map((note) => <p key={note} className="pw-muted">{note}</p>)}
        </div>
      ) : null}
      {policy.config_pointer ? (
        <div className="pw-native-policy-pointer">
          <button type="button" className="pw-link-button" data-open-config="true" onClick={onOpenConfig}>Open Config</button>
          <p className="pw-muted">Config edits model and effort only; MCP and permission settings are preserved there, not edited.</p>
        </div>
      ) : null}
    </section>
  );
}

export function nativePolicyOf(view: { native_policy?: NativePolicyView | null } | null | undefined): NativePolicyView | null {
  return view?.native_policy ?? null;
}
