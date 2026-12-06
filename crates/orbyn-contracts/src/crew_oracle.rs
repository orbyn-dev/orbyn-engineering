//! Independent oracle settings, tool availability, and read-only run reports (Crew Preview).
//! Default is Off (`enabled: false`). Counts are mutants or checks, never money.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// How the independent oracle verifies a task's changes.
pub enum OracleRunnerKind {
    SecondEngine,
    MutationRunner,
}
}

wire_enum! {
/// Outcome of one independent oracle run.
pub enum OracleRunStatus {
    Passed,
    Failed,
    NotInstalled,
    NotMeasured,
    Stopped,
    Running,
    Skipped,
}
}

wire_enum! {
/// Whether a configured or language-matched oracle tool is installed on this machine.
pub enum OracleToolAvailability {
    Installed,
    NotInstalled,
    Unsupported,
}
}

wire_enum! {
/// How the oracle's author stands against the task's builder.
pub enum OracleIndependence {
    AnotherVendor,
    SameVendor,
    SameEngine,
    NoSecondEngine,
}
}

wire! {
/// Tool availability for one project language or configured command.
pub struct OracleToolStatus {
    pub language: String,
    pub tool_name: String,
    pub status: OracleToolAvailability,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub version: Option<String>,
    /// Neutral status message (`"Oracle tool not installed"` when missing).
    pub message: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub setup_hint: Option<String>,
}
}

wire! {
/// One engine on this machine that can be selected as an independent oracle author.
pub struct OracleEngineOption {
    pub id: String,
    pub name: String,
    pub family: String,
    pub signed_in: bool,
    pub installed: bool,
}
}

wire! {
/// `GET /api/crew/oracle?project=`: per-project independent oracle settings and readiness.
pub struct OracleState {
    pub project: String,
    /// Opt-in per-project switch. Default `false` (`Off`).
    pub enabled: bool,
    pub runner_kind: OracleRunnerKind,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub engine_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tool_command: Option<String>,
    /// Whether surviving mutants or oracle failures block merge when the area is on `Full` or `On`.
    pub gate_enabled: bool,
    pub rounds: u8,
    pub settings_saved: bool,
    /// Neutral human status (`"Off"`, `"Oracle tool not installed"`, `"On · Gating"`, `"On · Report only"`).
    pub status_label: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub setup_hint: Option<String>,
    pub tools: Vec<OracleToolStatus>,
    pub available_engines: Vec<OracleEngineOption>,
}
}

wire! {
/// `POST /api/crew/oracle/settings`: save per-project independent oracle settings.
#[serde(deny_unknown_fields)]
pub struct OracleSettingsInput {
    pub project: String,
    pub enabled: bool,
    pub runner_kind: OracleRunnerKind,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub engine_id: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tool_command: Option<String>,
    pub gate_enabled: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub rounds: Option<u8>,
}
}

wire! {
/// One mutant that survived the oracle's checks.
pub struct OracleMutantSurvivor {
    pub id: String,
    pub file: String,
    pub line: u32,
    pub change: String,
}
}

wire! {
/// One check in the oracle's answer key and how many mutants it killed.
pub struct OracleCheckKill {
    pub id: String,
    pub text: String,
    pub file: String,
    pub killed: u32,
}
}

wire! {
/// One read-only independent oracle run and its verdict.
pub struct OracleRun {
    pub id: String,
    pub project: String,
    pub task_id: String,
    pub commit: String,
    pub runner_kind: OracleRunnerKind,
    pub status: OracleRunStatus,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tool_name: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub tool_version: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub author_engine: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub author_family: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub author_model: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub builder_engine: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub builder_family: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub builder_model: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub independence: Option<OracleIndependence>,
    pub made: u32,
    pub killed: u32,
    pub survived: u32,
    pub round: u8,
    pub max_rounds: u8,
    pub summary: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub setup_hint: Option<String>,
    pub survivors: Vec<OracleMutantSurvivor>,
    pub checks: Vec<OracleCheckKill>,
    pub blocks_merge: bool,
    #[ts(type = "number")]
    pub created_unix: i64,
    #[serde(default)]
    #[ts(type = "number | null", optional)]
    pub finished_unix: Option<i64>,
}
}

wire! {
/// Count of oracle keys authored by one engine in the report window.
pub struct OracleAuthorSummary {
    pub engine: String,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub model: Option<String>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub family: Option<String>,
    pub runs: u32,
}
}

wire! {
/// Mutation gate counts by language in the report window.
pub struct OracleLanguageSummary {
    pub language: String,
    pub tool_name: String,
    pub gates: u32,
    pub made: u32,
    pub killed: u32,
    pub not_measured: u32,
}
}

wire! {
/// `GET /api/crew/oracle/report?project=&days=`: project-wide oracle report and recent runs.
pub struct OracleReportResponse {
    pub project: String,
    pub window_days: u32,
    pub enabled: bool,
    pub gate_enabled: bool,
    pub total_runs: u32,
    pub independent_runs: u32,
    pub passed: u32,
    pub failed: u32,
    pub not_installed: u32,
    pub not_measured: u32,
    pub stopped: u32,
    pub by_author: Vec<OracleAuthorSummary>,
    pub by_language: Vec<OracleLanguageSummary>,
    pub recent: Vec<OracleRun>,
}
}

wire! {
/// `GET /api/crew/oracle/tasks/{id}`: oracle runs for one task.
pub struct OracleTaskReport {
    pub project: String,
    pub task_id: String,
    pub enabled: bool,
    pub gate_enabled: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub latest: Option<OracleRun>,
    pub runs: Vec<OracleRun>,
}
}
