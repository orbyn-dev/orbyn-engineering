//! Pure Autopilot domain logic: blast-radius guard, shell command analyzer,
//! hard rules (N2-N10), approval tiers, tripwires, allowed hosts, risk scoring,
//! approval chain, area circuit breaker rules, and ledger/target sanitization.

pub mod areas_decide;
pub mod blast;
pub mod chain;
pub mod hard;
pub mod hosts;
pub mod ledger;
pub mod page;
pub mod repo_checks;
pub mod risk;
pub mod shell;
pub mod targets;
pub mod tier;
pub mod tripwire;

pub use areas_decide::{
    MIN_MERGES, PROMOTE_MERGES, PROMOTE_WINDOW_DAYS, RECOVERY_DAYS, RECOVERY_MERGES, TRIP_REVERTS,
    WINDOW_DAYS,
};
pub use chain::{Answer, Approver, Approvers, Outcome, Summary};
pub use hard::{RULES, Refusal, Scene, hard_tools, refuse_in_with, refuse_with};
pub use hosts::{allowed_host_notes, read_allowed_hosts};
pub use page::{
    ACTIVE, ACTIVE_MAX, Answering, COMMENT_MAX, DIGEST_HOURS_MAX, FAILING_COMMAND_MAX,
    FAILING_OUTPUT_MAX, FORECAST_MAX, LATER_MAX, MODES_MAX, OFFSET_MAX, PAGE_DEFAULT, PAGE_MAX,
    Page, RECENT, REVERT_REASON_MAX, ROWS_MAX, cap, mode_core, mode_wire, permille, rate_wire,
    risk_wire, slice, strings, to_u32, valid_commit, valid_id,
};
pub use repo_checks::repo_checks;
pub use risk::{DiffFacts, Rate, RecentTotals, Risk, Scored, area_of, areas_of, score};
pub use tier::{Grants, Need, tier_of};
pub use tripwire::{IN_A_ROW, IN_A_RUN, hidden, injection_in};

/// How much Autopilot does for a repository or crew. The person chooses; the default is `Full`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Nothing is approved by the lead. A person answers every request, and nothing merges by itself.
    Off,
    /// The lead approves. A high-risk diff waits for a person before it merges.
    On,
    /// The lead approves, and a high-risk diff merges and goes to the top of the person's queue.
    #[default]
    Full,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Full => "full",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "off" => Some(Self::Off),
            "on" => Some(Self::On),
            "full" => Some(Self::Full),
            _ => None,
        }
    }
}
