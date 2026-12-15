//! Provider list, health checks, binary probing, updates, and custom engine contracts.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{AuthState, EngineTier};

wire_enum! {
/// What a provider row says beside its ready, update or sign-in state: what Orbyn has
/// not seen or cannot control. Each is a fact about the provider, never a promise.
pub enum ProviderLabel {
    /// Orbyn can start it, but launch, models or approvals were never seen on a real install.
    NotVerified,
    /// It can act without asking, so Orbyn cannot ask before it acts.
    Unmanaged,
    /// Runs, but the installed version leaves out some of what Orbyn offers.
    LimitedSupport,
    /// The program or app exists but Orbyn cannot start it as an agent.
    CantStart,
    /// Not built. Shown so the gap is visible.
    Planned,
    /// No program was found, or the program found is a different one with the same name.
    NotFound,
    /// The agent said it is not signed in; sign in and try again.
    SignedOut,
    /// The program was found, but the last start failed.
    StartFailed,
}
}

wire_enum! {
/// The list's groups, in the order the Providers page shows them.
pub enum ProviderGroup {
    /// Seen working, or at least signed in or out: what threads can use.
    InUse,
    /// Found on this computer and startable, but not seen working on a real install.
    Found,
    /// The other engines that start over ACP and were only tried with a test agent.
    More,
    /// Found, and not startable as an agent.
    CantStart,
    /// Registered, but its program was not found. It stays so it can be edited or removed.
    NotFound,
    /// Not built.
    Planned,
}
}

wire! {
/// One row of the grouped provider list.
pub struct ProviderEntry {
    /// The engine's id. For a planned or app-only row, the id it will have.
    pub id: String,
    /// The registry's display name.
    pub name: String,
    pub group: ProviderGroup,
    /// The labels that apply, in the order they are drawn.
    pub labels: Vec<ProviderLabel>,
    /// The line under the name, when the labels need words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
    /// True when an engine of this id is registered: it has a switch and, for an instance, Edit.
    pub registered: bool,
    /// True when a detail page exists for it.
    pub openable: bool,
}
}

wire! {
/// The provider list as the router reads it, grouped for the Providers page.
pub struct ProviderList {
    pub providers: Vec<ProviderEntry>,
}
}

wire! {
/// One reachability check: whether anything answered at a host, not whether it is signed in.
pub struct DependencyCheck {
    pub host: String,
    /// False when the check was not made, for example in offline mode.
    pub checked: bool,
    pub reachable: bool,
    /// The HTTP status of the answer; any answer shows the host is reachable.
    pub status: Option<u16>,
    pub latency_ms: Option<u64>,
    pub message: Option<String>,
}
}

wire! {
pub struct ProviderHealth {
    pub engine: String,
    pub name: String,
    /// Its program was found and answered `--version`.
    pub installed: bool,
    pub auth: AuthState,
    /// The program's own problem, from the probe.
    pub problem: Option<String>,
    /// The provider's service, for Claude and Codex; absent for engines with no fixed host.
    pub service: Option<DependencyCheck>,
}
}

wire! {
/// What the app depends on, as reachable from this machine right now.
pub struct DependencyHealth {
    pub checked_at: String,
    pub github: DependencyCheck,
    pub providers: Vec<ProviderHealth>,
}
}

wire! {
pub struct ProbeBinary {
    /// An absolute path to a program.
    pub path: String,
}
}

wire! {
/// What running `--version` on a path showed.
pub struct BinaryProbe {
    /// A file is there and could be started.
    pub exists: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    pub problem: Option<String>,
}
}

wire! {
/// How many conversations an engine keeps on this machine, from its own history folder.
pub struct NativeSessionCount {
    pub engine: String,
    pub count: u64,
    /// The history folder was too large to count to the end, so `count` is a floor.
    pub truncated: bool,
}
}

