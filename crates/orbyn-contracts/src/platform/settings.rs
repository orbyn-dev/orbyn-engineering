//! Server settings, preferences, keybindings and scoped preference edits.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::serde_helpers::default_true;
use crate::{ProjectScopeCatalog, ProjectScopesQuery, ProjectScript, UpdateTrack};

wire_enum! {
pub enum AutoSettleChoice {
    Inherit,
    Enabled,
    Disabled,
}
}

wire! {
pub struct AutoSettleSettings {
    /// Idle days before settling; `None` turns the idle rule off.
    #[serde(default = "default_auto_settle_after_days")]
    pub after_days: Option<u32>,
    #[serde(default = "default_true")]
    pub on_merge: bool,
    #[serde(default)]
    pub keep_pull_requests: bool,
}
}

impl Default for AutoSettleSettings {
    fn default() -> Self {
        Self {
            after_days: default_auto_settle_after_days(),
            on_merge: true,
            keep_pull_requests: false,
        }
    }
}

fn default_auto_settle_after_days() -> Option<u32> {
    Some(3)
}

wire! {
pub struct SnoozePreset {
    pub label: String,
    /// Minutes from now, up to 30 days.
    pub minutes: u32,
}
}

wire! {
/// Service-wide settings. Fields only ever get added, with defaults.
pub struct ServerSettings {
    #[serde(default)]
    pub auto_settle: AutoSettleSettings,
    #[serde(default)]
    pub snooze_presets: Vec<SnoozePreset>,
    #[serde(default)]
    pub title_instructions: Option<String>,
    /// `false` turns background update checks off. Absent means on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub background_update_checks: Option<bool>,
    /// Per-model rates. A model with no rate has an unknown cost.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ModelPrice>>")]
    pub model_prices: Vec<ModelPrice>,
    /// Counts one model as another when pricing and grouping.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ModelAlias>>")]
    pub model_aliases: Vec<ModelAlias>,
    /// Preferred update track (`stable`, `beta`, `nightly`). Absent means `stable`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub update_track: Option<UpdateTrack>,
}
}

wire! {
/// Effective preference value, built-in default and winning source (`default`,
/// `file`, `global` or `project`). The optional project_file is the actual
/// read-only file layer; project_scoped says whether project overrides are allowed.
pub struct PreferenceView {
    pub key: String,
    pub value: Value,
    pub default: Value,
    pub source: String,
    pub project_scoped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project_file: Option<PreferenceFileValue>,
}
}

wire! {
pub struct PreferenceFileValue {
    pub path: String,
    pub value: Value,
}
}

wire! {
/// `null` for a key goes back to what it would inherit.
pub struct SetPreferences {
    pub values: std::collections::BTreeMap<String, Value>,
}
}

wire! {
pub struct KeybindingRule {
    pub key: String,
    pub command: String,
    #[serde(default)]
    pub when: Option<String>,
    /// In the file, turns off a default with this key and command.
    #[serde(default)]
    pub remove: bool,
}
}

wire! {
pub struct KeybindingViewRule {
    pub key: String,
    pub command: String,
    #[serde(default)]
    pub when: Option<String>,
    /// Always false in the view (a removed default is not listed); kept so a view rule still reads as a `KeybindingRule`.
    #[serde(default)]
    pub remove: bool,
    /// The rule comes from the person's own file, not the built-in list. Always set in the view.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub custom: Option<bool>,
    /// The built-in keys of this command in this context; empty when it has no built-in rule. Always set in the view.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub default_keys: Option<Vec<String>>,
}
}

wire! {
/// The body of the reset route.
pub struct KeybindingReset {
    pub command: String,
    #[serde(default)]
    pub when: Option<String>,
}
}

wire! {
pub struct KeybindingConflict {
    pub key: String,
    pub when: Option<String>,
    pub commands: Vec<String>,
}
}

wire! {
pub struct KeybindingsView {
    /// The file, which the person may also edit by hand.
    pub path: String,
    pub rules: Vec<KeybindingViewRule>,
    /// What could not be read. The rest of the file still applies.
    pub issues: Vec<String>,
    pub conflicts: Vec<KeybindingConflict>,
}
}

