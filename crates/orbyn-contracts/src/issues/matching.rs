//! Wire types for on-demand issue matching (`GET /api/issues/matches` and local dismissal).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{IssueKey, IssueListFailure, IssueSummary};

wire_enum! {
/// How strongly concrete signals link a candidate issue to the source issue.
pub enum IssueMatchConfidence {
    High,
    Medium,
    Weak,
}
}

wire_enum! {
/// Kind of extracted signal contributing to a match score.
pub enum IssueMatchSignalKind {
    ErrorIdentifier,
    Component,
    Version,
    ReproSteps,
    Lexical,
}
}

wire! {
/// One short, bounded match reason derived from untrusted tracker text. Never carries raw tracker bodies.
pub struct IssueMatchSignal {
    pub kind: IssueMatchSignalKind,
    pub label: String,
    pub evidence: String,
}
}

wire! {
/// One candidate issue ranked against the source issue.
pub struct IssueMatchCandidate {
    pub issue: IssueSummary,
    pub confidence: IssueMatchConfidence,
    pub score: u32,
    pub reasons: Vec<IssueMatchSignal>,
    pub conflicts: Vec<String>,
    pub linked_threads: Vec<String>,
}
}

wire_enum! {
/// Whether every candidate read needed for matching answered.
pub enum IssueMatchCoverageStatus {
    Complete,
    Partial,
}
}

wire! {
/// Coverage metadata for a matching check so partial reads are never mistaken for complete ones.
pub struct IssueMatchCoverage {
    pub status: IssueMatchCoverageStatus,
    pub candidates_examined: u32,
    pub failed: Vec<IssueListFailure>,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub note: Option<String>,
}
}

wire! {
/// Answer of `GET /api/issues/matches` for one source issue.
pub struct IssueMatchResult {
    pub source: IssueKey,
    pub source_updated_at: String,
    pub checked_at: String,
    pub candidates: Vec<IssueMatchCandidate>,
    pub dismissed_count: u32,
    pub missing_details: Vec<String>,
    pub coverage: IssueMatchCoverage,
}
}

wire! {
/// Local-only dismissal/undismissal request for a `(source, candidate)` issue pair.
pub struct DismissIssueMatch {
    pub source: IssueKey,
    pub candidate: IssueKey,
}
}
