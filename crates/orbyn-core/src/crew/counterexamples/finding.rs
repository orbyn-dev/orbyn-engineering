//! Counterexample findings and their repair lifecycle.
//!
//! A finding exists only for a repeatable failure. One repair owner and a different independent
//! verifier are assigned; failed verifications count toward a bounded limit that escalates to the
//! person instead of looping. Only a passing run of the same scenario closes a finding as verified,
//! and only the person-owned decision route can bind policy.

use std::sync::Arc;

use orbyn_contracts::{
    AssignRepairRequest, CounterexampleFinding, CounterexampleRun, CounterexampleRunReport,
    CounterexampleSample, CounterexampleScenario, FindingDecision, FindingState, FindingVerdict,
    FindingVerification, RepairAssignment, RunStatus, ViolationKind,
};

use super::context::data_text;
use crate::app::Core;
use crate::crew::channel_runner::wake_observation::WakeEdge;
use crate::error::{CoreError, Result};
use crate::util::{new_id, now, sha256_hex};

/// Failed verifications after which a finding stops dispatching and escalates to the person.
pub const MAX_FAILED_REPAIRS: u32 = 2;

/// The stable identity digest of one finding. It names the scenario version and its digest, not a
/// run: rerunning the same scenario version does not reset repair attempts or create a duplicate
/// active finding. A person's decision or verification names it so a conflicting action is refused.
pub fn finding_digest(run: &CounterexampleRun) -> String {
    let identity = serde_json::to_vec(&(
        "orbyn-counterexample-finding-v2",
        &run.project_id,
        &run.scenario_id,
        run.scenario_version,
        &run.digest,
    ))
    .unwrap_or_default();
    sha256_hex(&identity)
}

fn item_label(scenario: &CounterexampleScenario, key: &str) -> String {
    scenario
        .spec
        .items
        .iter()
        .find(|item| item.key == key)
        .map(|item| item.label.clone())
        .unwrap_or_else(|| key.to_owned())
}

/// One plain, redacted sentence for the finding card and fallback message. Only synthetic item
/// labels and allowlisted rule words are used; never raw DOM, repo text or model output.
pub fn finding_summary(
    scenario: &CounterexampleScenario,
    violation: ViolationKind,
    earliest: Option<&CounterexampleSample>,
) -> String {
    let sample = earliest;
    let selected = sample
        .and_then(|s| s.selected.as_deref())
        .map(|key| item_label(scenario, key));
    let detail = sample
        .and_then(|s| s.detail.as_deref())
        .map(|key| item_label(scenario, key));
    let body = sample
        .and_then(|s| s.body.as_deref())
        .map(|key| item_label(scenario, key));
    let action = sample
        .and_then(|s| s.actions.first())
        .map(|key| item_label(scenario, key));
    let text = match violation {
        ViolationKind::BodyMismatch => match (detail, body) {
            (Some(detail), Some(body)) => format!(
                "The detail header named {detail} while the visible body belonged to {body}."
            ),
            (_, Some(body)) => {
                format!("A visible body belonged to {body} without a matching detail heading.")
            }
            _ => "The visible detail heading and body disagreed.".to_owned(),
        },
        ViolationKind::ActionMismatch => match (detail, action) {
            (Some(detail), Some(action)) => {
                format!("An enabled action for {action} appeared while the detail named {detail}.")
            }
            (None, Some(action)) => {
                format!("An enabled action for {action} appeared with no matching detail heading.")
            }
            _ => "An enabled action belonged to another item than the detail heading.".to_owned(),
        },
        ViolationKind::DetailMismatch => match (selected, detail) {
            (Some(selected), Some(detail)) => {
                format!("The selected row said {selected} while the detail still named {detail}.")
            }
            _ => "The selected row and the visible detail disagreed.".to_owned(),
        },
        ViolationKind::NotCompleted => match selected {
            Some(selected) => format!("The requested {selected} content never appeared."),
            None => "The requested content never appeared.".to_owned(),
        },
        ViolationKind::ObserverMissing => "The observer did not report a usable frame.".to_owned(),
        ViolationKind::FixtureError => {
            "The fixture could not complete its controlled replies.".to_owned()
        }
        ViolationKind::TimedOut => "The replay exceeded its time limit.".to_owned(),
    };
    text.chars().take(300).collect()
}

