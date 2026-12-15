//! Local-only semantic VCS analysis contracts (`sem`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire_enum! {
/// Where the local `sem` binary was resolved from.
pub enum SemBinarySource {
    Bundled,
    EnvOverride,
    Path,
    Unavailable,
}
}

wire! {
/// Availability and provenance of the local `sem` CLI.
pub struct SemStatus {
    pub available: bool,
    pub version: Option<String>,
    pub source: SemBinarySource,
    pub local_only: bool,
    pub pinned_version: String,
    pub pinned_commit: String,
    pub reason: Option<String>,
}
}

wire_enum! {
/// Structural change classification reported by `sem`.
pub enum SemChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Moved,
    Reordered,
    Unknown,
}
}

wire! {
/// One semantic entity change from `sem diff` or `sem certify`.
pub struct SemDiffChange {
    pub entity_id: String,
    pub change_type: SemChangeKind,
    pub entity_type: String,
    pub entity_name: String,
    pub file_path: String,
    pub old_file_path: Option<String>,
    pub old_entity_name: Option<String>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    pub old_start_line: Option<u32>,
    pub old_end_line: Option<u32>,
    pub structural_change: Option<bool>,
}
}

wire! {
/// Entity counts across a semantic diff or certification range.
#[derive(Default)]
pub struct SemDiffSummary {
    pub file_count: u32,
    pub added: u32,
    pub modified: u32,
    pub deleted: u32,
    pub renamed: u32,
    pub moved: u32,
    pub reordered: u32,
    pub total: u32,
}
}

wire! {
/// Result of `sem diff --json`.
pub struct SemDiffResponse {
    pub available: bool,
    pub local_only: bool,
    pub version: Option<String>,
    pub range: Option<String>,
    pub staged: bool,
    pub summary: SemDiffSummary,
    pub changes: Vec<SemDiffChange>,
    pub fallback_reason: Option<String>,
}
}

wire! {
/// A code entity or test referenced by `sem impact`, `sem certify`, or `sem find`.
pub struct SemEntityRef {
    pub entity_id: Option<String>,
    pub entity_type: String,
    pub name: String,
    pub file_path: String,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
}
}

wire! {
/// Result of `sem impact --json`.
pub struct SemImpactResponse {
    pub available: bool,
    pub local_only: bool,
    pub version: Option<String>,
    pub target: String,
    pub tests_only: bool,
    pub affected_entities: Vec<SemEntityRef>,
    pub affected_tests: Vec<SemEntityRef>,
    pub affected_files: Vec<String>,
    pub fallback_reason: Option<String>,
}
}

wire! {
/// Result of `sem certify --json`.
pub struct SemCertifyResponse {
    pub available: bool,
    pub local_only: bool,
    pub version: Option<String>,
    pub range: String,
    pub summary: SemDiffSummary,
    pub changed_entities: Vec<SemDiffChange>,
    pub untouched_callers: Vec<SemEntityRef>,
    pub affected_tests: Vec<String>,
    pub no_test_reaches: bool,
    pub limits: Option<String>,
    pub fallback_reason: Option<String>,
}
}

wire! {
/// One entity match from `sem find --json`, with optional related callers/refs.
pub struct SemFindMatch {
    pub entity_id: String,
    pub entity_type: String,
    pub name: String,
    pub file_path: String,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    pub related: Vec<SemEntityRef>,
}
}

wire! {
/// Result of `sem find --json`.
pub struct SemFindResponse {
    pub available: bool,
    pub local_only: bool,
    pub version: Option<String>,
    pub query: String,
    pub matches: Vec<SemFindMatch>,
    pub fallback_reason: Option<String>,
}
}
