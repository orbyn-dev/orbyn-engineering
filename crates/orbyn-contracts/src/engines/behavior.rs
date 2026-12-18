//! Behavior readback and account defaults for a provider connection: the requested/sent/
//! confirmed triple, the precedence chain and the saved account/role defaults. Saved defaults
//! reuse the versioned `SelectionRecord`; there is no second selection representation.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{AppliesTiming, ModelSelection, ProviderNativePolicy, ReadbackSupport};
use crate::SelectionRecord;

wire_enum! {
/// The precedence layers for one selection, highest first: explicit turn override, pinned
/// thread or bot assignment, project role, account default and the harness default.
pub enum SelectionLayer {
    TurnOverride,
    PinnedAssignment,
    ProjectRole,
    AccountDefault,
    HarnessDefault,
}
}

wire! {
/// One layer considered while resolving a selection.
pub struct SelectionLayerState {
    pub layer: SelectionLayer,
    /// What the layer sets, when it sets anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selection: Option<SelectionRecord>,
    /// True when this layer produced the effective selection.
    pub applied: bool,
    /// Why the layer was skipped or what it contributed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}
}

wire! {
/// A saved choice that the engine no longer offers. It stays visible; replacement is requested
/// before any send, and Orbyn never substitutes another model or level.
pub struct SavedUnavailable {
    /// The option id: `model`, a reasoning option id or another option id.
    pub option: String,
    /// The saved value, kept as saved.
    pub value: String,
}
}

wire! {
/// One control of a connection's behavior with the last actual turn's requested, sent and
/// confirmed values. `sent` and `confirmed` come from the last `engine.selection` record and
/// the engine's declared readback, never from re-deriving what the matrix predicts.
pub struct BehaviorOption {
    /// `model`, the reasoning control's option id (for example `effort`), `service_tier`, or
    /// another model option id.
    pub id: String,
    pub label: String,
    /// The saved account default for this control, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub requested: Option<String>,
    /// Values the engine (or the capability matrix) advertises. Empty when unknown.
    pub offered: Vec<String>,
    /// The advertised default value, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub default: Option<String>,
    /// What the last actual turn sent: `"default"` when no explicit value was sent, or
    /// `{ "option_id": ..., "value": ... }`; absent when no turn has run for this connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "string | { option_id: string; value: string }")]
    pub sent: Option<serde_json::Value>,
    /// The engine's reported result for the last turn: the value, `"unconfirmed"` when the
    /// engine cannot confirm, or absent when no turn has run for this connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub confirmed: Option<String>,
    /// The engine's declared readback support for this control from the capability matrix.
    pub readback: ReadbackSupport,
    /// When a change to this control takes effect.
    pub applies: AppliesTiming,
    /// The saved value that is no longer offered, kept visible so the UI asks for a replacement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub invalid_saved: Option<String>,
}
}

wire! {
/// Behavior read for one connection: its saved account default, the controls with the last
/// actual turn's readback, and any saved value that is no longer available.
pub struct ProviderBehaviorView {
    /// The engine id requested (or the account's provider).
    pub engine: String,
    /// The connection id: the named instance when one applies, absent for the built-in account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account: Option<String>,
    /// The effective model: the account default, else the last sent model, else the engine default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    pub options: Vec<BehaviorOption>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<SavedUnavailable>>")]
    pub saved_unavailable: Vec<SavedUnavailable>,
    /// The effective versioned selection: the saved account default, else the harness default.
    pub selection: SelectionRecord,
    /// Generation of the saved account default; send it with a write to refuse a stale choice.
    pub generation: String,
    /// The precedence layers considered for this connection (project role when a project was
    /// named, account default, harness default).
    pub layers: Vec<SelectionLayerState>,
    /// The engine's declared readback support.
    pub readback: ReadbackSupport,
    pub applies: AppliesTiming,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub notes: Vec<String>,
    /// Read-only provider-native MCP servers and permission policy, when this provider has
    /// such a configuration that can be read safely. Absent for providers that report none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub native_policy: Option<ProviderNativePolicy>,
}
}

wire! {
/// Save an Orbyn-only account default for a connection. Never written into the provider's
/// profile file. Omitted fields keep their saved value; a changed model drops the old effort
/// and options unless the request states new ones.
#[serde(deny_unknown_fields)]
pub struct SetProviderBehavior {
    /// The named connection; absent means the engine's built-in account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account: Option<String>,
    /// The model id; empty or `default` returns to the engine default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    /// The effort id; empty or `default` means Default (omit / advertised sentinel). An explicit
    /// `off` stays explicit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    /// Other options by id. Omitted keeps them only while the model is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub options: Option<BTreeMap<String, String>>,
    /// The `generation` from the read this edit was prepared against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_generation: Option<String>,
}
}

wire! {
/// The saved account default and the requested/sent readback for the next turn. `confirmed`
/// is absent after a save: no turn has been sent with the new value yet.
pub struct BehaviorWriteResult {
    pub selection: SelectionRecord,
    /// The saved explicit request; Default is an absent effort.
    pub requested: ModelSelection,
    /// What the next turn sends: catalog defaults filled where the engine keeps turn overrides.
    pub sent: ModelSelection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub confirmed: Option<ModelSelection>,
    /// The new generation of the saved account default.
    pub generation: String,
}
}

wire! {
/// Resolve the effective selection for a connection from optional layers without saving
/// anything. The chain is turn override -> pinned assignment -> project role -> account
/// default -> harness default. An unavailable effective choice is preserved and reported.
#[serde(deny_unknown_fields)]
pub struct SelectionResolveRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub role: Option<String>,
    /// Explicit per-turn override; a record with an empty model sets nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub turn_override: Option<SelectionRecord>,
    /// The pinned thread's or bot's assignment; a record with an empty model sets nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pinned: Option<SelectionRecord>,
    /// Whether a turn is running: a turn override then applies from the next turn.
    #[serde(default)]
    pub running: bool,
}
}

wire! {
/// One resolved selection with the layer that supplied it and the readback capability.
pub struct SelectionResolution {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub account: Option<String>,
    /// The layer that produced the effective selection.
    pub layer: SelectionLayer,
    /// The effective selection. When the effective model is unavailable it is kept as saved.
    pub selected: SelectionRecord,
    /// The effective layer's explicit request.
    pub requested: ModelSelection,
    /// What the next turn sends after catalog defaults are applied where the engine keeps them.
    pub sent: ModelSelection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub confirmed: Option<ModelSelection>,
    pub readback: ReadbackSupport,
    pub applies: AppliesTiming,
    /// True when the effective model or one of its controls is unavailable: replace before send.
    pub replacement_required: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<SavedUnavailable>>")]
    pub unavailable: Vec<SavedUnavailable>,
    pub layers: Vec<SelectionLayerState>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub notes: Vec<String>,
}
}

wire! {
/// Save one project role's default selection (a versioned record).
#[serde(deny_unknown_fields)]
pub struct SetRoleDefault {
    pub selection: SelectionRecord,
}
}

wire! {
/// A project's role defaults after a write.
pub struct ProjectRoleDefaults {
    pub project_id: String,
    pub roles: BTreeMap<String, SelectionRecord>,
}
}
