//! Declarative Counterexamples scenario format. A scenario is data, never code:
//! it names an allowlisted fixture, synthetic display lines, allowlisted steps,
//! a cache mode and an observation rule. It cannot name a URL, path, selector,
//! script or command, and nothing in it is executed or interpreted as one.
//!
//! Validation mirrors the core's normalization bounds so a scenario accepted by
//! the core is accepted here. The canonical digest covers the scenario's content
//! (title, fixture, items, rule, steps, cache); the execution budget is an
//! allowance, not part of the scenario's identity.

use std::collections::HashSet;
use std::fmt;

use orbyn_redaction::{Redactor, find_secret};
use serde::de::Deserializer;
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A scenario names two to four synthetic items.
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
}

impl FixtureKind {
    pub const ALL: [Self; 2] = [Self::ReviewsSwitchIdentity, Self::IssuesSwitchIdentity];

    /// Evidence id, for example `reviews.switch-identity.v1`.
    pub fn id(self) -> &'static str {
        match self {
            Self::ReviewsSwitchIdentity => "reviews.switch-identity.v1",
            Self::IssuesSwitchIdentity => "issues.switch-identity.v1",
        }
    }

    /// Fixture family name, for example `reviews.switch-identity`.
    pub fn name(self) -> &'static str {
        match self {
            Self::ReviewsSwitchIdentity => "reviews.switch-identity",
            Self::IssuesSwitchIdentity => "issues.switch-identity",
        }
    }

    /// Fixture contract version, currently `1` for both fixtures.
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

impl ScenarioSpec {
    /// Builds a scenario with the default budget.
    pub fn new(
        title: impl Into<String>,
        fixture: FixtureKind,
        items: Vec<ScenarioItem>,
        rule: Rule,
        steps: Vec<ScenarioStep>,
        cache: CacheMode,
    ) -> Self {
        Self {
            title: title.into(),
            fixture,
            items,
            rule,
            steps,
            cache,
            budget: Budget::default(),
        }
    }

    /// Validates the whole scenario against the allowlisted bounds and the rule's
    /// minimum shape. This mirrors the core's normalization so the pure layer
    /// cannot accept a scenario the service would reject.
    pub fn validate(&self) -> Result<(), ScenarioError> {
        safe_line(&self.title, TITLE_MAX_CHARS).map_err(ScenarioError::Title)?;
        if !(MIN_ITEMS..=MAX_ITEMS).contains(&self.items.len()) {
            return Err(ScenarioError::ItemCount(self.items.len()));
        }
        let mut keys: Vec<&str> = Vec::with_capacity(self.items.len());
        for (index, item) in self.items.iter().enumerate() {
            let key = item.key.trim();
            safe_key(key).map_err(|reason| ScenarioError::ItemKey { index, reason })?;
            if keys.contains(&key) {
                return Err(ScenarioError::ItemKeyDuplicate(key.to_owned()));
            }
            keys.push(key);
            safe_line(&item.label, ITEM_TEXT_MAX_CHARS).map_err(|reason| {
                ScenarioError::ItemText {
                    index,
                    field: "label",
                    reason,
                }
            })?;
            safe_line(&item.title, ITEM_TEXT_MAX_CHARS).map_err(|reason| {
                ScenarioError::ItemText {
                    index,
                    field: "title",
                    reason,
                }
            })?;
        }
        self.validate_steps(&self.steps)?;
        self.budget.validate()
    }

