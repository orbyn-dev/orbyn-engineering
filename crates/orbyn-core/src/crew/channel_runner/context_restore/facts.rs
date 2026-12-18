//! Recorded-fact candidates: approval decisions and verification evidence. Both are read only
//! from durable local records scoped to the worker: approvals for this worker thread, evidence for
//! this worker's own Crew task. No raw approval detail/target, raw log or provider history is read.

use std::collections::HashSet;

use orbyn_contracts::{ActionKind, ApprovalState, CheckOutcome};

use super::{CandidateRecord, Origin, candidate};
use crate::app::Core;
use crate::error::Result;

/// Collect recorded approval and verification facts into the candidate set, with the same secret
/// omission and `too_large` invariants as every other recorded item.
pub(super) fn collect(
    core: &Core,
    worker_id: &str,
    records: &mut Vec<CandidateRecord>,
    secret_ids: &mut HashSet<String>,
    secret_omitted: &mut u32,
) -> Result<()> {
    let mut push = |item: Option<Result<CandidateRecord, String>>,
                    records: &mut Vec<CandidateRecord>| {
        match item {
            Some(Ok(record)) => records.push(record),
            Some(Err(id)) => {
                secret_ids.insert(id);
                *secret_omitted = secret_omitted.saturating_add(1);
            }
            None => {}
        }
    };
    // Recorded approval decisions on this worker thread only; pending prompts are not facts yet,
    // and the raw `detail`/target are never read. Missing final decisions are not reconstructed.
    for approval in core.store.approvals_for_thread(worker_id)? {
        let Some((label, text)) = approval_fact(&approval) else {
            continue;
        };
        let at = approval
            .decided_at
            .clone()
            .or_else(|| Some(approval.created_at.clone()));
        let item = candidate(
            "approval",
            "approval",
            format!("approval:{}", approval.id),
            Some(label),
            text,
            Origin { at, role: None },
            None,
        );
        push(item, records);
    }

    // Verification evidence recorded for this worker's own task only; the stored excerpt is
    // already redacted, and no raw log or provider history is read. No task means no verification
    // facts (for example a channel bot thread without a Crew task).
    if let Some((task, _)) = core.store.crew_task_for_worker(worker_id)? {
        let mut evidence = core.store.crew_evidence(&task.id)?;
        evidence.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        for row in evidence {
            let (label, text) = verification_fact(&row);
            let item = candidate(
                "verification",
                "verification",
                format!("evidence:{}", row.id),
                Some(label),
                text,
                Origin {
                    at: Some(row.created_at.to_string()),
                    role: None,
                },
                None,
            );
            push(item, records);
        }
    }
    Ok(())
}

fn fact_clock(stamp: &str) -> String {
    stamp
        .split_once('T')
        .and_then(|(_, rest)| rest.get(..5))
        .unwrap_or(stamp)
        .to_owned()
}

fn approval_action_label(kind: ActionKind) -> &'static str {
    match kind {
        ActionKind::Command => "Command",
        ActionKind::FileChange => "File change",
        ActionKind::Tool => "Tool",
        ActionKind::Computer => "Computer",
        ActionKind::Browser => "Browser",
        ActionKind::Network => "Network",
        ActionKind::Device => "Device",
    }
}

/// A recorded decision fact, or `None` while the request is still pending: a pending prompt is not a
/// durable decision and must never be restored as one. Returns the metadata label and bounded text.
fn approval_fact(approval: &orbyn_contracts::Approval) -> Option<(String, String)> {
    let (raw, title) = match approval.state {
        ApprovalState::Pending => return None,
        ApprovalState::Allowed => ("allowed", "Allowed"),
        ApprovalState::Denied => ("denied", "Denied"),
        ApprovalState::Expired => ("expired", "Expired"),
    };
    let action = approval_action_label(approval.kind);
    let actor = approval
        .decided_by
        .as_deref()
        .map(str::trim)
        .filter(|actor| !actor.is_empty())
        .unwrap_or("person");
    let stamp = approval
        .decided_at
        .as_deref()
        .unwrap_or(approval.created_at.as_str());
    let summary = approval.summary.trim();
    let mut text = format!(
        "Approval {raw} by {actor} at {} · {summary}
Action: {action}",
        fact_clock(stamp)
    );
    if let Some(decided) = &approval.decided_at {
        text.push_str(&format!(" · Decided at: {decided}"));
    }
    text.push_str(&format!(" · Requested at: {}", approval.created_at));
    Some((format!("{title} · {action}"), text))
}

fn check_outcome_label(outcome: CheckOutcome) -> &'static str {
    match outcome {
        CheckOutcome::Pass => "Pass",
        CheckOutcome::Fail => "Fail",
        CheckOutcome::Error => "Error",
        CheckOutcome::Skipped => "Skipped",
    }
}

/// One recorded verification evidence row: check id, outcome, command, commit and the stored
/// redacted excerpt/proof fields. No raw log, command arguments beyond the recorded command, or
/// provider history is read.
fn verification_fact(evidence: &orbyn_contracts::Evidence) -> (String, String) {
    let check = evidence.check.as_str();
    let outcome = check_outcome_label(evidence.outcome);
    let command = evidence.command.as_str();
    let commit = evidence.commit.as_str();
    let short = &commit[..commit.len().min(7)];
    let mut text = format!(
        "{command} · {outcome} · {short}
Check: {check}"
    );
    if let Some(code) = evidence.exit_code {
        text.push_str(&format!(" · Exit code: {code}"));
    }
    text.push_str(&format!(" · Duration: {} ms", evidence.duration_ms));
    text.push_str(&format!(
        "
Commit: {commit}
Proves: {}
Does not prove: {}",
        evidence.proves.as_str(),
        evidence.does_not_prove.as_str()
    ));
    let excerpt = evidence.excerpt.trim();
    if !excerpt.is_empty() {
        text.push_str(&format!(
            "
Excerpt: {excerpt}"
        ));
    }
    (format!("{check} · {outcome}"), text)
}
