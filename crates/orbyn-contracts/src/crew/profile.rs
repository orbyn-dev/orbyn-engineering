//! Crew global defaults, per-project Crew profile (Region A), and SetupProber proposal wire types.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Default maximum spawn depth for Crew Task Leads (`StrictDepthOne`).
pub const CREW_MAX_DEPTH: u8 = 1;
/// Default parallel bot concurrency limit.
pub const DEFAULT_MAX_PARALLEL_BOTS: u32 = 4;
/// Default per-task turn budget.
pub const DEFAULT_TURN_BUDGET: u32 = 20;
/// Default consecutive automatic Chief-of-Staff wake ceiling.
pub const DEFAULT_CHIEF_WAKE_CEILING: u32 = 20;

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
    /// Returns a fresh `Unconfigured` profile for `project_id`.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_persisted_before_work_mode_reads_as_isolated() {
        let profile: ProjectCrewProfile =
            serde_json::from_str(r#"{"project_id":"proj-1"}"#).unwrap();
        assert_eq!(profile.work_mode, CrewWorkMode::Isolated);
    }

    #[test]
    fn work_mode_round_trips_on_the_wire() {
        let profile = ProjectCrewProfile {
            work_mode: CrewWorkMode::Parallel,
            ..ProjectCrewProfile::unconfigured("proj-1")
        };
        let json = serde_json::to_string(&profile).unwrap();
        assert!(json.contains(r#""work_mode":"parallel""#), "{json}");
        let parsed: ProjectCrewProfile = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.work_mode, CrewWorkMode::Parallel);
        assert_eq!(parsed, profile);
    }

    #[test]
    fn chief_wake_ceiling_is_independent_and_legacy_profiles_resolve_from_the_old_effective_cap() {
        let unconfigured = ProjectCrewProfile::unconfigured("proj-1");
        assert_eq!(
            unconfigured.chief_wake_ceiling,
            Some(DEFAULT_CHIEF_WAKE_CEILING)
        );
        assert_eq!(unconfigured.effective_chief_wake_ceiling(), 20);
        assert_eq!(DEFAULT_CHIEF_WAKE_CEILING, 20);

        let legacy: ProjectCrewProfile =
            serde_json::from_str(r#"{"project_id":"proj-1","turn_budget":40}"#).unwrap();
        assert_eq!(legacy.chief_wake_ceiling, None);
        assert_eq!(legacy.effective_chief_wake_ceiling(), 40);

        let legacy_zero: ProjectCrewProfile =
            serde_json::from_str(r#"{"project_id":"proj-1","turn_budget":0}"#).unwrap();
        assert_eq!(
            legacy_zero.effective_chief_wake_ceiling(),
            DEFAULT_CHIEF_WAKE_CEILING
        );

        let legacy_absent: ProjectCrewProfile =
            serde_json::from_str(r#"{"project_id":"proj-1"}"#).unwrap();
        assert_eq!(legacy_absent.turn_budget, DEFAULT_TURN_BUDGET);
        assert_eq!(
            legacy_absent.effective_chief_wake_ceiling(),
            DEFAULT_CHIEF_WAKE_CEILING
        );

        let explicit: ProjectCrewProfile = serde_json::from_str(
            r#"{"project_id":"proj-1","turn_budget":40,"chief_wake_ceiling":30}"#,
        )
        .unwrap();
        assert_eq!(explicit.chief_wake_ceiling, Some(30));
        assert_eq!(explicit.effective_chief_wake_ceiling(), 30);

        let explicit_zero: ProjectCrewProfile = serde_json::from_str(
            r#"{"project_id":"proj-1","turn_budget":40,"chief_wake_ceiling":0}"#,
        )
        .unwrap();
        assert_eq!(explicit_zero.effective_chief_wake_ceiling(), 40);

        let legacy_wire = serde_json::to_string(&ProjectCrewProfile {
            chief_wake_ceiling: None,
            ..ProjectCrewProfile::unconfigured("proj-1")
        })
        .unwrap();
        assert!(!legacy_wire.contains("chief_wake_ceiling"), "{legacy_wire}");
    }

    #[test]
    fn bot_face_style_wire_names_and_legacy_defaults() {
        let expected = [
            (BotFaceStyle::Mochi, r#""mochi""#),
            (BotFaceStyle::BabyBoss, r#""baby_boss""#),
            (BotFaceStyle::PeekABoo, r#""peek_a_boo""#),
            (BotFaceStyle::CapBaby, r#""cap_baby""#),
            (BotFaceStyle::CoffeeHoodie, r#""coffee_hoodie""#),
            (BotFaceStyle::Doodle, r#""doodle""#),
            (BotFaceStyle::Pixel, r#""pixel""#),
            (BotFaceStyle::Ahoge, r#""ahoge""#),
        ];
        for (style, wire) in expected {
            assert_eq!(serde_json::to_string(&style).unwrap(), wire);
            assert_eq!(serde_json::from_str::<BotFaceStyle>(wire).unwrap(), style);
        }

        let legacy_bot: CrewBotConfig =
            serde_json::from_str(r#"{"id":"builder","name":"Builder","provider":"codex"}"#)
                .unwrap();
        assert_eq!(legacy_bot.face_style, BotFaceStyle::Mochi);

        let legacy_settings: CrewGlobalSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy_settings.default_face_style, BotFaceStyle::Mochi);
    }
}