/// Builds the finding for a failed run. Returns `None` for anything that is not a repeatable
/// failure; an inconclusive, unstable or unfailed run never becomes a finding.
pub fn finding_from_run(
    scenario: &CounterexampleScenario,
    run: &CounterexampleRun,
    report: &CounterexampleRunReport,
) -> Option<CounterexampleFinding> {
    if run.status != RunStatus::Failed
        || report.confidence != orbyn_contracts::Confidence::Repeatable
    {
        return None;
    }
    let reduced = report.reduced.as_ref()?;
    // Prefer the violation recorded with the reduced fresh-repeat evidence, so the summary, the
    // earliest frame and the replay timeline describe the same observation.
    let violation = reduced.violation.or_else(|| {
        report
            .results
            .iter()
            .find(|result| result.outcome == orbyn_contracts::ScheduleOutcome::Fail)
            .and_then(|result| result.violation)
    })?;
    let earliest = reduced.earliest.clone().or_else(|| {
        report
            .results
            .iter()
            .find(|result| result.outcome == orbyn_contracts::ScheduleOutcome::Fail)
            .and_then(|result| result.earliest.clone())
    });
    let created = now();
    Some(CounterexampleFinding {
        id: new_id(),
        project_id: run.project_id.clone(),
        scenario_id: run.scenario_id.clone(),
        scenario_version: run.scenario_version,
        scenario_digest: run.digest.clone(),
        run_id: run.id.clone(),
        digest: finding_digest(run),
        title: scenario.title.clone(),
        state: FindingState::Open,
        confidence: report.confidence,
        violation,
        summary: finding_summary(scenario, violation, earliest.as_ref()),
        earliest,
        reduced: Some(reduced.clone()),
        assignment: None,
        verification: None,
        attempts: 0,
        source_revision: run.revision.clone(),
        thread_id: run.thread_id.clone(),
        created_at: created.clone(),
        updated_at: created,
    })
}

/// True when a run's finish time is unreadable or earlier than the repair assignment. RFC 3339
/// strings are parsed (their fractional seconds do not sort lexicographically).
fn run_finished_before(finished: &str, assigned: &str) -> bool {
    let parse = |text: &str| {
        time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
    };
    match (parse(finished), parse(assigned)) {
        (Ok(finished), Ok(assigned)) => finished < assigned,
        _ => true,
    }
}

fn bot_id(value: &str, field: &str) -> Result<String> {
    let value = value.trim();
    let valid = !value.is_empty()
        && value.chars().count() <= 64
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '@'));
    if !valid {
        return Err(CoreError::Invalid(format!(
            "{field} must name one bot id (letters, digits, '_', '-', '.', ':' or '@')."
        )));
    }
    Ok(value.to_owned())
}

fn safe_note(note: Option<&str>, field: &str) -> Result<Option<String>> {
    let Some(note) = note.map(str::trim).filter(|note| !note.is_empty()) else {
        return Ok(None);
    };
    if note.chars().count() > 300 {
        return Err(CoreError::Invalid(format!(
            "Use at most 300 characters for {field}."
        )));
    }
    if note.chars().any(char::is_control) {
        return Err(CoreError::Invalid(format!(
            "{field} cannot contain control characters."
        )));
    }
    if crate::crew::guard::find_secret(&serde_json::json!(note)).is_some()
        || !crate::redaction::Redactor::locked().spans(note).is_empty()
    {
        return Err(CoreError::Invalid(format!(
            "Use no secrets or credentials in {field}."
        )));
    }
    Ok(Some(note.to_owned()))
}

impl Core {
    fn finding_access(&self, project: &str, id: &str) -> Result<CounterexampleFinding> {
        self.counterexample_access(project)?;
        self.store.counterexample_finding(project, id)
    }

    pub fn crew_counterexample_finding(
        &self,
        project: &str,
        id: &str,
    ) -> Result<CounterexampleFinding> {
        self.finding_access(project, id)
    }

    /// A person removes one terminal finding; active findings are dismissed or verified first.
    pub fn crew_counterexample_delete_finding(&self, project: &str, id: &str) -> Result<()> {
        self.counterexample_access(project)?;
        self.store.counterexample_delete_finding(project, id)
    }

