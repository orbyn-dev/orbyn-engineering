//! Engines: models, capabilities, health, compatibility, updates and provider instances.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

use crate::PermissionMode;

fn every_permission_mode() -> Vec<PermissionMode> {
    PermissionMode::ALL.to_vec()
}

wire! {
/// One value of a model option, such as `high` for effort.
pub struct ModelOptionValue {
    pub id: String,
    pub label: String,
    pub default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub description: Option<String>,
}
}

wire! {
/// A choice a model offers per turn.
pub struct ModelOption {
    /// `effort`, `service_tier`, `fast_mode` (`on` or `off`), `mode` for an ACP
    /// agent's session mode, or `config:<id>` for one of its config options.
    pub id: String,
    pub label: String,
    pub values: Vec<ModelOptionValue>,
}
}

wire! {
pub struct ModelInfo {
    /// What `--model`, `model` and `session/set_model` take.
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    pub is_default: bool,
    /// Added in settings rather than reported by the engine.
    pub custom: bool,
    pub options: Vec<ModelOption>,
    /// What a turn can carry, such as `text` and `image`. Empty is unknown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub input_modalities: Vec<String>,
    /// Context window in tokens when the provider reports a per-model limit; absent is
    /// unknown and is never guessed from another model or from runtime usage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub context_window: Option<u64>,
    /// Whether the provider reports that this model supports tools. Absent means not
    /// reported, not a no.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub supports_tools: Option<bool>,
    /// The model the engine suggests moving to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub upgrade: Option<String>,
}
}

wire! {
/// A subagent the engine offers, reached by mentioning it.
pub struct EngineAgent {
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
}
}

wire! {
/// What was last chosen on an engine, carried to its new threads.
#[derive(Default)]
pub struct ModelSelection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, String>>")]
    pub options: BTreeMap<String, String>,
}
}

wire! {
pub struct EngineModels {
    pub engine: String,
    /// `engine`, `documented` (a fixed list from the vendor's docs) or `none`.
    pub source: String,
    pub models: Vec<ModelInfo>,
    /// Saved per-account favourite model IDs for this engine or connection, in saved order.
    /// Always present; empty means none. May hold custom or not-currently-listed IDs,
    /// which are kept rather than silently dropped.
    #[serde(default)]
    pub favorites: Vec<String>,
    /// Why the engine could not be asked. Custom models still appear.
    pub error: Option<String>,
    pub checked_at: String,
    /// The list is a stand-in for an answer the engine did not give, so choices
    /// are not checked against it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub fallback: bool,
    /// Choices that apply to every model, such as an ACP agent's session modes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ModelOption>>")]
    pub options: Vec<ModelOption>,
    /// Subagents the engine offers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<EngineAgent>>")]
    pub agents: Vec<EngineAgent>,
    /// Output styles the engine offers. Listed only; Orbyn does not set one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub output_styles: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub output_style: Option<String>,
    /// What was last chosen on this engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub remembered: Option<ModelSelection>,
}
}

wire! {
/// One account's (engine or connection) saved favourite model IDs.
pub struct ModelFavorites {
    pub engine: String,
    /// Ordered favourite IDs; empty means none. Custom and not-currently-listed IDs are kept.
    pub favorites: Vec<String>,
}
}

wire! {
/// Replace one account's ordered favourite model IDs. An empty list clears them.
#[serde(deny_unknown_fields)]
pub struct ModelFavoritesRequest {
    pub favorites: Vec<String>,
}
}

wire_enum! {
pub enum EngineTier {
    Native,
    Acp,
    Agui,
    Terminal,
}
}

wire_enum! {
pub enum SkillDelivery {
    NativePlugin,
    NativeSkillRoot,
    McpSkillServer,
    PromptBootstrap,
}
}

wire! {
pub struct EngineCapabilities {
    pub streaming: bool,
    pub approvals: bool,
    pub resume: bool,
    pub mcp: bool,
    pub sandbox: bool,
    /// False means Orbyn cannot gate this engine's actions.
    pub managed: bool,
    pub skill_delivery: Vec<SkillDelivery>,
    /// The engine can pause and resume a goal, not only set and clear it.
    #[serde(default)]
    pub goal_control: bool,
    /// A denied action can carry your words back to the engine.
    #[serde(default)]
    pub decline_feedback: bool,
    /// The modes this engine offers. A thread's saved mode outside them runs
    /// Supervised and is shown that way.
    #[serde(default = "every_permission_mode")]
    pub permission_modes: Vec<PermissionMode>,
    /// Reports background or child tasks alongside the turn.
    #[serde(default)]
    pub background_tasks: bool,
    /// Can stop an individual background task or workflow without cancelling the turn.
    #[serde(default)]
    pub stop_task: bool,
    /// Accepts mid-turn steering messages while a run is active.
    #[serde(default)]
    pub steer: bool,
    /// Supports native session fork.
    #[serde(default)]
    pub fork: bool,
    /// Supports native session revert / rollback.
    #[serde(default)]
    pub revert: bool,
}
}

impl Default for EngineCapabilities {
    fn default() -> Self {
        Self {
            streaming: false,
            approvals: false,
            resume: false,
            mcp: false,
            sandbox: false,
            managed: false,
            skill_delivery: Vec::new(),
            goal_control: false,
            decline_feedback: false,
            permission_modes: every_permission_mode(),
            background_tasks: false,
            stop_task: false,
            steer: false,
            fork: false,
            revert: false,
        }
    }
}

