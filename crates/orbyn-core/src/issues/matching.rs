//! On-demand issue matching engine (docs/issues.md, #6089): finds related investigations in the same
//! connected `(tracker, scope)` using deterministic, non-LLM signal extraction over bounded untrusted text.

use std::collections::HashSet;

use futures_util::future::join_all;
use orbyn_contracts::{
    DismissIssueMatch, IssueKey, IssueListFailure, IssueMatchCandidate, IssueMatchConfidence,
    IssueMatchCoverage, IssueMatchCoverageStatus, IssueMatchResult, IssueSummary, TrackerKind,
};

use super::matching_scoring::{missing_details_for, score_candidate};
use super::matching_signals::{ExtractedSignals, extract_from_detail, extract_from_summary};
use super::shared::source::MAX_SCOPE_BYTES;
use super::shared::validate::checked_id;
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::issues::{IssueQuery, StateFilter};

const MAX_CANDIDATE_POOL: usize = 50;
const MAX_DETAIL_FETCHES: usize = 20;
const MAX_RESULTS: usize = 3;

fn validate_issue_key(key: &IssueKey) -> Result<()> {
    let scope = key.scope.trim();
    if scope.is_empty() || scope.len() > MAX_SCOPE_BYTES || scope.chars().any(char::is_control) {
        return Err(CoreError::Invalid("That issue scope is not valid.".into()));
    }
    checked_id(&key.key, "issue")?;
    Ok(())
}

fn confidence_rank(c: IssueMatchConfidence) -> u8 {
    match c {
        IssueMatchConfidence::High => 3,
        IssueMatchConfidence::Medium => 2,
        IssueMatchConfidence::Weak => 1,
    }
}

fn select_detail_indices(src: &ExtractedSignals, eligible: &[IssueSummary]) -> Vec<usize> {
    if eligible.len() <= MAX_DETAIL_FETCHES {
        return (0..eligible.len()).collect();
    }
    let mut ranked: Vec<(usize, u32)> = eligible
        .iter()
        .enumerate()
        .map(|(idx, summary)| {
            let s = extract_from_summary(summary);
            let score = score_candidate(src, &s).map_or(0, |m| m.score);
            (idx, score)
        })
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let mut chosen = HashSet::new();
    let mut order = Vec::with_capacity(MAX_DETAIL_FETCHES);
    for (idx, _) in ranked.into_iter().take(12) {
        if chosen.insert(idx) {
            order.push(idx);
        }
    }
    for idx in 0..eligible.len() {
        if order.len() >= MAX_DETAIL_FETCHES {
            break;
        }
        if chosen.insert(idx) {
            order.push(idx);
        }
    }
    order
}

