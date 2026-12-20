//! Scenario shape errors.

use std::fmt;

use super::*;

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
    RuleNeedsSelectionAndWait,
    RuleFixtureMismatch,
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
            Self::RuleNeedsSelectionAndWait => {
                write!(
                    f,
                    "A preservation or inheritance scenario selects one item and waits for it."
                )
            }
            Self::RuleFixtureMismatch => {
                write!(
                    f,
                    "That rule belongs to its own code-owned fixture; use preservation with the Inbox draft fixture and inheritance with the Chief selection fixture."
                )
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
