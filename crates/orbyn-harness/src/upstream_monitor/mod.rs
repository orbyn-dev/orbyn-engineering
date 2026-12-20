//! Pure upstream harness register parser, drift evaluator, and review-record renderer.
//!
//! Zero network, OS, or process dependencies. This module never executes upstream code,
//! never imports upstream files, and never advances reviewed commit pins automatically.

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

mod render;
pub use render::render_review_record;

/// The four required upstream references tracked in `crates/orbyn-harness/UPSTREAM.md`.
pub const REQUIRED_UPSTREAMS: [&str; 4] =
    ["Pi runtime", "PI Desktop", "DeepSeek Harness", "OpenCode"];

/// A single pinned upstream reference parsed from `crates/orbyn-harness/UPSTREAM.md`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamEntry {
    pub name: String,
    pub repo_slug: String,
    pub source_url: String,
    pub pinned_license: String,
    pub reviewed_commit: String,
    pub next_comparison: String,
}

/// Errors produced when parsing `crates/orbyn-harness/UPSTREAM.md` or snapshot inputs.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MonitorError {
    #[error("upstream register table not found in markdown")]
    MissingTable,
    #[error("malformed upstream table row at line {line}: {reason}")]
    MalformedRow { line: usize, reason: String },
    #[error("invalid GitHub repository URL for `{name}`: `{url}`")]
    InvalidRepoUrl { name: String, url: String },
    #[error("invalid 40-char hex commit SHA for `{name}`: `{sha}`")]
    InvalidCommitSha { name: String, sha: String },
    #[error("duplicate upstream entry `{0}`")]
    DuplicateUpstream(String),
    #[error("missing required upstream `{0}` in register")]
    MissingRequiredUpstream(String),
    #[error("invalid upstream snapshot: {0}")]
    InvalidSnapshot(String),
}

/// Observed state of an upstream repository returned by an [`UpstreamSourceClient`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedUpstream {
    pub observed_commit: String,
    pub default_branch: String,
    pub observed_license: Option<String>,
    pub latest_release_tag: Option<String>,
    pub ahead_by: u64,
    #[serde(default)]
    pub changed_paths: Vec<String>,
    #[serde(default)]
    pub truncated_pagination: bool,
}

/// Failure modes surfaced per upstream without aborting sibling upstream checks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum FetchFailure {
    RateLimited { retry_after_secs: Option<u64> },
    MissingRef(String),
    ApiError { status: u16, message: String },
    NetworkError(String),
}

/// Evaluated status for a single upstream entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum UpstreamCheckStatus {
    Unchanged,
    Changed {
        commits_ahead: u64,
        changed_paths: Vec<String>,
        release_changed: bool,
        license_changed: bool,
    },
    Failed(FetchFailure),
}

/// Deduplication state keyed by `repo_slug -> last_alerted_commit`.
///
/// Repeated monitor runs against the same `(repo_slug, observed_commit)` pair produce
/// `alert_required = false` so the workflow updates one review record rather than spamming issues.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeduplicationState {
    #[serde(default)]
    pub last_alerted_commits: BTreeMap<String, String>,
    #[serde(default)]
    pub last_observed_releases: BTreeMap<String, String>,
    #[serde(default)]
    pub last_alerted_licenses: BTreeMap<String, Option<String>>,
}

impl DeduplicationState {
    /// Returns the last alerted commit SHA recorded for `repo_slug`, if any.
    pub fn last_alerted_commit(&self, repo_slug: &str) -> Option<&str> {
        self.last_alerted_commits.get(repo_slug).map(String::as_str)
    }

    /// Records an alerted commit SHA for `repo_slug`.
    pub fn record_alert(&mut self, repo_slug: impl Into<String>, commit: impl Into<String>) {
        self.last_alerted_commits
            .insert(repo_slug.into(), commit.into());
    }
}

/// Result of checking one upstream entry during a monitor pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamCheckResult {
    pub entry: UpstreamEntry,
    pub observed: Option<ObservedUpstream>,
    pub status: UpstreamCheckStatus,
    pub already_alerted: bool,
    pub alert_required: bool,
}

/// Aggregated result of checking all registered upstreams in one pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorReport {
    pub results: Vec<UpstreamCheckResult>,
    pub next_state: DeduplicationState,
    pub alert_required: bool,
    pub has_failures: bool,
    pub license_drift_detected: bool,
}

/// Read-only upstream query interface.
#[async_trait]
pub trait UpstreamSourceClient: Send + Sync {
    async fn fetch_head_and_compare(
        &self,
        entry: &UpstreamEntry,
    ) -> Result<ObservedUpstream, FetchFailure>;
}

