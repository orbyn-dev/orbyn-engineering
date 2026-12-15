//! Background-crew triggers and templates in `.orbyn/crew.json`, read as policy and checked without starting anything
//! (docs/crew.md, "Background crews"). A repository may say which crews it would like Orbyn to run: what would start
//! each one, which template it follows, the engines allowed to take it, the budget it may spend and a sentence for the
//! person. This module only parses and validates that section. **Nothing here starts a run, calls a model, spawns a
//! process, writes a file or adds a route:** the CI-failure listener, the schedule, the manual start and the templates'
//! prompts and checks are later slices.
//!
//! The file is policy, never authority. Orbyn reads it and never writes it (architecture rule 4); a failure to read it
//! refuses the triggers rather than falling back to none, and text in it is data: it is carried into a report, never
//! followed, expanded or run. The always-denied list stays where it is enforced, in code
//! ([`autopilot::RULES`](crate::crew::autopilot::RULES)), and a template in this file cannot grant a command. Hidden
//! characters and instruction-shaped text are refused with the Autopilot tripwire, and problems are reported all at
//! once, each naming its field and the shape it wants. The tripwire's hidden set is the narrow one it uses for text a
//! repository or an agent writes; the stored-crew validator keeps a wider one for input a person types, so the two
//! differ on purpose.
//!
//! Limits: a key written twice is refused with a problem naming it (at most 20 are named); problems past 50 are counted,
//! not listed; at most 64 triggers and 16 templates are read. Names are compared after trimming, lower-casing and
//! collapsing spaces, not after Unicode normalisation, so two names built from different code points can still look
//! alike. A schedule's minimum and the budget caps are constants here, not a project setting yet. The parse reads text only; it is not a sandbox for what a later slice
//! does with a trigger it accepts.

mod json_check;
mod validate;
mod walk;

use crate::crew::background;
pub use json_check::parse_and_validate;

/// The largest policy file read, in bytes: the same limit the classes reader uses.
pub const FILE_MAX: usize = 64 * 1024;
/// The most triggers in one file.
pub const TRIGGERS_MAX: usize = 64;
/// The most templates a file may declare.
pub const TEMPLATES_MAX: usize = 16;
/// The most engines one trigger may name.
pub const ENGINES_MAX: usize = 16;
/// The longest trigger name, in characters.
pub const NAME_MAX: usize = 80;
/// The longest human description, in characters.
pub const DESCRIPTION_MAX: usize = 280;
/// The longest branch, workflow or template id, in characters.
pub const SETTING_MAX: usize = background::SETTING_MAX;
/// The most turns one run may be given.
pub const TURNS_MAX: u32 = background::TURNS_MAX;
/// The most minutes one run may be given.
pub const MINUTES_MAX: u32 = background::MINUTES_MAX;
/// The closest a schedule may run, in minutes: one hour, the stored crew's smallest `every_hours`.
pub const SCHEDULE_MIN_MINUTES: u32 = 60;
/// A schedule is a whole number of hours: its minutes are a multiple of this.
pub const SCHEDULE_STEP_MINUTES: u32 = 60;
/// The most problems one refusal lists; the rest are counted in a final line.
pub const PROBLEMS_MAX: usize = 50;
/// The widest gap of a schedule, in minutes: 30 days, the stored crew's largest `every_hours` (720).
pub const SCHEDULE_MAX_MINUTES: u32 = 43_200;
/// The names of the trigger kinds, in the order a refusal lists them.
pub const KIND_NAMES: [&str; 3] = ["ci_failed", "manual", "schedule"];
/// The template ids code knows. A file may declare more, but it cannot grant them commands.
pub const TEMPLATE_IDS: [&str; 4] = [
    "dependency_bump",
    "fix_failing_ci",
    "flaky_test",
    "security_advisory",
];

/// What would start a background crew. Nothing fires in this slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerKind {
    /// A workflow on a branch failed.
    CiFailed,
    /// A fixed interval passed.
    Schedule,
    /// A person starts it.
    Manual,
}

impl TriggerKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::CiFailed => "ci_failed",
            Self::Schedule => "schedule",
            Self::Manual => "manual",
        }
    }

    pub(super) fn parse(text: &str) -> Option<Self> {
        match text {
            "ci_failed" => Some(Self::CiFailed),
            "schedule" => Some(Self::Schedule),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }

    /// The settings this kind takes besides the ones every trigger has.
    pub(super) fn settings(self) -> &'static [&'static str] {
        match self {
            Self::CiFailed => &["branch", "workflow"],
            Self::Schedule => &["every_minutes"],
            Self::Manual => &[],
        }
    }
}

/// What one run may spend, set by a person in the file and never defaulted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Budget {
    pub turns: u32,
    pub minutes: u32,
}

/// One checked trigger: what would start a crew, and the bounds it may run within.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerDef {
    pub name: String,
    pub kind: TriggerKind,
    pub template: String,
    pub budget: Budget,
    /// Engine ids allowed to take the run. Each is a token; none may be empty.
    pub engines: Vec<String>,
    pub description: String,
    /// `schedule` only: the minutes between runs, a multiple of 60 from [`SCHEDULE_MIN_MINUTES`] to
    /// [`SCHEDULE_MAX_MINUTES`], so each maps to a stored `every_hours` of 1 to 720.
    pub every_minutes: Option<u32>,
    /// `ci_failed` only: the branch watched, when the file names one.
    pub branch: Option<String>,
    /// `ci_failed` only: the workflow watched, when the file names one.
    pub workflow: Option<String>,
}

/// One problem with the file, in the `field: what is wrong, what is allowed` shape `crew_start` uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub field: String,
    pub reason: String,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}: {}", self.field, self.reason)
    }
}

/// Two names compared as policy keys: trimmed, lowercased, and internal whitespace collapsed.
pub fn normalized(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