    /// Validates a candidate step sequence for this scenario, including the rule's
    /// minimum shape. Exploration uses this so every generated schedule still
    /// expresses the rule; reduction uses the looser structural check.
    pub fn validate_steps(&self, steps: &[ScenarioStep]) -> Result<(), ScenarioError> {
        let keys: Vec<&str> = self.items.iter().map(|item| item.key.trim()).collect();
        validate_step_shape(steps, &keys)?;
        let selects: Vec<&str> = steps
            .iter()
            .filter_map(|step| match step {
                ScenarioStep::Select { item } => Some(item.trim()),
                _ => None,
            })
            .collect();
        let waits: Vec<&str> = steps
            .iter()
            .filter_map(|step| match step {
                ScenarioStep::WaitFor { item } => Some(item.trim()),
                _ => None,
            })
            .collect();
        match self.rule {
            Rule::Identity {
                detail,
                body,
                actions,
            } => {
                if !(detail || body || actions) {
                    return Err(ScenarioError::IdentityNeedsCheck);
                }
                let distinct: HashSet<&str> = selects.iter().copied().collect();
                if selects.len() < 2 || distinct.len() < 2 {
                    return Err(ScenarioError::IdentityNeedsTwoSelections);
                }
            }
            Rule::Completion => {
                if selects.is_empty()
                    || waits.is_empty()
                    || !waits.iter().any(|wait| selects.contains(wait))
                {
                    return Err(ScenarioError::CompletionNeedsWait);
                }
            }
        }
        Ok(())
    }

    /// Structural validation for a replay schedule: open first, one to eight
    /// steps, known items and at least one selection. Reduction may drop the
    /// rule's minimum shape while the failure persists (for example an identity
    /// switch reducing to a single selection), so judging and shrinking use this
    /// check instead of `validate_steps`.
    pub fn validate_schedule_steps(&self, steps: &[ScenarioStep]) -> Result<(), ScenarioError> {
        let keys: Vec<&str> = self.items.iter().map(|item| item.key.trim()).collect();
        validate_step_shape(steps, &keys)?;
        if !steps
            .iter()
            .any(|step| matches!(step, ScenarioStep::Select { .. }))
        {
            return Err(ScenarioError::SelectRequired);
        }
        Ok(())
    }

    /// The last selected item: the requested target the rule observes.
    pub fn target(&self) -> Option<&str> {
        last_select(&self.steps)
    }

    /// Canonical bytes of the scenario content (title, fixture, items, rule,
    /// steps, cache) as compact JSON in a fixed field order.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Canonical<'a> {
            title: &'a str,
            fixture: FixtureKind,
            items: &'a [ScenarioItem],
            rule: Rule,
            steps: &'a [ScenarioStep],
            cache: CacheMode,
        }
        serde_json::to_vec(&Canonical {
            title: &self.title,
            fixture: self.fixture,
            items: &self.items,
            rule: self.rule,
            steps: &self.steps,
            cache: self.cache,
        })
        .expect("a scenario's canonical view is JSON-serializable")
    }

    /// Lower-case hex SHA-256 of `canonical_bytes`. The service's scenario
    /// digest additionally binds the format and fixture version/digest.
    pub fn canonical_digest(&self) -> String {
        hex(&Sha256::digest(self.canonical_bytes()))
    }
}

/// Why a scenario or schedule shape is rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScenarioError {
    Title(&'static str),
    ItemCount(usize),
    ItemKey {
        index: usize,
        reason: &'static str,
    },
    ItemKeyDuplicate(String),
    ItemText {
        index: usize,
        field: &'static str,
        reason: &'static str,
    },
    StepsEmpty,
    StepsTooMany(usize),
    StepKeyUnknown(String),
    OpenNotFirst,
    SelectRequired,
    IdentityNeedsTwoSelections,
    CompletionNeedsWait,
    IdentityNeedsCheck,
    BudgetSchedules(u32),
    BudgetRepeats(u32),
    BudgetMs(u64),
}