/// Serializable snapshot format produced by read-only fetchers and offline fixtures.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpstreamSnapshot {
    #[serde(default)]
    pub generated_at: Option<String>,
    pub entries: BTreeMap<String, SnapshotEntry>,
}

/// Single upstream observation or fetch failure inside an [`UpstreamSnapshot`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SnapshotEntry {
    Ok { observed: ObservedUpstream },
    Err { failure: FetchFailure },
}

/// Pure in-memory [`UpstreamSourceClient`] backed by an [`UpstreamSnapshot`].
#[derive(Clone, Debug)]
pub struct SnapshotSourceClient {
    snapshot: UpstreamSnapshot,
}

impl SnapshotSourceClient {
    pub fn new(snapshot: UpstreamSnapshot) -> Self {
        Self { snapshot }
    }
}

#[async_trait]
impl UpstreamSourceClient for SnapshotSourceClient {
    async fn fetch_head_and_compare(
        &self,
        entry: &UpstreamEntry,
    ) -> Result<ObservedUpstream, FetchFailure> {
        match self.snapshot.entries.get(&entry.repo_slug) {
            Some(SnapshotEntry::Ok { observed }) => Ok(observed.clone()),
            Some(SnapshotEntry::Err { failure }) => Err(failure.clone()),
            None => Err(FetchFailure::MissingRef(format!(
                "snapshot contains no entry for `{}`",
                entry.repo_slug
            ))),
        }
    }
}

/// Parses `crates/orbyn-harness/UPSTREAM.md` and fails closed unless all four required
/// upstreams are present with valid GitHub URLs and 40-character hex commit SHAs.
pub fn parse_upstream_register(markdown: &str) -> Result<Vec<UpstreamEntry>, MonitorError> {
    let mut entries = Vec::new();
    let mut seen_names = BTreeSet::new();
    let mut seen_repos = BTreeSet::new();
    let mut in_table = false;
    let mut saw_separator = false;

    for (idx, raw_line) in markdown.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if !trimmed.starts_with('|') {
            if in_table && saw_separator {
                break;
            }
            continue;
        }

        let cells = split_markdown_row(trimmed);
        if cells.len() < 5 {
            return Err(MonitorError::MalformedRow {
                line: line_no,
                reason: format!("expected 5 columns, found {}", cells.len()),
            });
        }

        if !in_table {
            if cells[0].eq_ignore_ascii_case("Reference")
                && cells[1].eq_ignore_ascii_case("Repository")
            {
                in_table = true;
            }
            continue;
        }

        if !saw_separator {
            if is_separator_row(&cells) {
                saw_separator = true;
                continue;
            }
            return Err(MonitorError::MalformedRow {
                line: line_no,
                reason: "expected markdown table separator row".to_owned(),
            });
        }

        let name = normalize_reference_name(&cells[0]);
        if name.is_empty() {
            return Err(MonitorError::MalformedRow {
                line: line_no,
                reason: "empty upstream reference name".to_owned(),
            });
        }

        let source_url = strip_backticks(&cells[1]).to_owned();
        let repo_slug =
            parse_github_repo_slug(&source_url).ok_or_else(|| MonitorError::InvalidRepoUrl {
                name: name.clone(),
                url: source_url.clone(),
            })?;

        let pinned_license = strip_backticks(&cells[2]).to_owned();
        if pinned_license.is_empty() {
            return Err(MonitorError::MalformedRow {
                line: line_no,
                reason: format!("empty license for `{name}`"),
            });
        }

        let raw_sha = strip_backticks(&cells[3]);
        if !is_valid_commit_sha(raw_sha) {
            return Err(MonitorError::InvalidCommitSha {
                name: name.clone(),
                sha: raw_sha.to_owned(),
            });
        }
        let reviewed_commit = raw_sha.to_ascii_lowercase();
        let next_comparison = cells[4].trim().to_owned();

        if !seen_names.insert(name.clone()) {
            return Err(MonitorError::DuplicateUpstream(name));
        }
        if !seen_repos.insert(repo_slug.clone()) {
            return Err(MonitorError::DuplicateUpstream(repo_slug));
        }

        entries.push(UpstreamEntry {
            name,
            repo_slug,
            source_url,
            pinned_license,
            reviewed_commit,
            next_comparison,
        });
    }

    if !in_table || !saw_separator {
        return Err(MonitorError::MissingTable);
    }

    for required in REQUIRED_UPSTREAMS {
        if !seen_names.contains(required) {
            return Err(MonitorError::MissingRequiredUpstream(required.to_owned()));
        }
    }

    Ok(entries)
}