wire! {
/// `default_theme` and when it was last set, in Unix milliseconds. A viewer applies
/// it when `set_at` is newer than the one it last applied, then keeps its own choice.
pub struct EnvironmentTheme {
    pub name: String,
    #[ts(type = "number")]
    pub set_at: i64,
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct ScopedPreferencesQuery {
    pub scope: ProjectScopesQuery,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub keys: Vec<String>,
}
}

wire! {
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PreferenceEdit {
    Set { value: serde_json::Value },
    Inherit {},
    ResetOverrides { project_ids: Vec<String> },
    AddProjectScript { script: ProjectScript },
    UpdateProjectScript { name: String, script: ProjectScript },
    RemoveProjectScript { name: String },
    SetDisabledEngine { engine: String, disabled: bool },
}
}

wire! {
#[serde(deny_unknown_fields)]
pub struct ScopedPreferencesChange {
    pub scope: ProjectScopesQuery,
    pub membership_version: String,
    pub if_match: std::collections::BTreeMap<String, String>,
    pub edits: std::collections::BTreeMap<String, PreferenceEdit>,
}
}

wire! {
pub struct ScopedPreferenceMember {
    pub project_id: Option<String>,
    pub name: Option<String>,
    pub view: PreferenceView,
}
}

wire! {
pub struct ScopedPreferenceOverride {
    pub project_id: String,
    pub name: String,
    pub value: serde_json::Value,
}
}

wire! {
pub struct ScopedPreferenceRow {
    pub key: String,
    pub value: serde_json::Value,
    pub mixed: bool,
    pub default: serde_json::Value,
    pub project_scoped: bool,
    pub revision: String,
    pub environment: PreferenceView,
    pub members: Vec<ScopedPreferenceMember>,
    pub overrides: Vec<ScopedPreferenceOverride>,
}
}

wire! {
pub struct ScopedPreferencesResult {
    pub catalog: ProjectScopeCatalog,
    pub rows: Vec<ScopedPreferenceRow>,
}
}

wire! {
/// US dollars per million tokens.
#[derive(Default)]
pub struct ModelPrice {
    pub model: String,
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    /// The service tier these rates apply to, as the engine names it: `fast`,
    /// `priority`, `batch`, `flex` or `other`. Absent means the standard tier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tier: Option<String>,
    /// Currency of these rates (ISO 4217), such as `USD` or `EUR`. Absent means `USD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub currency: Option<String>,
    /// First UTC day (`YYYY-MM-DD`) these rates apply to. Absent applies to every day.
    /// When several rates match a model and tier, the latest effective date on or before
    /// the request day applies, so a changed price sheet keeps older days priced at the
    /// rate that was in force.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effective_from: Option<String>,
    /// Effective input tokens (uncached input + cache reads + cache writes) in one request
    /// above which the long-context rates below apply to that request. Absent disables the
    /// long-context rule. Aggregated history cannot know one request's input, so it is
    /// priced at the standard rates and labelled as such.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub long_context_threshold: Option<u64>,
    /// Long-context rate per million tokens; a missing field falls back to the standard
    /// rate above for that token type. Only used when `long_context_threshold` is set and
    /// the request exceeds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub long_context_input: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub long_context_output: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub long_context_cache_read: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub long_context_cache_write: Option<f64>,
}
}

wire! {
pub struct ModelAlias {
    pub model: String,
    pub counts_as: String,
}
}

wire_enum! {
/// What the person is told about an engine's API key, kept in the OS keychain. Never the key, its length or its last characters.
pub enum EngineCredentialsState {
    /// The opt-in is off for this engine.
    Off,
    /// No usable keychain on this computer.
    Unavailable,
    /// The keychain refused for now (locked, denied).
    Blocked,
    /// Opted in and no key is saved.
    NotSaved,
    /// A key is saved in the keychain.
    Saved,
}
}

wire! {
/// `GET /api/settings/engine-credentials/{engine}`: booleans and the engine id only, never key text.
pub struct EngineCredentialsStatus {
    pub engine: String,
    pub opted_in: bool,
    /// A key is saved and the opt-in is on.
    pub present: bool,
    pub state: EngineCredentialsState,
}
}

wire! {
/// `DELETE /api/settings/engine-credentials/{engine}/key`: the status after the removal and how many of the
/// engine's running threads were stopped with it.
pub struct EngineCredentialsRevoked {
    #[serde(flatten)]
    #[ts(flatten)]
    pub status: EngineCredentialsStatus,
    pub stopped: u32,
}
}

wire! {
/// `PUT /api/settings/engine-credentials/{engine}`.
pub struct EngineCredentialsOptIn {
    pub opted_in: bool,
}
}

/// `PUT /api/settings/engine-credentials/{engine}/key`: the key, in the body only. `Debug` prints nothing
/// of it, so no log or panic message can carry it.
#[derive(Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export, export_to = "../../../web/src/generated/")]
pub struct EngineCredentialKeyInput {
    pub key: String,
}

impl std::fmt::Debug for EngineCredentialKeyInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineCredentialKeyInput")
            .finish_non_exhaustive()
    }
}

