//! Crew global defaults, per-project Crew profile (Region A), and SetupProber proposal wire types.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use ts_rs::TS;

/// Default maximum spawn depth for Crew Task Leads (`StrictDepthOne`).
pub const CREW_MAX_DEPTH: u8 = 1;
/// Default parallel bot concurrency limit.
pub const DEFAULT_MAX_PARALLEL_BOTS: u32 = 4;
/// Default per-task turn budget.
pub const DEFAULT_TURN_BUDGET: u32 = 20;
/// Default consecutive automatic Chief-of-Staff wake ceiling.
pub const DEFAULT_CHIEF_WAKE_CEILING: u32 = 20;
/// Current version of the per-project execution policy schema understood by this build.
pub const EXECUTION_POLICY_VERSION: u32 = 1;

wire_enum! {
/// How a thread runs by default: Chief of Staff with Crew bots (`team`) or direct single-agent (`solo`).
#[derive(Default)]
pub enum CrewThreadMode {
    #[default]
    Team,
    Solo,
}
}

wire_enum! {
/// Per-project work mode for Crew threads: isolated worktrees (`isolated`) or parallel runs (`parallel`).
#[derive(Default)]
pub enum CrewWorkMode {
    #[default]
    Isolated,
    Parallel,
}
}

/// Whether channel bot tasks pause at the saved `turn_budget` window (`finite`) or keep running
/// past it (`continuous`).
///
/// A future or unrecognized mode value decoded from storage is kept as
/// `Unrecognized(serde_json::Value)` so the stored policy round-trips unchanged. It is never
/// accepted on save and never runs; the effective policy fails safe to finite.
#[derive(Clone, Debug, Default, PartialEq, TS)]
#[ts(export, export_to = "../../../web/src/generated/")]
#[ts(type = "\"finite\" | \"continuous\" | (string & {})")]
pub enum CrewExecutionMode {
    #[default]
    Finite,
    Continuous,
    /// A future/unrecognized stored mode value. Preserved for round-trip, never saved or run.
    Unrecognized(serde_json::Value),
}

impl CrewExecutionMode {
    /// True for the modes this build implements: `finite` and `continuous`.
    pub fn is_known(&self) -> bool {
        matches!(self, Self::Finite | Self::Continuous)
    }

    /// Wire label for error messages; the stored text for an unrecognized mode.
    pub fn label(&self) -> String {
        match self {
            Self::Finite => "finite".to_owned(),
            Self::Continuous => "continuous".to_owned(),
            Self::Unrecognized(value) => match value {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            },
        }
    }
}

impl Serialize for CrewExecutionMode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Finite => serializer.serialize_str("finite"),
            Self::Continuous => serializer.serialize_str("continuous"),
            Self::Unrecognized(value) => value.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for CrewExecutionMode {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::String(text) if text == "finite" => Ok(Self::Finite),
            serde_json::Value::String(text) if text == "continuous" => Ok(Self::Continuous),
            other => Ok(Self::Unrecognized(other)),
        }
    }
}

wire_enum! {
/// Motion setting for animated Crew Bot Face avatars.
#[derive(Default)]
pub enum BotAnimationMode {
    #[default]
    Full,
    Reduced,
    Off,
}
}

wire_enum! {
/// Functional role of a persistent Crew bot.
#[derive(Default)]
pub enum CrewBotRole {
    #[default]
    Builder,
    Reviewer,
    Designer,
    Tester,
    Researcher,
    Architect,
    Custom,
}
}

wire_enum! {
/// Geometric silhouette of a Crew Bot Face avatar.
#[derive(Default)]
pub enum BotFaceShape {
    #[default]
    Circle,
    Squircle,
    Hex,
    Pill,
    Diamond,
    Arch,
}
}

wire_enum! {
/// Visual avatar style family for a Crew Bot Face (Direction 4 `Mochi` default).
#[derive(Default)]
pub enum BotFaceStyle {
    #[default]
    Mochi,
    BabyBoss,
    PeekABoo,
    CapBaby,
    CoffeeHoodie,
    Doodle,
    Pixel,
    Ahoge,
}
}

