//! Config ownership for a provider's own profile file: effective sources and overrides,
//! preview, atomic comment-preserving edit, conflict detection and reset. Unsupported
//! providers report reopening their native configuration rather than editing it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// When a change takes effect for the engine.
pub enum AppliesTiming {
    /// The next action or turn.
    Now,
    /// The next turn or new thread; a running turn is unchanged.
    NextTurn,
    /// The next engine process; an active session keeps its values.
    Restart,
}
}

wire_enum! {
/// Where one effective config value came from, highest precedence first.
pub enum ConfigValueSource {
    /// A managed policy file enforces the value; editing the user profile cannot override it.
    ManagedPolicy,
    /// Orbyn's own default for this connection; never written into the provider's file.
    OrbynDefault,
    /// A value in the provider's own profile file, under its active named profile.
    HarnessProfileNamed,
    /// A value in the provider's own profile file, at its base level.
    HarnessProfile,
    /// No layer set it; the provider's own default applies.
    ProviderDefault,
}
}

wire! {
/// One provider key Orbyn can edit in a supported harness profile. Every other key and
/// table in the file is preserved untouched and never returned by a read.
pub struct ConfigManagedKey {
    /// The provider's own key name, such as `model` or `model_reasoning_effort`.
    pub key: String,
    pub label: String,
    /// The allowed values for a closed key; empty means a free string.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub allowed: Vec<String>,
    /// False when a managed policy locks the key, so an edit cannot take effect.
    pub editable: bool,
}
}

wire! {
/// A lower-precedence value that an effective value or a profile shadows.
pub struct ConfigShadow {
    pub value: String,
    pub source: ConfigValueSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_detail: Option<String>,
}
}

wire! {
/// One managed key's effective value and each layer behind it. `effective` is Orbyn's
/// default, else the profile after its active profile, else the managed policy, else absent.
pub struct ConfigValue {
    pub key: String,
    /// What applies for this connection now; absent means the provider's own default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effective: Option<String>,
    pub effective_source: ConfigValueSource,
    /// Orbyn-only default for this connection; never written into the provider file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub orbyn_default: Option<String>,
    /// The profile-file value after its active named profile is applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile: Option<String>,
    /// The profile-file base value before a named profile overrides it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile_base: Option<String>,
    /// The managed-policy value that wins over every file and Orbyn default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub locked_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub locked_by: Option<String>,
    /// Lower-precedence values this effective value shadows, so overrides stay visible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ConfigShadow>>")]
    pub overridden: Vec<ConfigShadow>,
}
}

wire! {
/// Why Orbyn will not edit a provider's configuration, and whether the provider has a
/// native configuration the person can reopen instead.
pub struct ConfigUnsupported {
    /// Plain-language reason. Never a path or a secret.
    pub reason: String,
    /// True when the provider keeps its own native configuration to edit outside Orbyn.
    pub reopen_native: bool,
    /// Where to reopen it, when Orbyn can name it without guessing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reopen_hint: Option<String>,
}
}

wire! {
/// One provider's effective configuration ownership. Read-only; unknown fields and values
/// are preserved by writes but never echoed, so a secret in the profile cannot leak here.
pub struct ProviderConfigView {
    /// The engine or connection id this view belongs to.
    pub engine: String,
    /// The provider instance this view belongs to, absent for the base engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<String>,
    /// True when Orbyn can edit this provider's profile file.
    pub supported: bool,
    /// `toml` or `json` for a supported profile; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub format: Option<String>,
    /// The profile file Orbyn reads and edits; absent when unsupported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub path: Option<String>,
    /// Whether the profile file currently exists.
    pub exists: bool,
    /// Hash token of the profile bytes read. Send it back with a write so a changed file
    /// is refused instead of overwritten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub generation: Option<String>,
    /// The profile's active named profile (`[profiles.<name>]` for Codex), when it selects one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub active_profile: Option<String>,
    /// Keys Orbyn may edit in this provider's file.
    pub managed_keys: Vec<ConfigManagedKey>,
    /// Effective values of the managed keys with their sources and shadows.
    pub values: Vec<ConfigValue>,
    /// Count of other keys or tables in the file that Orbyn preserves untouched.
    pub preserved_fields: usize,
    /// Why editing is unavailable, or how to reopen the native configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unsupported: Option<ConfigUnsupported>,
    /// True when a policy file exists but could not be read, so locks are unknown and
    /// writes are refused rather than risk overriding a lock.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub locks_unknown: bool,
    /// True when this profile file is the shared Codex config used by every Codex
    /// connection without its own isolated home. False for an isolated Codex instance and
    /// for non-Codex providers.
    pub shared: bool,
    /// Plain warning when editing this shared config can affect other connections, or when
    /// an instance could not be isolated and edits are refused to protect the shared file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub shared_warning: Option<String>,
    /// True when Orbyn will not edit any managed key in this profile at all (admin
    /// requirements unreadable/unknown, shared fallback, or another whole-file block).
    pub read_only: bool,
    /// Plain reason when `read_only`; absent when edits are available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub read_only_reason: Option<String>,
    /// When an edit to the profile takes effect for the engine.
    pub applies: AppliesTiming,
    /// Plain notes: the file format, the lock source or a preserved detail.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub notes: Vec<String>,
    /// Metadata of the profile version Orbyn replaced on its last successful write or
    /// reset, while that version is still kept and restorable. Bytes are never returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub previous: Option<ConfigPreviousVersion>,
    /// Codex MCP server names and transport only, when this profile is a readable Codex
    /// profile. Absent for Claude, unsupported and unreadable profiles. Saved `command`,
    /// `args`, `url`, `env`, headers and tokens are never returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub mcp: Option<ConfigMcpView>,
}
}