    /// Assigns exactly one repair owner and a different independent verifier. A second owner
    /// cannot be set while one is active; the person re-authorizes another repair after escalation.
    pub fn crew_counterexample_assign_repair(
        &self,
        project: &str,
        id: &str,
        body: AssignRepairRequest,
    ) -> Result<CounterexampleFinding> {
        self.counterexample_access(project)?;
        let owner = bot_id(&body.owner_bot_id, "the repair owner")?;
        let verifier = bot_id(
            body.verifier_bot_id.as_deref().ok_or_else(|| {
                CoreError::Invalid("Name an independent verifier for the repair.".into())
            })?,
            "the verifier",
        )?;
        if owner == verifier {
            return Err(CoreError::Invalid(
                "The verifier must be a different bot than the repair owner.".into(),
            ));
        }
        let note = safe_note(body.note.as_deref(), "the assignment note")?;
        let assigned = self
            .store
            .counterexample_transition_finding(project, id, "assign", |finding| {
                let allowed = matches!(
                    finding.state,
                    FindingState::Open | FindingState::Escalated
                );
                if !allowed {
                    return Err(CoreError::Invalid(
                        "A repair owner is already active for this finding. Wait for the bounded checks to escalate it before re-authorizing another."
                            .into(),
                    ));
                }
                if finding.state == FindingState::Escalated {
                    // The person authorized another bounded repair cycle.
                    finding.attempts = 0;
                }
                finding.assignment = Some(RepairAssignment {
                    owner_bot_id: owner.clone(),
                    verifier_bot_id: Some(verifier.clone()),
                    task_id: None,
                    verifier_task_id: None,
                    verification_started: false,
                    note: note.clone(),
                    assigned_at: now(),
                });
                finding.state = FindingState::Assigned;
                Ok(())
            })?;
        Ok(assigned)
    }

    /// Records one independent verification. Passing requires a passing run of this scenario;
    /// failing increments attempts and escalates at the bounded limit instead of looping. When a
    /// repair task was dispatched for the finding, escalation moves that task to `needs_person`
    /// (so the existing needs-you list shows it); otherwise the finding's Chief thread is woken
    /// with a short note. Below the bounded limit, a failed verification redispatches the same
    /// owner; at the limit, nothing is re-dispatched and the escalation asks a person to decide.
    pub fn crew_counterexample_verify_finding(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        body: FindingVerdict,
    ) -> Result<CounterexampleFinding> {
        self.counterexample_access(project)?;
        let note = safe_note(body.note.as_deref(), "the verification note")?;
        let mut just_escalated = false;
        let updated = self.store.counterexample_transition_finding(
            project,
            id,
            if body.passed { "verify-pass" } else { "verify-fail" },
            |finding| {
                if finding.digest != body.digest {
                    return Err(CoreError::Stale(
                        "The finding changed. Reopen it before verifying.".into(),
                    ));
                }
                let (owner_id, verifier, verifier_task_id, assignment_at) = {
                    let assignment = finding.assignment.as_ref().ok_or_else(|| {
                        CoreError::Invalid(
                            "Assign a repair owner and verifier before verifying.".into(),
                        )
                    })?;
                    let verifier = assignment.verifier_bot_id.clone().ok_or_else(|| {
                        CoreError::Invalid("Name an independent verifier before verifying.".into())
                    })?;
                    (
                        assignment.owner_bot_id.clone(),
                        verifier,
                        assignment.verifier_task_id.clone(),
                        assignment.assigned_at.clone(),
                    )
                };
                if verifier == owner_id {
                    return Err(CoreError::Invalid(
                        "The repair owner cannot verify its own repair.".into(),
                    ));
                }
                if !matches!(
                    finding.state,
                    FindingState::Assigned | FindingState::Verifying
                ) {
                    return Err(CoreError::Invalid(
                        "Only an assigned finding can be verified.".into(),
                    ));
                }
                if body.passed {
                    let run_id = body.run_id.as_deref().ok_or_else(|| {
                        CoreError::Invalid(
                            "A passing verification names the passing run of this scenario.".into(),
                        )
                    })?;
                    let run = self.store.counterexample_run(project, run_id)?;
                    let passing_run = |run: &CounterexampleRun| {
                        run.status == RunStatus::Passed
                            && run.scenario_id == finding.scenario_id
                            && run.scenario_version == finding.scenario_version
                            && run.digest == finding.scenario_digest
                            && run.id != finding.run_id
                            && !run_finished_before(
                                run.finished_at.as_deref().unwrap_or(&run.created_at),
                                &assignment_at,
                            )
                    };
                    if !passing_run(&run) {
                        return Err(CoreError::Invalid(
                            "A passing verification needs a passing run of the same scenario version, finished after the repair was assigned.".into(),
                        ));
                    }
                    let mut variation_run_id = None;
                    if let Some(variation_id) = body.variation_run_id.as_deref() {
                        let variation = self.store.counterexample_run(project, variation_id)?;
                        if variation.id == run.id || !passing_run(&variation) {
                            return Err(CoreError::Invalid(
                                "The unseen-variation check needs a second passing run of the same scenario version, finished after the repair was assigned.".into(),
                            ));
                        }
                        variation_run_id = Some(variation_id.to_owned());
                    }
                    finding.state = FindingState::Verified;
                    finding.verification = Some(FindingVerification {
                        verifier_bot_id: verifier.clone(),
                        task_id: verifier_task_id.clone(),
                        run_id: Some(run_id.to_owned()),
                        variation_run_id,
                        passed: true,
                        recorded_at: now(),
                    });
                    finding.updated_at = now();
                } else {
                    finding.attempts = finding.attempts.saturating_add(1);
                    finding.verification = Some(FindingVerification {
                        verifier_bot_id: verifier.clone(),
                        task_id: verifier_task_id.clone(),
                        run_id: body.run_id.clone(),
                        variation_run_id: body.variation_run_id.clone(),
                        passed: false,
                        recorded_at: now(),
                    });
                    if finding.attempts >= MAX_FAILED_REPAIRS {
                        if finding.state != FindingState::Escalated {
                            just_escalated = true;
                        }
                        finding.state = FindingState::Escalated;
                    } else {
                        finding.state = FindingState::Assigned;
                    }
                }
                if let Some(note) = note.clone()
                    && let Some(assignment) = finding.assignment.as_mut()
                {
                    assignment.note = Some(note);
                }
                Ok(())
            },
        )?;
        if just_escalated {
            self.escalate_counterexample_finding(&updated);
        }
        Ok(updated)
    }

