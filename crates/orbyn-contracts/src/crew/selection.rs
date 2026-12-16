//! Versioned Crew selection record: model and effort kept as opaque engine ids, never
//! mapped through the legacy six-label display table.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The selection record version Orbyn writes now.
pub const SELECTION_RECORD_VERSION: u32 = 2;

wire! {
/// An opaque value id and the display label the engine gave it.
pub struct SelectionValue {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub label: Option<String>,
}
}

wire! {
/// What a model choice controls were read for: runtime version, host, profile, connection,
/// backend, model and configuration generation. Re-read controls when any of these change.
pub struct ModelSelectionIdentity {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub runtime_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub connection: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub backend: Option<String>,
    #[serde(default)]
    pub config_generation: u64,
}
}

wire! {
/// Version 2 of a Crew bot or Chief selection. `model` and `effort.id` are the engine own
/// opaque ids. A legacy six-label value is migrated only on a unique exact-model match;
/// when it cannot be matched its original label stays in `legacy_original`.
pub struct SelectionRecord {
    pub version: u32,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<SelectionValue>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[ts(optional, as = "Option<BTreeMap<String, String>>")]
    pub options: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub identity: Option<ModelSelectionIdentity>,
    /// The unmatched legacy six-label effort, kept visibly so the UI can ask for a
    /// replacement instead of silently dropping or remapping it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub legacy_original: Option<String>,
}
}
