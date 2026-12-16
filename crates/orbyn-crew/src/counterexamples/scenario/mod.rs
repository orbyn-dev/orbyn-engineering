//! Declarative Counterexamples scenario format. A scenario is data, never code:
//! it names an allowlisted fixture, synthetic display lines, allowlisted steps,
//! a cache mode and an observation rule. It cannot name a URL, path, selector,
//! script or command, and nothing in it is executed or interpreted as one.
//!
//! Validation mirrors the core's normalization bounds so a scenario accepted by
//! the core is accepted here. The canonical digest covers the scenario's content
//! (title, fixture, items, rule, steps, cache); the execution budget is an
//! allowance, not part of the scenario's identity.

use serde::de::Deserializer;
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

pub const MIN_ITEMS: usize = 2;
pub const MAX_ITEMS: usize = 4;
/// A scenario runs one to eight allowlisted steps.
pub const MAX_STEPS: usize = 8;
pub const TITLE_MAX_CHARS: usize = 160;
pub const ITEM_KEY_MAX_CHARS: usize = 16;
pub const ITEM_TEXT_MAX_CHARS: usize = 80;
/// At most eight schedules are explored per run.
pub const MAX_SCHEDULES: u32 = 8;
/// A finding needs at least three fresh repeats; more are allowed within budget.
pub const MIN_REPEATS: u32 = 3;
pub const MAX_REPEATS: u32 = 5;
pub const DEFAULT_BUDGET_MS: u64 = 120_000;
pub const MIN_BUDGET_MS: u64 = 10_000;
pub const MAX_BUDGET_MS: u64 = 120_000;

/// The allowlisted, code-owned browser fixtures. The JSON values match the
/// contract enum; the dotted v1 id is the evidence name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FixtureKind {
    #[serde(
        rename = "reviewsSwitchIdentity",
        alias = "reviews.switch-identity.v1",
        alias = "reviews.switch-identity"
    )]
    ReviewsSwitchIdentity,
    #[serde(
        rename = "issuesSwitchIdentity",
        alias = "issues.switch-identity.v1",
        alias = "issues.switch-identity"
    )]
    IssuesSwitchIdentity,
    /// Calibration fixture: the hand-authored broken Reviews page. It is code-owned test
    /// scaffolding that reproduces one known transient mismatch; it is not a production app.
    #[serde(
        rename = "reviewsSwitchIdentityFixture",
        alias = "reviews.switch-identity-fixture.v1",
        alias = "reviews.switch-identity-fixture"
    )]
    ReviewsSwitchIdentityFixture,
}

impl FixtureKind {
    pub const ALL: [Self; 3] = [
        Self::ReviewsSwitchIdentity,
        Self::IssuesSwitchIdentity,
        Self::ReviewsSwitchIdentityFixture,
    ];

    /// Evidence id, for example `reviews.switch-identity.v1`.
    pub fn id(self) -> &'static str {
        match self {
            Self::ReviewsSwitchIdentity => "reviews.switch-identity.v1",
            Self::IssuesSwitchIdentity => "issues.switch-identity.v1",
            Self::ReviewsSwitchIdentityFixture => "reviews.switch-identity-fixture.v1",
        }
    }

    /// Fixture family name, for example `reviews.switch-identity`.
    pub fn name(self) -> &'static str {
        match self {
            Self::ReviewsSwitchIdentity => "reviews.switch-identity",
            Self::IssuesSwitchIdentity => "issues.switch-identity",
            Self::ReviewsSwitchIdentityFixture => "reviews.switch-identity-fixture",
        }
    }

    /// Fixture contract version, currently `1` for every fixture.
    pub fn version(self) -> &'static str {
        "1"
    }

    /// Parses the dotted id, family name or contract value.
    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|fixture| id == fixture.id() || id == fixture.name())
            .or(match id {
                "reviewsSwitchIdentity" => Some(Self::ReviewsSwitchIdentity),
                "issuesSwitchIdentity" => Some(Self::IssuesSwitchIdentity),
                "reviewsSwitchIdentityFixture" => Some(Self::ReviewsSwitchIdentityFixture),
                _ => None,
            })
    }
}

/// Synthetic fixture item. `label` and `title` are display lines only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioItem {
    /// Synthetic key, for example `old`; shorter than 17 lower-case letters,
    /// digits, `-` or `_`.
    pub key: String,
    /// Display label the fixture draws, for example `#41`.
    pub label: String,
    /// Synthetic title the fixture draws.
    pub title: String,
}

/// Allowlisted actions. A scenario can only open its surface, select an existing
/// item or wait for one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ScenarioStep {
    Open {},
    Select { item: String },
    WaitFor { item: String },
}

impl ScenarioStep {
    pub fn open() -> Self {
        Self::Open {}
    }

    pub fn select(item: impl Into<String>) -> Self {
        Self::Select { item: item.into() }
    }