wire_enum! {
/// Reasoning effort level assigned to a Crew bot.
#[derive(Default)]
pub enum BotEffort {
    #[default]
    Default,
    Low,
    Medium,
    High,
    #[serde(rename = "xhigh", alias = "extra_high")]
    ExtraHigh,
    Max,
}
}

wire_enum! {
/// Region A lifecycle state for a project's Crew profile.
#[derive(Default)]
pub enum ProjectCrewProfileState {
    #[default]
    Unconfigured,
    Probing,
    Proposed,
    Ready,
    Stale,
}
}

wire! {
/// Configuration of one persistent Crew bot in a roster.
pub struct CrewBotConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub role: CrewBotRole,
    #[serde(default)]
    pub face_shape: BotFaceShape,
    #[serde(default)]
    #[ts(optional, as = "Option<BotFaceStyle>")]
    pub face_style: BotFaceStyle,
    #[serde(default)]
    pub face_color: String,
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub effort: BotEffort,
    #[serde(default)]
    pub worktree_isolated: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub skill_profile: Option<String>,
}
}

impl Default for CrewBotConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            role: CrewBotRole::default(),
            face_shape: BotFaceShape::default(),
            face_style: BotFaceStyle::default(),
            face_color: String::new(),
            provider: String::new(),
            model: String::new(),
            effort: BotEffort::default(),
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        }
    }
}

wire! {
/// Global Crew defaults configured in Settings -> Crew and persisted in the `settings` table.
pub struct CrewGlobalSettings {
    #[serde(default)]
    pub default_thread_mode: CrewThreadMode,
    #[serde(default = "default_true")]
    pub auto_setup_new_projects: bool,
    #[serde(default)]
    pub bot_animations: BotAnimationMode,
    #[serde(default)]
    #[ts(optional, as = "Option<BotFaceStyle>")]
    pub default_face_style: BotFaceStyle,
    #[serde(default)]
    pub default_roster: Vec<CrewBotConfig>,
    #[serde(default = "default_max_parallel_bots")]
    pub max_parallel_bots: u32,
    #[serde(default = "default_turn_budget")]
    pub turn_budget: u32,
    #[serde(default = "default_true")]
    pub cleanup_worktrees: bool,
}
}

fn default_true() -> bool {
    true
}

fn default_max_parallel_bots() -> u32 {
    DEFAULT_MAX_PARALLEL_BOTS
}

fn default_turn_budget() -> u32 {
    DEFAULT_TURN_BUDGET
}

fn default_max_depth() -> u8 {
    CREW_MAX_DEPTH
}

fn default_execution_policy_version() -> u32 {
    EXECUTION_POLICY_VERSION
}

impl Default for CrewGlobalSettings {
    fn default() -> Self {
        Self {
            default_thread_mode: CrewThreadMode::Team,
            auto_setup_new_projects: true,
            bot_animations: BotAnimationMode::Full,
            default_face_style: BotFaceStyle::Mochi,
            default_roster: Vec::new(),
            max_parallel_bots: DEFAULT_MAX_PARALLEL_BOTS,
            turn_budget: DEFAULT_TURN_BUDGET,
            cleanup_worktrees: true,
        }
    }
}

wire! {
/// Versioned execution policy for a project's channel bot tasks.
pub struct CrewExecutionPolicy {
    /// Policy schema version; this build understands [`EXECUTION_POLICY_VERSION`].
    #[serde(default = "default_execution_policy_version")]
    pub version: u32,
    #[serde(default)]
    pub mode: CrewExecutionMode,
}
}

impl Default for CrewExecutionPolicy {
    fn default() -> Self {
        Self {
            version: EXECUTION_POLICY_VERSION,
            mode: CrewExecutionMode::Finite,
        }
    }
}

impl CrewExecutionPolicy {
    /// Explicit continuous version 1. New Crew profiles pin this; `Default` stays finite for
    /// legacy records, serde defaults and unknown-mode fallback.
    pub fn continuous() -> Self {
        Self {
            version: EXECUTION_POLICY_VERSION,
            mode: CrewExecutionMode::Continuous,
        }
    }