impl fmt::Display for ScenarioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Title(reason) => write!(f, "The scenario title {reason}."),
            Self::ItemCount(count) => write!(
                f,
                "A scenario names {MIN_ITEMS} to {MAX_ITEMS} synthetic items, not {count}."
            ),
            Self::ItemKey { index, reason } => write!(
                f,
                "Item {} key {reason}; use 1 to {ITEM_KEY_MAX_CHARS} lower-case letters, digits, '-' or '_'.",
                index + 1
            ),
            Self::ItemKeyDuplicate(key) => {
                write!(f, "Each item needs its own key; '{key}' repeats.")
            }
            Self::ItemText {
                index,
                field,
                reason,
            } => write!(
                f,
                "Item {} {field} {reason}; use a short display line of at most {ITEM_TEXT_MAX_CHARS} characters without control characters or secrets.",
                index + 1
            ),
            Self::StepsEmpty => write!(f, "A scenario has 1 to {MAX_STEPS} allowlisted steps."),
            Self::StepsTooMany(count) => write!(
                f,
                "A scenario has at most {MAX_STEPS} allowlisted steps, not {count}."
            ),
            Self::StepKeyUnknown(key) => write!(f, "A step names unknown item '{key}'."),
            Self::OpenNotFirst => write!(f, "A scenario opens its surface first."),
            Self::SelectRequired => write!(f, "A schedule selects at least one item."),
            Self::IdentityNeedsTwoSelections => {
                write!(
                    f,
                    "An identity scenario selects at least two different items."
                )
            }
            Self::CompletionNeedsWait => {
                write!(f, "A completion scenario selects an item and waits for it.")
            }
            Self::IdentityNeedsCheck => {
                write!(
                    f,
                    "An identity rule checks at least the detail, body or actions."
                )
            }
            Self::BudgetSchedules(value) => write!(
                f,
                "The schedule budget must be 1 to {MAX_SCHEDULES}, not {value}."
            ),
            Self::BudgetRepeats(value) => write!(
                f,
                "The repeat budget must be {MIN_REPEATS} to {MAX_REPEATS} fresh repeats, not {value}."
            ),
            Self::BudgetMs(value) => write!(
                f,
                "The replay budget must be {MIN_BUDGET_MS} to {MAX_BUDGET_MS} ms, not {value}."
            ),
        }
    }
}

impl std::error::Error for ScenarioError {}

/// A display line: trimmed, bounded, without control characters or secrets.
/// Selector-looking text is harmless display text and stays allowed.
fn safe_line(text: &str, max: usize) -> Result<(), &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("is empty");
    }
    if text.chars().count() > max {
        return Err("is too long");
    }
    if text.chars().any(char::is_control) {
        return Err("contains a control character");
    }
    if find_secret(&serde_json::Value::String(text.to_owned())).is_some()
        || !Redactor::locked().spans(text).is_empty()
    {
        return Err("looks like a secret or credential");
    }
    Ok(())
}

fn safe_key(key: &str) -> Result<(), &'static str> {
    let key = key.trim();
    if key.is_empty() {
        return Err("is empty");
    }
    if key.chars().count() > ITEM_KEY_MAX_CHARS {
        return Err("is too long");
    }
    if !key
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err("uses unsupported characters");
    }
    Ok(())
}

fn validate_step_shape(steps: &[ScenarioStep], keys: &[&str]) -> Result<(), ScenarioError> {
    if steps.is_empty() {
        return Err(ScenarioError::StepsEmpty);
    }
    if steps.len() > MAX_STEPS {
        return Err(ScenarioError::StepsTooMany(steps.len()));
    }
    if !matches!(steps.first(), Some(ScenarioStep::Open {})) {
        return Err(ScenarioError::OpenNotFirst);
    }
    for (index, step) in steps.iter().enumerate() {
        match step {
            ScenarioStep::Open {} => {
                if index != 0 {
                    return Err(ScenarioError::OpenNotFirst);
                }
            }
            ScenarioStep::Select { item } | ScenarioStep::WaitFor { item } => {
                let key = item.trim();
                if !keys.contains(&key) {
                    return Err(ScenarioError::StepKeyUnknown(key.to_owned()));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn last_select(steps: &[ScenarioStep]) -> Option<&str> {
    steps.iter().rev().find_map(|step| match step {
        ScenarioStep::Select { item } => Some(item.as_str()),
        _ => None,
    })
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}
