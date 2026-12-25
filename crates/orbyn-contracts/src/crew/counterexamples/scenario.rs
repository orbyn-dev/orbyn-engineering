//! Scenario declarations, allowlisted steps and versioned scenario records.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum CounterexampleFixture {
    ReviewsSwitchIdentity,
    IssuesSwitchIdentity,
    /// Code-owned Inbox -> Chat draft preservation fixture: the unsent draft must survive the
    /// round trip back to its conversation.
    InboxDraftPreservation,
    /// Code-owned Chief model/effort inheritance fixture: a new chat keeps Chief's inherited model
    /// and effort, or the person's explicit override, as one consistent pair.
    ChiefModelInheritance,
    /// Calibration fixture: the hand-authored broken Reviews page served through the browser
    /// runner. It is code-owned test scaffolding, not a production app or a defect in Orbyn.
    ReviewsSwitchIdentityFixture,
}
}

wire! {
/// The rule the observer checks on every sampled frame.
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ScenarioRule {
    /// The visible detail heading, body and enabled action targets must belong to the same item.
    /// While loading, a blank panel or the previous item clearly labeled with its own heading and
    /// no enabled actions is allowed even when another row is selected. At completion the
    /// requested item is the visible detail and body and matches the selection.
    Identity,
    /// The requested item must become visible; a legitimate loading frame passes only when it shows no mismatched content.
    Completion,
    /// The selected conversation's visible detail must stay attached to the visible draft after an
    /// Inbox -> Chat round trip; a non-loading frame with a detail heading and no draft fails.
    Preservation,
    /// The new chat's visible model and effort must both belong to the selected Chief default or
    /// explicit override; a non-loading frame with a missing or mixed value fails.
    Inheritance,
}
}

wire! {
#[derive(Copy, Eq, Hash)]
#[serde(rename_all = "camelCase")]
pub enum ScenarioCache {
    Cold,
    Warm,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioItem {
    /// Synthetic fixture key, for example `a`.
    pub key: String,
    /// Display label the fixture draws for this item, for example `#41`.
    pub label: String,
    /// Synthetic title the fixture draws.
    pub title: String,
}
}

/// Allowlisted actions. A scenario can only open its surface, select an existing item or wait for one.
///
/// Deserialization is manual so a closed step cannot smuggle fields: `open` takes no other key and
/// `select`/`waitFor` take only `item` (serde's internally tagged unit variant would ignore extras).
#[derive(Clone, Debug, PartialEq, Serialize, TS)]
#[ts(export, export_to = "../../../web/src/generated/")]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScenarioStep {
    Open,
    Select { item: String },
    WaitFor { item: String },
}

impl<'de> Deserialize<'de> for ScenarioStep {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let object = value.as_object().ok_or_else(|| {
            <D::Error as serde::de::Error>::custom("a scenario step must be an object")
        })?;
        let kind = object
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                <D::Error as serde::de::Error>::custom("a scenario step needs a kind")
            })?;
        match kind {
            "open" => {
                if object.len() != 1 {
                    return Err(<D::Error as serde::de::Error>::custom(
                        "an open step takes no other fields",
                    ));
                }
                Ok(Self::Open)
            }
            "select" | "waitFor" => {
                if object.len() != 2 {
                    return Err(<D::Error as serde::de::Error>::custom(
                        "a select or waitFor step takes only an item",
                    ));
                }
                let item = object
                    .get("item")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        <D::Error as serde::de::Error>::custom(
                            "a select or waitFor step needs an item",
                        )
                    })?;
                Ok(if kind == "select" {
                    Self::Select {
                        item: item.to_owned(),
                    }
                } else {
                    Self::WaitFor {
                        item: item.to_owned(),
                    }
                })
            }
            _ => Err(<D::Error as serde::de::Error>::custom(
                "unknown scenario step kind",
            )),
        }
    }
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioSpec {
    pub fixture: CounterexampleFixture,
    pub items: Vec<ScenarioItem>,
    pub rule: ScenarioRule,
    pub steps: Vec<ScenarioStep>,
    pub cache: ScenarioCache,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ScenarioOrigin {
    /// Derived from an explicit person correction or a selected message.
    Correction,
    /// Derived from an accepted engineering decision.
    Decision,
    /// Hand-authored by a person.
    Manual,
    /// Derived from a comparison between valid implementations.
    Split,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioSource {
    pub kind: ScenarioOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub decision_id: Option<String>,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ScenarioStatus {
    /// Proposed (for example from a correction); provisional and not yet accepted by a person.
    Draft,
    Active,
    Superseded,
    Retired,
}
}

wire! {
#[serde(rename_all = "camelCase")]
pub struct CounterexampleScenario {
    pub id: String,
    pub project_id: String,
    /// Starts at 1 and increases by one for each revision. Evidence binds the exact version.
    pub version: u32,
    pub title: String,
    pub spec: ScenarioSpec,
    /// Digest of the canonical scenario content (title, spec and fixture digest); a run binds it.
    pub digest: String,
    pub fixture_digest: String,
    pub status: ScenarioStatus,
    pub source: ScenarioSource,
    /// The version that replaced this one, when it was superseded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub superseded_by: Option<u32>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
/// A proposed scenario. A correction-derived draft stays provisional until a person accepts it.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioDraft {
    pub title: String,
    pub spec: ScenarioSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub decision_id: Option<String>,
}
}

wire! {
/// A revision of an existing scenario family. The old version becomes superseded and its evidence is stale.
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioRevise {
    pub title: String,
    pub spec: ScenarioSpec,
    /// Digest of the version this revision replaces; a mismatch is stale.
    pub digest: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioDecision {
    /// Digest of the version the person saw.
    pub digest: String,
}
}

wire! {
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioRunStart {
    /// Digest of the scenario version to run.
    pub digest: String,
    /// Optional thread that shows the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub thread_id: Option<String>,
}
}