    /// True when this build understands and may save the policy: version 1 with a known mode.
    pub fn is_supported(&self) -> bool {
        self.version == EXECUTION_POLICY_VERSION && self.mode.is_known()
    }
}

wire! {
/// Per-project Crew profile (Region A) persisted in `project_preferences`.
pub struct ProjectCrewProfile {
    pub project_id: String,
    #[serde(default)]
    pub state: ProjectCrewProfileState,
    /// Reasons the profile became `stale` (unavailable/signed-out/removed provider).
    #[serde(default)]
    pub stale_reasons: Vec<String>,
    /// Optional per-project override for default thread mode.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub default_thread_mode: Option<CrewThreadMode>,
    /// Per-project work mode for Crew threads.
    #[serde(default)]
    pub work_mode: CrewWorkMode,
    #[serde(default)]
    pub roster: Vec<CrewBotConfig>,
    #[serde(default = "default_max_parallel_bots")]
    pub max_parallel_bots: u32,
    #[serde(default = "default_turn_budget")]
    pub turn_budget: u32,
    /// Consecutive automatic Chief-of-Staff wake ceiling. Separate from the per-task
    /// `turn_budget` window: `None` appears only on legacy records or requests and resolves
    /// once from the old effective cap (`turn_budget` when above zero, else 20); new
    /// profiles pin [`DEFAULT_CHIEF_WAKE_CEILING`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub chief_wake_ceiling: Option<u32>,
    /// Versioned execution policy for channel bot tasks: `finite` pauses at the saved
    /// `turn_budget` window; `continuous` keeps running past it. New profiles created by this
    /// build pin explicit continuous version 1 (unless the person saves an explicit finite
    /// choice). `None` appears only on legacy records or old-client requests: a legacy record
    /// resolves once to finite version 1 on decode, and a save that omits the policy preserves
    /// the stored/current effective policy (a legacy record stays finite, an existing explicit
    /// finite stays finite, continuous stays continuous, and only a brand-new profile inherits
    /// the new continuous default). A stored policy this build does not understand (unknown
    /// version or mode) decodes tolerantly, is preserved as stored, and fails safe to finite
    /// when effective.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub execution_policy: Option<CrewExecutionPolicy>,
    #[serde(default = "default_true")]
    pub cleanup_worktrees: bool,
    /// Enforced to `1` (`StrictDepthOne`).
    #[serde(default = "default_max_depth")]
    pub max_depth: u8,
    #[serde(default)]
    pub checks: Vec<String>,
    #[serde(default)]
    pub detected_stack: Vec<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub updated_at: Option<String>,
}
}

impl ProjectCrewProfile {
    /// Returns a fresh `Unconfigured` profile for `project_id`. New profiles pin explicit
    /// continuous version 1; legacy records decoded without the field still resolve to finite.
    pub fn unconfigured(project_id: impl Into<String>) -> Self {
        Self {
            project_id: project_id.into(),
            state: ProjectCrewProfileState::Unconfigured,
            stale_reasons: Vec::new(),
            default_thread_mode: None,
            work_mode: CrewWorkMode::Isolated,
            roster: Vec::new(),
            max_parallel_bots: DEFAULT_MAX_PARALLEL_BOTS,
            turn_budget: DEFAULT_TURN_BUDGET,
            chief_wake_ceiling: Some(DEFAULT_CHIEF_WAKE_CEILING),
            execution_policy: Some(CrewExecutionPolicy::continuous()),
            cleanup_worktrees: true,
            max_depth: CREW_MAX_DEPTH,
            checks: Vec::new(),
            detected_stack: Vec::new(),
            updated_at: None,
        }
    }

    /// Effective consecutive automatic Chief-of-Staff wake ceiling.
    ///
    /// An explicit positive ceiling wins. A legacy record or request without one resolves
    /// from the old effective cap: `turn_budget` when above zero, else
    /// [`DEFAULT_CHIEF_WAKE_CEILING`]. Zero is never a sentinel.
    pub fn effective_chief_wake_ceiling(&self) -> u32 {
        match self.chief_wake_ceiling {
            Some(value) if value > 0 => value,
            _ if self.turn_budget > 0 => self.turn_budget,
            _ => DEFAULT_CHIEF_WAKE_CEILING,
        }
    }