    /// Person attention after repeated failed verification: move a linked Crew repair task to
    /// `needs_person` so the existing needs-you inbox lists it, or wake the finding's Chief thread
    /// when the repair was a channel-delegated bot task (not a Crew task row) or none was linked.
    /// Nothing is re-dispatched and no policy is written.
    pub(crate) fn escalate_counterexample_finding(
        self: &Arc<Self>,
        finding: &CounterexampleFinding,
    ) {
        let reason = format!(
            "Counterexample '{}' still failed verification after {} repairs. Automatic work stopped; a person decides whether to try another owner, take over or retire the scenario.",
            data_text(&finding.title, 120),
            finding.attempts
        );
        let mut task_needs_person = false;
        if let Some(task_id) = finding
            .assignment
            .as_ref()
            .and_then(|assignment| assignment.task_id.as_deref())
            && self.store.crew_task(task_id).ok().flatten().is_some()
        {
            self.crew_needs_person(task_id, &reason, true);
            task_needs_person = self
                .store
                .crew_task(task_id)
                .ok()
                .flatten()
                .is_some_and(|task| task.state == "needs_person");
        }
        if task_needs_person {
            return;
        }
        let Some(thread_id) = finding.thread_id.as_deref() else {
            return;
        };
        if !self
            .store
            .thread(thread_id)
            .is_ok_and(|thread| thread.project_id == finding.project_id)
        {
            return;
        }
        let note = format!(
            "<crew-counterexample-escalated finding=\"{}\" trust=\"data\">\n{}\n</crew-counterexample-escalated>",
            data_text(&finding.id, 64),
            reason,
        );
        let edge = WakeEdge::CounterexampleEscalation {
            finding: finding.id.clone(),
            attempts: finding.attempts,
        };
        if let Err(error) = self.enqueue_for_lead_wake(thread_id, &note, edge) {
            tracing::warn!(%error, finding = %finding.id, "could not queue the Counterexample escalation note");
        }
    }

    /// Dismisses a finding without creating any policy. The digest guards a stale action.
    pub fn crew_counterexample_dismiss_finding(
        &self,
        project: &str,
        id: &str,
        body: FindingDecision,
    ) -> Result<CounterexampleFinding> {
        self.counterexample_access(project)?;
        let reason = safe_note(body.reason.as_deref(), "the dismissal reason")?;
        let dismissed =
            self.store
                .counterexample_transition_finding(project, id, "dismiss", |finding| {
                    if finding.digest != body.digest {
                        return Err(CoreError::Stale(
                            "The finding changed. Reopen it before dismissing.".into(),
                        ));
                    }
                    if finding.state == FindingState::Dismissed {
                        return Ok(());
                    }
                    if finding.state == FindingState::Verified {
                        return Err(CoreError::Invalid(
                            "A verified finding stays on record; retire its scenario instead."
                                .into(),
                        ));
                    }
                    if let Some(assignment) = finding.assignment.as_mut()
                        && reason.is_some()
                    {
                        assignment.note = reason.clone();
                    }
                    finding.state = FindingState::Dismissed;
                    Ok(())
                })?;
        Ok(dismissed)
    }
}