wire! {
/// Metadata of the profile version Orbyn replaced on its last successful write or reset.
/// The prior bytes stay in Orbyn's private data folder and are never returned by a read.
pub struct ConfigPreviousVersion {
    /// The generation of the file Orbyn wrote from this prior version (the current file
    /// generation a restore must present).
    pub generation: String,
    /// When that prior version was replaced, as an RFC 3339 UTC time.
    pub written_at: String,
    /// Content hash of the prior profile bytes.
    pub sha256: String,
}
}

wire! {
/// One managed key edit. A null `value` removes the key from the profile, returning that key
/// to the provider's default or the Orbyn-only default.
pub struct ConfigEdit {
    pub key: String,
    pub value: Option<String>,
}
}

wire! {
/// A set of managed-key edits to preview. No file is written.
pub struct ProviderConfigPreviewRequest {
    #[serde(default)]
    pub edits: Vec<ConfigEdit>,
    /// Write-only Codex MCP server operations (add/update/rename/remove); never echoed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ConfigMcpEdit>>")]
    pub mcp_edits: Vec<ConfigMcpEdit>,
    /// Preview removing every managed key from the profile instead of applying `edits`.
    #[serde(default)]
    pub reset: bool,
}
}

wire! {
/// A managed key's before and after values in a preview or a write.
pub struct ConfigChange {
    pub key: String,
    /// The profile-file value before the change; absent when the key was not set.
    pub before: Option<String>,
    /// The profile-file value after the change; absent when the key is removed.
    pub after: Option<String>,
    /// The effective value before the change; absent when the provider default applied.
    pub effective_before: Option<String>,
    /// The effective value after the change; absent when the provider default applies.
    pub effective_after: Option<String>,
}
}

wire! {
/// A validated preview of an edit against the current profile. Nothing was written.
pub struct ProviderConfigPreview {
    /// The view the preview was computed against; its `generation` is what a write must send.
    pub config: ProviderConfigView,
    pub changes: Vec<ConfigChange>,
    /// True when applying the edit would change nothing.
    pub unchanged: bool,
    /// True when a format-preserving edit keeps every comment in the file.
    pub preserves_comments: bool,
    /// True when every key and table Orbyn does not manage stays untouched.
    pub preserves_unknown_fields: bool,
    /// MCP changes in names/transports only; never command, args, URL, env or headers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ConfigMcpChange>>")]
    pub mcp_changes: Vec<ConfigMcpChange>,
}
}

wire! {
/// Write managed-key edits to a supported profile. Fails with `config_conflict` when the file
/// changed since `expected_generation`, and writes nothing.
pub struct ProviderConfigWriteRequest {
    #[serde(default)]
    pub edits: Vec<ConfigEdit>,
    /// Write-only Codex MCP server operations; sent only to write, never read back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ConfigMcpEdit>>")]
    pub mcp_edits: Vec<ConfigMcpEdit>,
    /// The `generation` from the view or preview this edit was prepared against.
    pub expected_generation: String,
}
}

wire! {
/// Remove every managed key from a supported profile, returning it to Orbyn-only or provider
/// defaults. Other keys, tables and comments stay untouched.
pub struct ProviderConfigResetRequest {
    pub expected_generation: String,
}
}