    /// Effective execution policy for this profile.
    ///
    /// A stored policy with version [`EXECUTION_POLICY_VERSION`] and a known mode wins —
    /// including the continuous version 1 that new profiles pin. A missing policy (legacy
    /// record/old-client request), an unknown version, or an unknown/future mode fails safe to
    /// finite version [`EXECUTION_POLICY_VERSION`]; an unrecognized policy is never run as
    /// continuous. `turn_budget` is not a sentinel: it keeps its saved window.
    pub fn effective_execution_policy(&self) -> CrewExecutionPolicy {
        match &self.execution_policy {
            Some(policy) if policy.is_supported() => policy.clone(),
            _ => CrewExecutionPolicy::default(),
        }
    }
}

wire! {
/// Read-only policy projection for Crew UI reads (Order 5 P0). Built from the project profile
/// already read by the session/channel paths; never persisted and never changes a run.
pub struct CrewPolicyRead {
    /// The exact saved policy value, preserving an unsupported/unknown version or mode and
    /// `None` for a legacy profile that never stored one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub saved_policy: Option<CrewExecutionPolicy>,
    /// The policy this build actually runs: a known `finite` or `continuous` version.
    pub effective_policy: CrewExecutionPolicy,
    /// True only when a saved policy is present but unsupported, so the effective policy fell
    /// back to finite. Missing/legacy and supported saved policies are not fallbacks.
    pub fallback: bool,
    /// The effective saved per-task turn window; not a sentinel and never inferred from usage.
    pub turn_budget: u32,
    /// Effective consecutive Chief-of-Staff wake ceiling (explicit positive value, else the
    /// legacy effective cap, else the default).
    pub chief_wake_ceiling: u32,
}
}

impl ProjectCrewProfile {
    /// Projects the read-only policy fields from this profile. Unknown saved values are
    /// preserved exactly; only `effective_policy` fails safe to finite.
    pub fn policy_read(&self) -> CrewPolicyRead {
        CrewPolicyRead {
            saved_policy: self.execution_policy.clone(),
            effective_policy: self.effective_execution_policy(),
            fallback: self
                .execution_policy
                .as_ref()
                .is_some_and(|policy| !policy.is_supported()),
            turn_budget: self.turn_budget,
            chief_wake_ceiling: self.effective_chief_wake_ceiling(),
        }
    }
}

wire! {
/// Result of `SetupProber`: a proposed profile in `proposed` state plus detected facts.
pub struct SetupProbeProposal {
    pub profile: ProjectCrewProfile,
    #[serde(default)]
    pub available_providers: Vec<String>,
    #[serde(default)]
    pub detected_stack: Vec<String>,
    #[serde(default)]
    pub detected_checks: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}
}

// ---- Read-only goal status and closed stop/pause codes (Order 5 P0) ----

wire_enum! {
/// Closed stop/pause causes the read model can honestly distinguish. Unknown is represented by
/// `None`, never a fabricated human stop or generic code.
pub enum CrewStopCode {
    TurnBudget,
    RepeatedFailure,
    UnacknowledgedStall,
    WriteOutcomeUnknown,
    Stalled,
    StoppedByYou,
    RestartInterrupted,
    /// Reserved for a later checkpoint-status read; P0 never emits it (unknown stays `None`).
    PausedForOwner,
    Failed,
    Stopped,
    WakeCeilingReached,
    NoProgressAfterCorrectiveTurn,
    InvalidPlan,
    AttemptBudgetExhausted,
    StaleWait,
    MissingWakeCondition,
}
}

wire! {
/// Read-only goal state with closed pause/stop codes where the stored facts distinguish them.
/// The free-text `CrewGoal.summary`/attempt evidence remains the authoritative detail; a code is
/// `None` when the read cannot classify it honestly.
pub struct CrewGoalStatusRead {
    /// The stored goal state (`planning` | `plan_failed` | `exhausted` | `active` | `paused`
    /// | `stopped` | `completed`).
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub pause_code: Option<CrewStopCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub stop_code: Option<CrewStopCode>,
}
}

#[cfg(test)]
mod tests;
