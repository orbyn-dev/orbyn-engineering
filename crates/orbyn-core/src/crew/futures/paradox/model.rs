//! Inputs describe synthetic settings only. There are no script, file or URL inputs.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Domain {
    Theme,
    Notifications,
    Permissions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Value {
    Dark,
    Light,
    Enabled,
    Muted,
    Allowed,
    Denied,
}

impl Value {
    pub(super) fn domain(self) -> Domain {
        match self {
            Self::Dark | Self::Light => Domain::Theme,
            Self::Enabled | Self::Muted => Domain::Notifications,
            Self::Allowed | Self::Denied => Domain::Permissions,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    ChooseInitial,
    ChooseAlternative,
    Inherit,
    Save,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Storage {
    ResolvedOnly,
    ResolvedAndOverride,
    ResolvedAndSource,
    /// At least one persistent source is inaccessible.
    Incomplete,
}

/// How the candidate reads a saved row after the organization's default changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Behavior {
    KeepSaved,
    FollowDefault,
    UseOverride,
}

/// Required behavior comes from an existing specification or a person's decision.
/// It must never be inferred from the candidate's implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Rule {
    ExplicitWins,
    CurrentDefaultWins,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fixture {
    pub domain: Domain,
    pub initial_default: Value,
    pub future_default: Value,
    pub actions: Vec<Action>,
    pub storage: Storage,
    pub behavior: Behavior,
    pub settled_policy: Option<Rule>,
    /// Rows written by an earlier resolved-only implementation remain ambiguous
    /// even after a schema change starts retaining overrides for new writes.
    pub has_legacy_rows: bool,
}

impl Fixture {
    pub fn theme() -> Self {
        Self::new(Value::Dark, Value::Light)
    }

    pub fn notifications() -> Self {
        Self::new(Value::Enabled, Value::Muted)
    }

    pub fn permissions() -> Self {
        Self::new(Value::Allowed, Value::Denied)
    }

    fn new(initial_default: Value, future_default: Value) -> Self {
        Self {
            domain: initial_default.domain(),
            initial_default,
            future_default,
            actions: vec![
                Action::ChooseInitial,
                Action::ChooseAlternative,
                Action::Inherit,
            ],
            storage: Storage::ResolvedOnly,
            behavior: Behavior::KeepSaved,
            settled_policy: None,
            has_legacy_rows: true,
        }
    }
}

/// The complete set of fields that survive a restart for the selected storage.
/// `ResolvedAndOverride { choice: None, .. }` means inherited, distinct from an absent column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "storage", rename_all = "camelCase")]
pub enum Snapshot {
    ResolvedOnly {
        resolved: Value,
    },
    ResolvedAndOverride {
        resolved: Value,
        choice: Option<Value>,
    },
    ResolvedAndSource {
        resolved: Value,
        explicit: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Replay {
    pub actions: Vec<Action>,
    pub before: Value,
    pub persisted: Snapshot,
    pub actual: Value,
    pub explicit_wins: Value,
    pub current_default_wins: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pair {
    pub first: Replay,
    pub second: Replay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Decision,
    Regression,
    Preserved,
    Settled,
    Inconclusive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub outcome: Outcome,
    pub pair: Option<Pair>,
    pub reason: String,
    pub histories_examined: usize,
    pub legacy_ambiguous: bool,
}
