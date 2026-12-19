//! Diagnostics, storage, cleanup and service information.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::{EnvironmentTheme, ReleaseChannel};

wire! {
pub struct DatabaseStorage {
    pub bytes: u64,
    pub reclaimable_bytes: u64,
    /// Reclaimable space has reached 1 GiB.
    pub repair_suggested: bool,
}
}

wire! {
pub struct Diagnostics {
    pub version: String,
    pub pid: u32,
    pub active_runs: usize,
    pub terminals: usize,
    pub database: DatabaseStorage,
    /// This service and everything it started, by process id.
    pub processes: Vec<ServiceProcess>,
    /// Oldest first, one sample a minute, in memory.
    pub history: Vec<ResourceSample>,
    /// Warnings and errors since the service started, newest first.
    pub events: Vec<ServiceEvent>,
}
}

wire! {
pub struct ServiceProcess {
    pub pid: u32,
    pub parent: Option<u32>,
    pub name: String,
    #[ts(type = "number")]
    pub memory_bytes: u64,
    #[ts(type = "number")]
    pub running_seconds: u64,
    /// Start time in seconds since the epoch, as sysinfo reports it.
    #[ts(type = "number")]
    pub started: u64,
    /// Seconds since this service paused it; null while it runs.
    #[ts(type = "number | null")]
    pub paused_seconds: Option<u64>,
}
}

wire! {
pub struct ResourceSample {
    pub at: String,
    #[ts(type = "number")]
    pub memory_bytes: u64,
    pub processes: usize,
}
}

wire! {
pub struct ServiceEvent {
    pub at: String,
    pub level: String,
    pub target: String,
    pub message: String,
}
}

wire! {
/// This machine's memory and load, read now; nothing is stored.
pub struct HostResources {
    #[ts(type = "number")]
    pub total_memory_bytes: u64,
    #[ts(type = "number")]
    pub used_memory_bytes: u64,
    #[ts(type = "number")]
    pub available_memory_bytes: u64,
    #[ts(type = "number")]
    pub total_swap_bytes: u64,
    #[ts(type = "number")]
    pub used_swap_bytes: u64,
    pub cpu_count: usize,
    /// Load averages over 1, 5 and 15 minutes; absent on Windows, which has no such measure.
    pub load_one: Option<f64>,
    pub load_five: Option<f64>,
    pub load_fifteen: Option<f64>,
    #[ts(type = "number")]
    pub uptime_seconds: u64,
}
}

wire! {
pub struct ProcessResourceSample {
    pub at: String,
    #[ts(type = "number")]
    pub memory_bytes: u64,
}
}

wire! {
/// One process this service started, with the samples taken while it ran.
pub struct ProcessResourceSeries {
    pub pid: u32,
    pub name: String,
    /// Oldest first, one sample a minute, in memory.
    pub samples: Vec<ProcessResourceSample>,
}
}

wire! {
pub struct ProcessResourceHistory {
    /// Only processes still running; a process that ended drops out.
    pub processes: Vec<ProcessResourceSeries>,
}
}

wire! {
/// One attempt to send a batch to the person's own collector.
pub struct TelemetryExportAttempt {
    pub at: String,
    /// `logs`, `metrics` or `traces`.
    pub signal: String,
    pub accepted: bool,
    /// Records in the batch; one for a metrics sample.
    pub records: usize,
}
}

wire! {
pub struct ResourceTelemetryHistory {
    /// An exporter is running: an endpoint was saved when the service started.
    pub active: bool,
    /// Newest first, in memory since the service started.
    pub attempts: Vec<TelemetryExportAttempt>,
}
}

wire! {
pub struct TraceSpanSummary {
    pub name: String,
    pub count: usize,
    pub per_minute: Option<f64>,
    pub p50_ms: f64,
    pub p90_ms: f64,
    pub max_ms: f64,
    pub interrupted: usize,
    pub failed: usize,
}
}

wire! {
/// Timings of this service's own operations, summarised from its local trace files.
pub struct TraceDiagnostics {
    pub span_count: usize,
    pub skipped_lines: usize,
    #[ts(type = "number | null")]
    pub first_end_ms: Option<u64>,
    #[ts(type = "number | null")]
    pub last_end_ms: Option<u64>,
    pub spans: Vec<TraceSpanSummary>,
}
}

wire! {
pub struct RecentRequest {
    pub name: String,
    pub duration_ms: f64,
    /// RFC 3339 UTC.
    pub ended_at: String,
    /// `succeeded`, `failed` or `interrupted`.
    pub outcome: String,
}
}

