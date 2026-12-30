//! Scoring, conflict detection, and missing-detail reporting for issue matching.

use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
use orbyn_contracts::IssueDetail;
use orbyn_contracts::{IssueMatchConfidence, IssueMatchSignal, IssueMatchSignalKind};

#[cfg(test)]
use super::matching_signals::tokenize_lexical;
use super::matching_signals::{ExtractedSignals, MAX_EVIDENCE_CHARS, sanitize_snippet};

const MAX_LABEL_CHARS: usize = 64;
const MAX_SIGNALS_PER_CANDIDATE: usize = 6;
const MAX_CONFLICTS_PER_CANDIDATE: usize = 4;

#[derive(Clone, Debug)]
pub(crate) struct ScoredMatch {
    pub confidence: IssueMatchConfidence,
    pub score: u32,
    pub reasons: Vec<IssueMatchSignal>,
    pub conflicts: Vec<String>,
}

fn collect_shared(
    a: &BTreeMap<String, String>,
    b: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    a.iter()
        .filter(|(k, _)| b.contains_key(*k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn push_reason(
    reasons: &mut Vec<IssueMatchSignal>,
    kind: IssueMatchSignalKind,
    label: &str,
    evidence: &str,
) {
    if reasons.len() < MAX_SIGNALS_PER_CANDIDATE {
        reasons.push(IssueMatchSignal {
            kind,
            label: sanitize_snippet(label, MAX_LABEL_CHARS),
            evidence: sanitize_snippet(evidence, MAX_EVIDENCE_CHARS),
        });
    }
}

/// Scores a candidate against the source issue, surfacing explicit conflicts and keeping lexical-only matches `Weak`.
pub(crate) fn score_candidate(
    src: &ExtractedSignals,
    cand: &ExtractedSignals,
) -> Option<ScoredMatch> {
    let shared_errors = collect_shared(&src.error_ids, &cand.error_ids);
    let shared_components = collect_shared(&src.components, &cand.components);
    let shared_versions = collect_shared(&src.versions, &cand.versions);
    let shared_repro = collect_shared(&src.repro_tokens, &cand.repro_tokens);

    let shared_lexical: Vec<String> = src.lexical.intersection(&cand.lexical).cloned().collect();
    let shared_title_lexical: Vec<String> = src
        .title_lexical
        .intersection(&cand.title_lexical)
        .cloned()
        .collect();

    let mut reasons = Vec::new();
    for (_, ev) in shared_errors.iter().take(2) {
        push_reason(
            &mut reasons,
            IssueMatchSignalKind::ErrorIdentifier,
            "Matching error identifier",
            ev,
        );
    }
    for (_, ev) in shared_components.iter().take(2) {
        push_reason(
            &mut reasons,
            IssueMatchSignalKind::Component,
            "Shared file or component",
            ev,
        );
    }
    for (_, ev) in shared_repro.iter().take(2) {
        push_reason(
            &mut reasons,
            IssueMatchSignalKind::ReproSteps,
            "Shared route, flag, or command",
            ev,
        );
    }
    for (_, ev) in shared_versions.iter().take(1) {
        push_reason(
            &mut reasons,
            IssueMatchSignalKind::Version,
            "Shared version or platform",
            ev,
        );
    }

    let union_len = src.lexical.union(&cand.lexical).count().max(1);
    let jaccard = (shared_lexical.len() as f64) / (union_len as f64);
    let lexical_points = ((jaccard * 30.0).round() as u32).min(15);

    if !shared_lexical.is_empty() && (shared_lexical.len() >= 2 || !reasons.is_empty()) {
        let preview = shared_lexical
            .iter()
            .take(4)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        push_reason(
            &mut reasons,
            IssueMatchSignalKind::Lexical,
            "Similar wording",
            &preview,
        );
    }

    let error_points = (shared_errors.len() as u32 * 35).min(70);
    let component_points = (shared_components.len() as u32 * 25).min(50);
    let repro_points = (shared_repro.len() as u32 * 18).min(36);
    let version_points = (shared_versions.len() as u32 * 15).min(30);

    let mut raw_score: i32 =
        (error_points + component_points + repro_points + version_points + lexical_points) as i32;

    // Detect explicit conflicts on concrete facts so lookalike titles do not masquerade as strong matches.
    let mut conflicts = Vec::new();
    if !src.error_ids.is_empty() && !cand.error_ids.is_empty() && shared_errors.is_empty() {
        let s_err = src
            .error_ids
            .values()
            .next()
            .map(String::as_str)
            .unwrap_or("");
        let c_err = cand
            .error_ids
            .values()
            .next()
            .map(String::as_str)
            .unwrap_or("");
        conflicts.push(sanitize_snippet(
            &format!("Different error identifier ({s_err} vs {c_err})"),
            MAX_EVIDENCE_CHARS,
        ));
        raw_score -= 35;
    }

    let src_strict: BTreeSet<&str> = src.strict_components.iter().map(String::as_str).collect();
    let cand_strict: BTreeSet<&str> = cand.strict_components.iter().map(String::as_str).collect();
    if !src_strict.is_empty() && !cand_strict.is_empty() && shared_components.is_empty() {
        let s_comp = src_strict
            .iter()
            .next()
            .and_then(|k| src.components.get(*k))
            .map(String::as_str)
            .unwrap_or("");
        let c_comp = cand_strict
            .iter()
            .next()
            .and_then(|k| cand.components.get(*k))
            .map(String::as_str)
            .unwrap_or("");
        conflicts.push(sanitize_snippet(
            &format!("Different component/path ({s_comp} vs {c_comp})"),
            MAX_EVIDENCE_CHARS,
        ));
        raw_score -= 25;
    }

    if !src.os_platforms.is_empty()
        && !cand.os_platforms.is_empty()
        && src.os_platforms.is_disjoint(&cand.os_platforms)
    {
        let s_plat = src
            .os_platforms
            .iter()
            .next()
            .map(String::as_str)
            .unwrap_or("");
        let c_plat = cand
            .os_platforms
            .iter()
            .next()
            .map(String::as_str)
            .unwrap_or("");
        conflicts.push(sanitize_snippet(
            &format!("Different platform ({s_plat} vs {c_plat})"),
            MAX_EVIDENCE_CHARS,
        ));
        raw_score -= 15;
    }
    conflicts.truncate(MAX_CONFLICTS_PER_CANDIDATE);

    let has_concrete_match =
        !shared_errors.is_empty() || !shared_components.is_empty() || !shared_repro.is_empty();

    if !has_concrete_match && shared_versions.is_empty() && shared_lexical.len() < 2 {
        return None;
    }

    if !has_concrete_match {
        // Similar wording alone (even with a shared OS/version) is weak evidence.
        if shared_title_lexical.is_empty() && shared_lexical.len() < 3 && shared_versions.is_empty()
        {
            return None;
        }
        let capped_score = raw_score.clamp(0, 20) as u32;
        if capped_score < 6 && conflicts.is_empty() {
            return None;
        }
        // Keep conflicted lookalikes either dropped or explicitly Weak with very low score.
        let final_score = if conflicts.is_empty() {
            capped_score.max(8)
        } else {
            raw_score.clamp(1, 10) as u32
        };
        return Some(ScoredMatch {
            confidence: IssueMatchConfidence::Weak,
            score: final_score,
            reasons,
            conflicts,
        });
    }

    let score = raw_score.max(1) as u32;
    let confidence = if conflicts.is_empty()
        && score >= 60
        && (!shared_errors.is_empty()
            && (!shared_components.is_empty()
                || !shared_repro.is_empty()
                || !shared_versions.is_empty()
                || shared_lexical.len() >= 2)
            || (shared_components.len() >= 2 && !shared_repro.is_empty()))
    {
        IssueMatchConfidence::High
    } else if score >= 30 && (conflicts.is_empty() || error_points + component_points >= 55) {
        IssueMatchConfidence::Medium
    } else {
        IssueMatchConfidence::Weak
    };

    Some(ScoredMatch {
        confidence,
        score,
        reasons,
        conflicts,
    })
}

pub(crate) fn missing_details_for(src: &ExtractedSignals) -> Vec<String> {
    let mut missing = Vec::new();
    if src.error_ids.is_empty() {
        missing.push("No error code, exception, or status identifier found.".into());
    }
    if src.components.is_empty() {
        missing.push("No file path, module, or component label found.".into());
    }
    if src.versions.is_empty() {
        missing.push("No version or platform/OS details found.".into());
    }
    if !src.has_repro_context && src.repro_tokens.is_empty() {
        missing.push("No reproduction steps, command, or route path found.".into());
    }
    missing
}

/// Ordinary lexical/title search baseline used by the blind replay test for comparison.
#[cfg(test)]
pub(crate) fn baseline_lexical_score(src: &IssueDetail, cand: &IssueDetail) -> u32 {
    let src_title = tokenize_lexical(&src.summary.title);
    let cand_title = tokenize_lexical(&cand.summary.title);
    let src_all = tokenize_lexical(&format!("{} {}", src.summary.title, src.body));
    let cand_all = tokenize_lexical(&format!("{} {}", cand.summary.title, cand.body));
    let title_hits = src_title.intersection(&cand_title).count() as u32;
    let body_hits = src_all.intersection(&cand_all).count() as u32;
    title_hits * 10 + body_hits * 2
}