    pub fn wait_for(item: impl Into<String>) -> Self {
        Self::WaitFor { item: item.into() }
    }

    /// The item key a select or wait names, if any.
    pub fn item(&self) -> Option<&str> {
        match self {
            Self::Open {} => None,
            Self::Select { item } | Self::WaitFor { item } => Some(item.as_str()),
        }
    }
}

/// The observation rule checked on sampled frames. `Identity` can disable
/// individual checks for focused scenarios; the contract rule `identity`
/// enables all three.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rule {
    Identity {
        detail: bool,
        body: bool,
        actions: bool,
    },
    Completion,
}

impl Rule {
    /// The contract's `identity` rule: detail heading, body and enabled action
    /// targets must belong to the same item.
    pub const fn identity() -> Self {
        Self::Identity {
            detail: true,
            body: true,
            actions: true,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Identity { .. } => "identity",
            Self::Completion => "completion",
        }
    }

    /// The enabled checks for an identity rule, or `None` for completion.
    pub fn checks(self) -> Option<(bool, bool, bool)> {
        match self {
            Self::Identity {
                detail,
                body,
                actions,
            } => Some((detail, body, actions)),
            Self::Completion => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum RuleName {
    Identity,
    Completion,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum RuleObject {
    Identity {
        detail: bool,
        body: bool,
        actions: bool,
    },
    Completion,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RuleWire {
    Name(RuleName),
    Object(RuleObject),
}

impl Serialize for Rule {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            // Full identity matches the contract's plain `"identity"` value.
            Self::Identity {
                detail: true,
                body: true,
                actions: true,
            } => serializer.serialize_str("identity"),
            Self::Completion => serializer.serialize_str("completion"),
            // Partial checks are a pure-engine extension and keep their flags.
            Self::Identity {
                detail,
                body,
                actions,
            } => {
                use serde::ser::SerializeStruct;
                let mut state = serializer.serialize_struct("ScenarioRule", 4)?;
                state.serialize_field("kind", "identity")?;
                state.serialize_field("detail", detail)?;
                state.serialize_field("body", body)?;
                state.serialize_field("actions", actions)?;
                state.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for Rule {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match RuleWire::deserialize(deserializer)? {
            RuleWire::Name(RuleName::Identity) => Self::identity(),
            RuleWire::Name(RuleName::Completion) => Self::Completion,
            RuleWire::Object(RuleObject::Identity {
                detail,
                body,
                actions,
            }) => Self::Identity {
                detail,
                body,
                actions,
            },
            RuleWire::Object(RuleObject::Completion) => Self::Completion,
        })
    }
}

/// Cache state the fixture starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum CacheMode {
    #[default]
    Cold,
    Warm,
}

impl CacheMode {
    pub fn toggled(self) -> Self {
        match self {
            Self::Cold => Self::Warm,
            Self::Warm => Self::Cold,
        }
    }
}

/// Bounded replay allowance. Defaults match the research plan: at most eight
/// schedules, three fresh repeats and a two-minute replay budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Budget {
    #[serde(default = "default_max_schedules")]
    pub max_schedules: u32,
    #[serde(default = "default_repeats")]
    pub repeats: u32,
    #[serde(default = "default_budget_ms")]
    pub budget_ms: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_schedules: MAX_SCHEDULES,
            repeats: MIN_REPEATS,
            budget_ms: DEFAULT_BUDGET_MS,
        }
    }
}

fn default_max_schedules() -> u32 {
    MAX_SCHEDULES
}

fn default_repeats() -> u32 {
    MIN_REPEATS
}

fn default_budget_ms() -> u64 {
    DEFAULT_BUDGET_MS
}

impl Budget {
    pub fn validate(&self) -> Result<(), ScenarioError> {
        if !(1..=MAX_SCHEDULES).contains(&self.max_schedules) {
            return Err(ScenarioError::BudgetSchedules(self.max_schedules));
        }
        if !(MIN_REPEATS..=MAX_REPEATS).contains(&self.repeats) {
            return Err(ScenarioError::BudgetRepeats(self.repeats));
        }
        if !(MIN_BUDGET_MS..=MAX_BUDGET_MS).contains(&self.budget_ms) {
            return Err(ScenarioError::BudgetMs(self.budget_ms));
        }
        Ok(())
    }
}

/// A declarative scenario: display title, allowlisted fixture, synthetic items,
/// observation rule, allowlisted steps, cache mode and budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScenarioSpec {
    pub title: String,
    pub fixture: FixtureKind,
    pub items: Vec<ScenarioItem>,
    pub rule: Rule,
    pub steps: Vec<ScenarioStep>,
    #[serde(default)]
    pub cache: CacheMode,
    #[serde(default)]
    pub budget: Budget,
}

mod error;
mod validate;

pub use error::ScenarioError;
pub(crate) use validate::{last_select, sha256_bytes};