wire! {
/// `POST /api/settings/reset-app`: requires `confirm == "RESET"` to erase local app data.
pub struct ResetAppRequest {
    pub confirm: String,
}
}

wire! {
/// `POST /api/settings/reset-app` outcome.
pub struct ResetAppResult {
    pub reset: bool,
    pub preserved_repos: bool,
}
}

wire! {
/// `GET /api/settings/cursor-auth`: Option B per-instance browser sign-in status. Never returns API keys or tokens.
pub struct CursorAuthStatus {
    /// `"logged_in"`, `"logged_out"`, `"api_key"`, or `"pending"`.
    pub status: String,
    /// `"browser"`, `"env"`, or `"none"`.
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub backend_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub api_key_expires_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub login_url: Option<String>,
}
}

wire! {
/// `POST /api/settings/cursor-auth/login`: starts a per-instance browser sign-in flow.
#[derive(Default)]
pub struct CursorAuthLoginRequest {
    #[serde(default)]
    #[ts(optional)]
    pub instance_id: Option<String>,
    #[serde(default)]
    #[ts(optional)]
    pub open_browser: Option<bool>,
}
}

wire! {
/// `POST /api/settings/cursor-auth/login`: returns the browser login URL or immediate login result.
pub struct CursorAuthLoginStart {
    /// `"pending"` while waiting for browser confirmation, or `"logged_in"`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub login_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub email: Option<String>,
}
}

wire! {
/// `POST /api/settings/cursor-auth/logout`: stops running Cursor threads for the instance and clears saved credentials.
pub struct CursorAuthLogoutResponse {
    pub status: String,
    pub cleared: bool,
    pub stopped: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub instance_id: Option<String>,
}
}

wire! {
/// `POST /api/settings/cursor-auth/cancel`: cancels an in-progress browser sign-in flow.
pub struct CursorAuthCancelResponse {
    pub cancelled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub instance_id: Option<String>,
}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_server_settings_json_deserializes_with_defaults_without_wiping_preserved_fields() {
        let empty: ServerSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.auto_settle, AutoSettleSettings::default());
        assert_eq!(empty.auto_settle.after_days, Some(3));
        assert!(empty.auto_settle.on_merge);
        assert!(!empty.auto_settle.keep_pull_requests);
        assert!(empty.snooze_presets.is_empty());
        assert_eq!(empty.title_instructions, None);

        let partial: ServerSettings = serde_json::from_str(
            r#"{
                "background_update_checks": false,
                "update_track": "beta",
                "title_instructions": "Keep titles concise"
            }"#,
        )
        .unwrap();
        assert_eq!(partial.auto_settle, AutoSettleSettings::default());
        assert!(partial.snooze_presets.is_empty());
        assert_eq!(
            partial.title_instructions.as_deref(),
            Some("Keep titles concise")
        );
        assert_eq!(partial.background_update_checks, Some(false));
        assert_eq!(partial.update_track, Some(UpdateTrack::Beta));

        let partial_auto_settle: ServerSettings = serde_json::from_str(
            r#"{
                "auto_settle": { "after_days": null },
                "background_update_checks": false
            }"#,
        )
        .unwrap();
        assert_eq!(partial_auto_settle.auto_settle.after_days, None);
        assert!(partial_auto_settle.auto_settle.on_merge);
        assert!(!partial_auto_settle.auto_settle.keep_pull_requests);
        assert_eq!(partial_auto_settle.background_update_checks, Some(false));
    }
}