wire! {
/// Restore the profile version Orbyn replaced on its last write or reset. Requires the
/// current generation; a changed file is `config_conflict` and nothing is written.
pub struct ProviderConfigRestoreRequest {
    pub expected_generation: String,
}
}

wire! {
/// The result of a committed write or reset.
pub struct ProviderConfigApplyResult {
    pub config: ProviderConfigView,
    pub changes: Vec<ConfigChange>,
    /// True when nothing differed, so no file was written.
    pub unchanged: bool,
    /// The generation the file had before this write, for a prior-version line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub prior_generation: Option<String>,
    /// MCP changes applied in names/transports only; never command, args, URL, env or headers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ConfigMcpChange>>")]
    pub mcp_changes: Vec<ConfigMcpChange>,
}
}

wire! {
/// Account-level Orbyn-only default selection for one connection, keyed by connection id
/// (engine id or provider instance id). Never written into the provider's profile file.
pub struct ProviderAccountDefaults {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, crate::SelectionRecord>>")]
    pub connections: BTreeMap<String, crate::SelectionRecord>,
}
}

wire! {
/// Project role default selections, keyed by role slug. Each is a versioned selection record.
pub struct ProviderRoleDefaults {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, crate::SelectionRecord>>")]
    pub roles: BTreeMap<String, crate::SelectionRecord>,
}
}

wire_enum! {
/// Transport of a Codex MCP server. Reads report `unknown` for an unsupported existing shape;
/// edits accept only `stdio` or `http`.
#[derive(Default)]
pub enum ConfigMcpTransport {
    #[default]
    Stdio,
    Http,
    Unknown,
}
}

wire! {
/// One MCP server as a name and transport kind only; never its command, args, URL or env.
pub struct ConfigMcpServer {
    /// The server table key as stored (bounded; user data).
    pub name: String,
    pub transport: ConfigMcpTransport,
}
}

wire! {
/// Read-only Codex MCP server list for the Config ownership view. Values are never returned.
pub struct ConfigMcpView {
    /// Every server found, sorted by name; an unsupported entry reads transport `unknown`.
    pub servers: Vec<ConfigMcpServer>,
    /// Total servers found.
    pub server_count: u32,
    /// True when MCP edits are allowed here (user-owned, not structured, not admin-locked,
    /// not a read-only fallback).
    pub editable: bool,
    /// The admin/MDM layer that owns MCP policy when admin-locked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub locked_by: Option<String>,
    /// True when `mcp_servers` or a server entry has a shape Orbyn cannot edit safely
    /// (non-table, or both/neither command and URL). Such content is preserved untouched.
    pub structured: bool,
}
}

wire_enum! {
/// What one MCP write operation does.
#[derive(Default)]
pub enum ConfigMcpAction {
    #[default]
    Add,
    Update,
    Remove,
}
}

wire! {
/// One write-only MCP server edit. `command`, `args` and `url` are write-only: they are
/// never echoed in a view, preview, result, error or log. `env`, headers and any other
/// server fields are preserved untouched and cannot be edited here.
#[serde(deny_unknown_fields)]
pub struct ConfigMcpEdit {
    pub action: ConfigMcpAction,
    /// Add: the new name. Update/remove: the existing server name.
    pub name: String,
    /// Update only: the new name for a rename; absent keeps `name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub rename_to: Option<String>,
    /// Add: required `stdio` or `http`. Update: absent keeps the current transport; a change
    /// requires the new transport's connection fields. Remove: forbidden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub transport: Option<ConfigMcpTransport>,
    /// Write-only stdio command: required on add; absent on update keeps the stored command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub command: Option<String>,
    /// Write-only stdio args: absent on update keeps the stored args; `[]` clears them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub args: Option<Vec<String>>,
    /// Write-only http URL: required on add; absent on update keeps the stored URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub url: Option<String>,
}
}

wire! {
/// One previewed/applied MCP change. Names, transports and whether write-only connection
/// fields were supplied only; command, args, URL, env and headers are never included.
pub struct ConfigMcpChange {
    pub action: ConfigMcpAction,
    /// Add: the new server name. Update/remove: the current server name.
    pub name: String,
    /// Update only: the new name when the server is renamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub rename_to: Option<String>,
    /// Resulting transport for add/update; absent for remove.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub transport: Option<ConfigMcpTransport>,
    /// Existing transport for update/remove; absent for add.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub transport_before: Option<ConfigMcpTransport>,
    /// True when write-only command/args/url were supplied on add/update; never their values.
    pub connection_changed: bool,
}
}