impl Core {
    /// Finds up to 3 related investigations for `key` on demand within the same connected `(tracker, scope)`.
    /// Never runs during list browsing, makes zero LLM calls, and surfaces read errors or partial coverage explicitly.
    pub async fn match_issues(&self, key: &IssueKey) -> Result<IssueMatchResult> {
        self.require_issues_enabled()?;
        self.require_issue_matching_enabled()?;
        validate_issue_key(key)?;
        self.require_connected(key.tracker).await?;
        self.check_issue_scope(key.tracker, &key.scope).await?;

        let target = self.issue(key).await?;
        if target.summary.tracker != key.tracker
            || target.summary.scope != key.scope
            || target.summary.key != key.key
        {
            return Err(CoreError::TrackerUnavailable(
                "The tracker returned a different issue than requested.".into(),
            ));
        }
        let source_updated_at = target.summary.updated_at.clone();
        let src_signals = extract_from_detail(&target);
        let missing_details = missing_details_for(&src_signals);

        let pool_query = IssueQuery {
            tracker: Some(key.tracker),
            state: StateFilter::All,
            limit: MAX_CANDIDATE_POOL,
            ..IssueQuery::default()
        };
        let pool = self
            .scope_issues_without_counts(key.tracker, &key.scope, &pool_query)
            .await?;

        let dismissed: HashSet<(TrackerKind, String, String)> = self
            .store
            .dismissed_issue_matches(key)?
            .into_iter()
            .map(|k| (k.tracker, k.scope, k.key))
            .collect();

        let mut dismissed_count: u32 = 0;
        let mut eligible = Vec::new();
        for cand in pool.issues.into_iter().take(MAX_CANDIDATE_POOL) {
            if cand.tracker != key.tracker || cand.scope != key.scope || cand.key == key.key {
                continue;
            }
            if dismissed.contains(&(cand.tracker, cand.scope.clone(), cand.key.clone())) {
                dismissed_count = dismissed_count.saturating_add(1);
                continue;
            }
            eligible.push(cand);
        }

        let detail_indices = select_detail_indices(&src_signals, &eligible);
        let source = self.issue_source(key.tracker)?;
        let detail_futures = detail_indices.iter().map(|&idx| {
            let cand = &eligible[idx];
            source.get(&cand.scope, &cand.key)
        });
        let detail_results = join_all(detail_futures).await;

        let mut fetched_details = vec![None; eligible.len()];
        let mut failed: Vec<IssueListFailure> = Vec::new();
        for (idx, result) in detail_indices.into_iter().zip(detail_results) {
            match result {
                Ok(detail) => {
                    if detail.summary.tracker == eligible[idx].tracker
                        && detail.summary.scope == eligible[idx].scope
                        && detail.summary.key == eligible[idx].key
                    {
                        fetched_details[idx] = Some(detail);
                    } else {
                        let message = "Candidate detail did not match requested issue.".to_owned();
                        if !failed.iter().any(|f| f.message == message) {
                            failed.push(IssueListFailure {
                                tracker: key.tracker,
                                message,
                            });
                        }
                    }
                }
                Err(err) => {
                    let message = err.public_message();
                    if !failed.iter().any(|f| f.message == message) {
                        failed.push(IssueListFailure {
                            tracker: key.tracker,
                            message,
                        });
                    }
                }
            }
        }

        let mut scored: Vec<IssueMatchCandidate> = Vec::new();
        for (idx, summary) in eligible.iter().enumerate() {
            let cand_signals = match &fetched_details[idx] {
                Some(detail) => extract_from_detail(detail),
                None => extract_from_summary(summary),
            };
            if let Some(m) = score_candidate(&src_signals, &cand_signals) {
                scored.push(IssueMatchCandidate {
                    issue: summary.clone(),
                    confidence: m.confidence,
                    score: m.score,
                    reasons: m.reasons,
                    conflicts: m.conflicts,
                    linked_threads: Vec::new(),
                });
            }
        }

        scored.sort_by(|a, b| {
            confidence_rank(b.confidence)
                .cmp(&confidence_rank(a.confidence))
                .then_with(|| b.score.cmp(&a.score))
                .then_with(|| b.conflicts.is_empty().cmp(&a.conflicts.is_empty()))
                .then_with(|| b.issue.updated_at.cmp(&a.issue.updated_at))
                .then_with(|| a.issue.key.cmp(&b.issue.key))
        });
        scored.truncate(MAX_RESULTS);

        for candidate in &mut scored {
            let cand_key = IssueKey {
                tracker: candidate.issue.tracker,
                scope: candidate.issue.scope.clone(),
                key: candidate.issue.key.clone(),
            };
            candidate.linked_threads = self.store.threads_linking(&cand_key)?;
        }

        // Recheck feature gate and source identity before returning.
        self.require_issue_matching_enabled()?;
        if target.summary.tracker != key.tracker
            || target.summary.scope != key.scope
            || target.summary.key != key.key
        {
            return Err(CoreError::TrackerUnavailable(
                "Issue identity mismatch.".into(),
            ));
        }

        let coverage = IssueMatchCoverage {
            status: if failed.is_empty() {
                IssueMatchCoverageStatus::Complete
            } else {
                IssueMatchCoverageStatus::Partial
            },
            candidates_examined: eligible.len() as u32,
            note: (!failed.is_empty()).then(|| {
                "Some candidate details could not be read; showing matches from available data."
                    .into()
            }),
            failed,
        };

        Ok(IssueMatchResult {
            source: key.clone(),
            source_updated_at,
            checked_at: crate::util::now(),
            candidates: scored,
            dismissed_count,
            missing_details,
            coverage,
        })
    }

    /// Locally dismisses `candidate` for `source` without writing anything to any external tracker.
    pub fn dismiss_issue_match(&self, input: &DismissIssueMatch) -> Result<()> {
        self.require_issues_enabled()?;
        self.require_issue_matching_enabled()?;
        validate_issue_key(&input.source)?;
        validate_issue_key(&input.candidate)?;
        self.store
            .dismiss_issue_match(&input.source, &input.candidate)
    }

    /// Removes a local dismissal for `(source, candidate)`. Zero tracker writes.
    pub fn undismiss_issue_match(&self, input: &DismissIssueMatch) -> Result<()> {
        self.require_issues_enabled()?;
        self.require_issue_matching_enabled()?;
        validate_issue_key(&input.source)?;
        validate_issue_key(&input.candidate)?;
        self.store
            .undismiss_issue_match(&input.source, &input.candidate)
    }
}