wire_enum! {
/// Which Crew roles an engine may take.
pub enum EngineCrewRole {
    /// Any role.
    Any,
    /// May review, never writes: its writing work is not confined yet.
    ReviewerOnly,
}
}

#[allow(clippy::derivable_impls)] // the enum's derives come from `wire_enum!`
impl Default for EngineCrewRole {
    fn default() -> Self {
        Self::Any
    }
}

wire! {
/// Whether a project has acknowledged an engine's one-time notice (docs/cursor-thread-contract.md). A flag and a date, never a secret.
pub struct EngineNotice {
    pub engine: String,
    pub project_id: String,
    pub acknowledged: bool,
    pub acknowledged_at: Option<String>,
}
}

wire_enum! {
pub enum AuthState {
    LoggedIn,
    LoggedOut,
    Unknown,
    NotApplicable,
}
}

wire_enum! {
/// Why an engine's last start did not get going.
pub enum EngineStartIssueKind {
    /// The agent asked for a sign-in before it would serve the session.
    SignedOut,
    /// The program was found, but starting it failed in any other way.
    Failed,
}
}

wire! {
/// The last reason an engine did not start, in Orbyn's own words. Never the agent's
/// output: the core writes the sentence, so it is safe to show anywhere.
pub struct EngineStartIssue {
    pub kind: EngineStartIssueKind,
    pub message: String,
    /// When Orbyn recorded it, as an RFC 3339 UTC time.
    pub at: String,
}
}

wire_enum! {
pub enum InstallerKind {
    Npm,
    Pnpm,
    Bun,
    Yarn,
    Volta,
    VitePlus,
    Homebrew,
    Winget,
    SelfManaged,
    Unknown,
}
}

wire_enum! {
pub enum VersionSupport {
    Tested,
    Untested,
    BelowMinimum,
    Unknown,
}
}

wire_enum! {
/// How badly the installed version is outside what the signed manifest supports.
pub enum CompatibilityStatus {
    /// A version the manifest names as known-incompatible.
    Broken,
    /// Below the manifest's minimum version.
    Unsupported,
    /// A version the manifest names as partly compatible.
    Graceful,
}
}

wire! {
/// A report sent through the engine's own feedback route. Orbyn collects no
/// credential and adds no conversation of its own.
pub struct EngineFeedbackRequest {
    /// What the person wrote, when they wrote something.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    /// Attach the engine's logs, which can contain prompts and file paths.
    #[serde(default)]
    pub include_logs: bool,
    /// The engine's own thread, when the report is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub thread_id: Option<String>,
}
}

wire! {
/// What the engine answered once it accepted a report.
pub struct EngineFeedbackReceipt {
    pub thread_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub prompt_hash: Option<String>,
}
}

wire! {
/// The signed manifest's warning about the installed version, and the version it
/// recommends instead. Only a signed manifest can produce one.
pub struct EngineCompatibility {
    pub status: CompatibilityStatus,
    pub message: String,
    /// The recommended version, when the manifest names one and it is not installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub recommended_version: Option<String>,
    /// The installer command that installs that exact version, present only when
    /// the installer that owns this binary can install one version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub recommended_command: Option<String>,
}
}

wire! {
pub struct EngineStatus {
    pub id: String,
    pub name: String,
    pub tier: EngineTier,
    pub capabilities: EngineCapabilities,
    pub installed: bool,
    pub path: Option<String>,
    pub version: Option<String>,
    pub auth: AuthState,
    pub installer: InstallerKind,
    pub latest: Option<String>,
    pub support: VersionSupport,
    /// The signed manifest's warning about this version, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub compatibility: Option<EngineCompatibility>,
    /// Present only when the owning installer can update this binary.
    pub update_command: Option<String>,
    pub manual_hint: Option<String>,
    pub sign_in_command: Option<String>,
    pub updating: bool,
    pub problem: Option<String>,
    /// Credential variables this engine would inherit, by name only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub inherited_credentials: Vec<String>,
    /// The origin of an inherited endpoint override, with no path or user info.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub endpoint_origin: Option<String>,
    /// The engine this one is a named setup of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub instance_of: Option<String>,
    /// A color for telling instances apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accent: Option<String>,
    /// The signed-in account, such as an email, when the CLI's own status reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account: Option<String>,
    /// The last start's failure, when one has been seen and nothing has started cleanly since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub start_issue: Option<EngineStartIssue>,
    /// Which Crew roles this engine may take. `reviewer_only` engines never write.
    #[serde(default)]
    #[ts(optional, as = "Option<EngineCrewRole>")]
    pub crew_role: EngineCrewRole,
    /// Why, in plain words, when `crew_role` is `reviewer_only`.
    #[serde(default)]
    #[ts(optional)]
    pub crew_role_reason: Option<String>,
}
}

mod behavior;
mod capabilities;
mod config_ownership;
mod connections;
mod executable;
mod native_policy;
mod providers;
mod readiness;

pub use behavior::*;
pub use capabilities::*;
pub use config_ownership::*;
pub use connections::*;
pub use executable::*;
pub use native_policy::*;
pub use providers::*;
pub use readiness::*;