wire! {
/// One engine's outcome in an update of every engine with a newer version.
pub struct EngineUpdateOutcome {
    pub id: String,
    pub name: String,
    /// The version it reports afterwards, when the update worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}
}

wire! {
/// One step of an engine update while it runs, sent on
/// `GET /api/engines/update-events`. Every `started` is followed by one `finished`.
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EngineUpdateProgress {
    /// The owning installer started this command.
    Started { engine: String, command: String },
    /// A line the installer printed, as it printed it.
    Output { engine: String, line: String },
    /// The update ended: `version` when it worked, `error` when it did not.
    Finished {
        engine: String,
        version: Option<String>,
        error: Option<String>,
    },
}
}

wire! {
/// A named setup of an engine, which threads pick like any engine. Non-secret launch
/// config lives here; secret environment values live only in the OS keychain.
pub struct ProviderInstance {
    pub id: String,
    /// The engine this runs: a built-in, custom or detected one, not an instance.
    pub driver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accent: Option<String>,
    /// A turned-off instance is not listed and refuses new runs.
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// Runs this program instead of the driver's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub program: Option<String>,
    /// Added after the driver's own arguments. ACP, terminal and AG-UI engines only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub args: Vec<String>,
    /// Claude only: compact after this many tokens, 100000 to 1000000. Empty means
    /// Claude's own default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub auto_compact_window: Option<String>,
    /// Non-secret per-instance environment variables. Dangerous system/loader keys and
    /// secret-like key names are rejected at validation time.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, String>>")]
    pub environment: BTreeMap<String, String>,
    /// Optional per-project instance enablement allowlist; empty means enabled for all projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub projects: Vec<String>,
    /// Optional external server URL (e.g. OpenCode external server; `http://` or `https://`, no userinfo).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub server_url: Option<String>,
    /// Optional provider auth method selector (e.g. `oauth`, `enterprise`, `api_key`, `vertex`, `browser`, `device_code`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub auth_method: Option<String>,
    /// Optional GCP project ID (e.g. Antigravity Enterprise / Vertex).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gcp_project: Option<String>,
    /// Optional GCP location/region.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gcp_location: Option<String>,
    /// Optional extra launch arguments (same bounds and validation as `args`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub launch_args: Vec<String>,
    /// Claude only: custom configuration directory (`CLAUDE_CONFIG_DIR`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub config_dir: Option<String>,
    /// Claude only: custom Anthropic-compatible API base URL (`ANTHROPIC_BASE_URL`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub base_url: Option<String>,
}
}

impl Default for ProviderInstance {
    fn default() -> Self {
        Self {
            id: String::new(),
            driver: String::new(),
            name: None,
            accent: None,
            enabled: enabled_by_default(),
            program: None,
            args: Vec::new(),
            auto_compact_window: None,
            environment: BTreeMap::new(),
            projects: Vec::new(),
            server_url: None,
            auth_method: None,
            gcp_project: None,
            gcp_location: None,
            launch_args: Vec::new(),
            config_dir: None,
            base_url: None,
        }
    }
}

fn enabled_by_default() -> bool {
    true
}

wire! {
pub struct CustomEngine {
    pub id: String,
    pub name: String,
    pub tier: EngineTier,
    /// ACP or terminal launch command; AG-UI endpoint URL for `agui`.
    pub target: String,
    pub args: Vec<String>,
}
}

wire_enum! {
pub enum CodexAuthMethod {
    Chatgpt,
    DeviceCode,
    ApiKey,
}
}

wire_enum! {
pub enum CodexAuthPhase {
    Idle,
    Starting,
    Waiting,
    Verifying,
    Succeeded,
    Failed,
    Cancelled,
}
}

wire! {
pub struct CodexAuthStartRequest {
    pub method: CodexAuthMethod,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub api_key: Option<String>,
}
}

wire! {
pub struct CodexManagedRuntimeStatus {
    pub source: String,
    pub installed_version: Option<String>,
    pub available_version: Option<String>,
    pub executable_path: Option<String>,
    pub phase: String,
    pub message: Option<String>,
}
}

wire! {
pub struct CodexAuthStatus {
    pub engine: String,
    pub flow_id: Option<String>,
    pub phase: CodexAuthPhase,
    pub method: Option<CodexAuthMethod>,
    pub auth_url: Option<String>,
    pub user_code: Option<String>,
    pub account: Option<String>,
    pub plan: Option<String>,
    pub message: Option<String>,
    pub shadow_home: bool,
    pub managed: CodexManagedRuntimeStatus,
}
}

wire! {
pub struct CodexMcpOauthRequest {
    pub server: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cwd: Option<String>,
}
}

wire! {
pub struct CodexMcpOauthResponse {
    pub server: String,
    pub already_connected: bool,
    pub authorization_url: Option<String>,
    pub flow_id: Option<String>,
    pub status: String,
}
}