/// Runs a read-only monitor pass across all registered upstreams independently.
///
/// A fetch failure on one upstream never aborts checking the remaining upstreams.
pub async fn run_monitor_pass<C: UpstreamSourceClient + ?Sized>(
    entries: &[UpstreamEntry],
    client: &C,
    prior_state: &DeduplicationState,
) -> MonitorReport {
    let mut results = Vec::with_capacity(entries.len());
    let mut next_state = prior_state.clone();
    let mut alert_required = false;
    let mut has_failures = false;
    let mut license_drift_detected = false;

    for entry in entries {
        match client.fetch_head_and_compare(entry).await {
            Ok(observed) => {
                let license_changed = observed
                    .observed_license
                    .as_deref()
                    .is_some_and(|obs| !obs.eq_ignore_ascii_case(&entry.pinned_license));

                let commit_changed = !observed
                    .observed_commit
                    .eq_ignore_ascii_case(&entry.reviewed_commit);

                let release_changed = match (
                    prior_state.last_observed_releases.get(&entry.repo_slug),
                    observed.latest_release_tag.as_deref(),
                ) {
                    (Some(prev), Some(curr)) => prev != curr,
                    (Some(_), None) => false,
                    (None, Some(_)) => commit_changed,
                    (None, None) => false,
                };

                if let Some(tag) = observed.latest_release_tag.as_ref() {
                    next_state
                        .last_observed_releases
                        .insert(entry.repo_slug.clone(), tag.clone());
                }

                if commit_changed || license_changed || release_changed {
                    let same_alerted_commit = prior_state
                        .last_alerted_commit(&entry.repo_slug)
                        .is_some_and(|prev| prev.eq_ignore_ascii_case(&observed.observed_commit));
                    let same_alerted_license = !license_changed
                        || prior_state
                            .last_alerted_licenses
                            .get(&entry.repo_slug)
                            .is_some_and(|prev| {
                                prev.as_deref() == observed.observed_license.as_deref()
                            });
                    let already_alerted =
                        same_alerted_commit && !release_changed && same_alerted_license;
                    let item_alert_required = !already_alerted;

                    next_state.record_alert(
                        entry.repo_slug.clone(),
                        observed.observed_commit.to_ascii_lowercase(),
                    );
                    next_state
                        .last_alerted_licenses
                        .insert(entry.repo_slug.clone(), observed.observed_license.clone());

                    if license_changed {
                        license_drift_detected = true;
                    }
                    if item_alert_required {
                        alert_required = true;
                    }

                    results.push(UpstreamCheckResult {
                        entry: entry.clone(),
                        status: UpstreamCheckStatus::Changed {
                            commits_ahead: observed.ahead_by,
                            changed_paths: observed.changed_paths.clone(),
                            release_changed,
                            license_changed,
                        },
                        observed: Some(observed),
                        already_alerted,
                        alert_required: item_alert_required,
                    });
                } else {
                    next_state.last_alerted_commits.remove(&entry.repo_slug);
                    next_state.last_alerted_licenses.remove(&entry.repo_slug);
                    results.push(UpstreamCheckResult {
                        entry: entry.clone(),
                        observed: Some(observed),
                        status: UpstreamCheckStatus::Unchanged,
                        already_alerted: false,
                        alert_required: false,
                    });
                }
            }
            Err(failure) => {
                has_failures = true;
                results.push(UpstreamCheckResult {
                    entry: entry.clone(),
                    observed: None,
                    status: UpstreamCheckStatus::Failed(failure),
                    already_alerted: false,
                    alert_required: false,
                });
            }
        }
    }

    MonitorReport {
        results,
        next_state,
        alert_required,
        has_failures,
        license_drift_detected,
    }
}

fn split_markdown_row(line: &str) -> Vec<String> {
    let inner = line.trim().trim_start_matches('|').trim_end_matches('|');
    inner
        .split('|')
        .map(|cell| cell.trim().to_owned())
        .collect()
}

fn is_separator_row(cells: &[String]) -> bool {
    cells.iter().all(|cell| {
        let trimmed = cell.trim();
        !trimmed.is_empty() && trimmed.chars().all(|c| c == '-' || c == ':' || c == ' ')
    })
}

fn normalize_reference_name(raw: &str) -> String {
    let before_paren = raw.split('(').next().unwrap_or(raw);
    before_paren.replace("**", "").trim().to_owned()
}

fn strip_backticks(raw: &str) -> &str {
    raw.trim().trim_matches('`').trim()
}

fn parse_github_repo_slug(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://github.com/")?
        .trim_end_matches('/');
    let mut parts = rest.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() || owner.is_empty() || repo.is_empty() {
        return None;
    }
    let valid_segment = |s: &str| {
        s != "."
            && s != ".."
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !valid_segment(owner) || !valid_segment(repo) {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}

fn is_valid_commit_sha(sha: &str) -> bool {
    sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests;