wire! {
pub struct RecentRequests {
    pub requests: Vec<RecentRequest>,
}
}

wire! {
pub struct OtlpCheck {
    pub url: String,
}
}

wire! {
pub struct OtlpResult {
    pub ok: bool,
    pub status: Option<u16>,
    pub message: Option<String>,
}
}

wire! {
/// The project that owns a worktree a cleanup names.
pub struct CleanupProject {
    pub id: String,
    pub name: String,
}
}

wire_enum! {
/// Why a cleanup entry that is not eligible stays.
pub enum CleanupHeldBy {
    /// Uncommitted work, or it changed while being checked.
    Changes,
    /// Another live thread uses the folder.
    Thread,
}
}

wire! {
pub struct CleanupEntry {
    /// `worktree`, `artifact` or `log`.
    pub kind: String,
    pub path: String,
    pub removed: bool,
    pub reason: String,
    /// A run now would remove it. False for one the rules name but cannot touch, such as
    /// a worktree with uncommitted work or another live thread in it.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub eligible: bool,
    /// Its size, measured only by a preview.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bytes: Option<u64>,
    /// The project that owns the worktree. Absent for artifact and log entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project: Option<CleanupProject>,
    /// Why an entry that is not eligible stays: `changes` (uncommitted work, or it changed
    /// while being checked) or `thread` (another live thread uses the folder). Absent for
    /// an eligible entry and for artifact and log entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub held_by: Option<CleanupHeldBy>,
}
}

wire! {
pub struct CleanupGroup {
    /// `worktree`, `artifact` or `log`.
    pub kind: String,
    /// What a run now would remove.
    pub count: u64,
    pub bytes: u64,
    /// Named by the rules but kept: uncommitted work, or in use.
    pub held: u64,
    /// How many of `held` are kept because another live thread uses the folder; the rest
    /// have uncommitted work. `held` stays the total for older clients.
    #[serde(default)]
    pub held_in_use: u64,
}
}

wire! {
/// What Delete now, or Delete settled worktrees, would remove if run this moment.
/// Nothing is changed to produce it.
pub struct CleanupPreview {
    pub groups: Vec<CleanupGroup>,
    pub count: u64,
    pub bytes: u64,
    /// A worktree was too large to measure in full, so `bytes` is a floor.
    pub partial: bool,
    pub entries: Vec<CleanupEntry>,
}
}

wire! {
pub struct CleanupReport {
    pub dry_run: bool,
    pub ran_at: String,
    pub entries: Vec<CleanupEntry>,
}
}

wire! {
pub struct ApiError {
    pub code: String,
    pub message: String,
    /// Structured context; `already_decided` carries the existing `Approval`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<Value>,
}
}

wire! {
/// The opening message for a triage thread, built by the running service.
pub struct TriagePlaybook {
    pub prompt: String,
    /// The source tree for this build, for reading, never fetched by Orbyn.
    pub source_url: String,
    /// False when the build named no revision and the link is the main branch.
    pub source_exact: bool,
}
}

wire! {
pub struct ServerInfo {
    pub version: String,
    pub remote: bool,
    pub platform: String,
    pub environment_label: String,
    /// The theme this environment publishes, applied once by each viewer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub environment_theme: Option<EnvironmentTheme>,
    /// `dev` for a debug build, `nightly` for a build made with
    /// `ORBYN_CHANNEL=nightly`, otherwise `stable`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub channel: Option<ReleaseChannel>,
    /// `environment_icon`: `laptop`, `desktop`, `tower` or `server`; absent is the plain monitor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub environment_icon: Option<String>,
    /// Set when this service start moved an existing database to a newer schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub database_upgrade: Option<DatabaseUpgrade>,
    /// Name of the old database file when this start quarantined a corrupt one
    /// (`PRAGMA quick_check(1)` failed) and created a fresh database beside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub database_quarantine: Option<String>,
    /// `true` when this service runs with Crew Preview on (`ORBYN_CREW_PREVIEW`, on by default; `=0` or `=false`
    /// opts out). Absent means off. It is read-only here: the flag is set by the service's own start, never by a request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub crew_preview: Option<bool>,
    /// The version of the one-stream-per-window route (`GET /api/stream`), when this service has it. Absent: only the separate
    /// event streams exist, and a client keeps using them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stream: Option<u8>,
}
}

wire! {
/// The schema versions a service start moved the database between.
pub struct DatabaseUpgrade {
    #[ts(type = "number")]
    pub from: i64,
    #[ts(type = "number")]
    pub to: i64,
}
}
