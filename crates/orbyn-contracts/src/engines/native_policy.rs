//! Read-only provider-native MCP, tool and permission policy readback. This is a bounded
//! observation of what the provider's own effective configuration says; it never edits, never
//! returns secret values and never replaces the provider's own configuration surface.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// Who owns the native MCP and permission policy for this connection.
pub enum NativePolicyOwner {
    /// Readable user/provider configuration. This surface is still read-only; edit in the
    /// provider's own configuration (Config ownership shows the same file for model/effort).
    User,
    /// Admin/MDM policy owns MCP and permission policy; effective values are not shown here.
    Admin,
    /// Policy state could not be determined (admin policy or provider configuration unreadable).
    Unknown,
}
}

wire_enum! {
/// Where an MCP server list was read from.
pub enum NativeMcpScope {
    /// The provider's effective configuration file (Codex `config.toml`).
    Config,
    /// A project's `.mcp.json` (Claude project scope).
    Project,
}
}

wire_enum! {
/// Transport kind reported by the configuration; never a command, URL or header value.
pub enum NativeMcpTransport {
    Stdio,
    Http,
    Sse,
    Unknown,
}
}

wire! {
/// Read-only provider-native permissions and MCP servers for one connection.
pub struct ProviderNativePolicy {
    /// Who owns the native policy: the person's readable config, admin/MDM policy, or unknown.
    pub owner: NativePolicyOwner,
    /// Always true: this read model offers no edits.
    pub read_only: bool,
    /// True when admin/MDM policy owns MCP/permission policy (owner admin or unknown).
    pub admin_managed: bool,
    /// True when local admin policy files exist but could not be read or parsed.
    pub locks_unknown: bool,
    /// Plain reason when the native policy is not user-readable or is admin-owned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub read_only_reason: Option<String>,
    /// Display source label of the config read (for example `Codex config.toml`; never a
    /// path, username, URL or token). Absent when admin policy owns the values or the config
    /// could not be located.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub source: Option<String>,
    /// Display label of the admin/MDM policy layer that owns the policy, when admin-managed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub admin_source: Option<String>,
    /// Navigation pointer only: true when Config ownership tracks this user-owned profile
    /// file (Codex `config.toml` / Claude `settings.json`). Config edits model and effort
    /// there, plus (Codex only) `approval_policy`, `sandbox_mode` and MCP servers; saved
    /// commands, arguments, URLs and MCP env/headers are write-only and never shown. Claude
    /// permissions stay read-only. False for admin/unknown/unreadable profiles and project
    /// `.mcp.json`.
    pub config_pointer: bool,
    /// Native permission settings found; absent when admin-owned or not reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub permissions: Option<NativePermissions>,
    /// MCP servers found; absent when admin-owned, unreadable or no project `.mcp.json`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub mcp: Option<NativeMcp>,
    /// Plain notes: scope, admin/MDM limits and the read-only pointer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub notes: Vec<String>,
}
}

wire! {
/// Readable native permission settings. Rule text, commands, paths and env values are never
/// returned; Claude exposes only the default mode and counts.
pub struct NativePermissions {
    /// Human label of the config read (for example `Codex config.toml`; never a path).
    pub source: String,
    /// Codex `approval_policy` effective value when it is a plain string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub approval_policy: Option<String>,
    /// Codex `sandbox_mode` effective value when it is a plain string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub sandbox_mode: Option<String>,
    /// Claude `permissions.defaultMode` when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub default_mode: Option<String>,
    /// Count of Claude `permissions.allow` rules (rule text is never returned).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub allow_count: Option<u32>,
    /// Count of Claude `permissions.deny` rules (rule text is never returned).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub deny_count: Option<u32>,
    /// Count of Claude `permissions.ask` rules (rule text is never returned).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub ask_count: Option<u32>,
    /// Count of Claude `permissions.additionalDirectories` entries (paths are never returned).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub additional_directories_count: Option<u32>,
    /// True when at least one permission setting was found.
    pub configured: bool,
}
}

wire! {
/// MCP servers found in a readable config or project `.mcp.json`. Names, count and transport
/// kind only: commands, args, URLs, env and headers are never returned.
pub struct NativeMcp {
    /// Human label of the config read (`Codex config.toml` or `Project .mcp.json`; never a path).
    pub source: String,
    /// Whether this is the provider's effective config or a project `.mcp.json`.
    pub scope: NativeMcpScope,
    /// Total servers found, including any beyond the returned list cap.
    pub server_count: u32,
    /// Up to 50 servers, ordered by name; names only, never their values.
    pub servers: Vec<NativeMcpServer>,
    /// Servers beyond the returned list cap; 0 when all are listed.
    pub servers_omitted: u32,
}
}

wire! {
/// One MCP server as a name and transport kind only.
pub struct NativeMcpServer {
    /// The server's configured name (bounded, trimmed; never a command/URL/env value).
    pub name: String,
    pub transport: NativeMcpTransport,
}
}
