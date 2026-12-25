use orbyn_contracts::{CrewBotRole, ThreadChannelState};

use crate::crew::channel_runner::{BuilderStart, VerifiedReview};
use crate::error::{CoreError, Result};
use crate::util::new_id;

use super::ThreadChannelService;
use super::state::{BuilderReport, MAX_REVIEW_ROUNDS, ReviewVerdict};

impl ThreadChannelService {
    /// A retry keeps its baseline only while it stays in the same checkout.
    pub(in crate::crew) fn record_builder_start(
        &self,
        thread_id: &str,
        task_id: &str,
        start: BuilderStart,
    ) {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        if let Some(rec) = threads.get_mut(thread_id)
            && rec
                .tasks
                .iter()
                .any(|task| task.is_builder_root && task.task_id == task_id)
            && !rec
                .builder_starts
                .get(task_id)
                .is_some_and(|old| old.same_checkout(&start))
        {
            rec.builder_starts.insert(task_id.to_owned(), start);
        }
    }

    pub(in crate::crew) fn review_starts(
        &self,
        thread_id: &str,
        id: &str,
    ) -> Option<Vec<(String, BuilderStart, BuilderStart)>> {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.get(thread_id)?;
        if rec.review_id.as_deref() != Some(id) {
            return None;
        }
        rec.builder_reports
            .iter()
            .map(|(task, report)| {
                Some((
                    report.child.clone(),
                    rec.builder_starts.get(task)?.clone(),
                    report.finished.clone()?,
                ))
            })
            .collect()
    }

    /// The proof must cover every builder checkout in this batch, including nested worktrees.
    pub(in crate::crew) fn review_scope(&self, thread_id: &str) -> Option<(String, Vec<String>)> {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.get(thread_id)?;
        Some((
            rec.review_id.clone()?,
            rec.builder_reports
                .values()
                .map(|report| report.child.clone())
                .collect(),
        ))
    }

    /// Release the channel without certifying a diff. A later Reviewer can retry the same
    /// batch, while a new writer invalidates the review ID.
    pub(in crate::crew) fn settle_unverified(&self, thread_id: &str, review_id: &str) {
        let bots = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let Some(rec) = threads.get_mut(thread_id) else {
                return;
            };
            if rec.review_id.as_deref() != Some(review_id)
                || !matches!(
                    rec.state,
                    ThreadChannelState::Reviewing | ThreadChannelState::Verifying
                )
            {
                return;
            }
            rec.reviewer_approved = false;
            rec.checks_passed = false;
            rec.state = ThreadChannelState::Idle;
            rec.sorted_bots()
        };
        self.emit(thread_id, ThreadChannelState::Idle, bots);
    }

    /// Reports a builder root task done; when all non-failed builder root tasks are reported,
    /// transitions `Dispatched -> Reviewing`.
    pub(in crate::crew) fn report_builder_task(
        &self,
        thread_id: &str,
        task_id: &str,
        child_thread_id: &str,
        finished: Option<BuilderStart>,
    ) -> Result<ThreadChannelState> {
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads
                .get_mut(thread_id)
                .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
            if rec.state != ThreadChannelState::Dispatched {
                return Err(CoreError::Invalid(format!(
                    "cannot report builder task in state {:?}",
                    rec.state
                )));
            }
            let task = rec
                .tasks
                .iter_mut()
                .find(|t| t.task_id == task_id && t.is_builder_root)
                .ok_or_else(|| CoreError::NotFound(format!("builder task '{task_id}'")))?;
            task.reported = true;
            rec.builder_reports.insert(
                task_id.to_owned(),
                BuilderReport {
                    child: child_thread_id.to_owned(),
                    finished,
                },
            );
            let all_reported = rec
                .tasks
                .iter()
                .filter(|t| t.is_builder_root && !t.failed)
                .all(|t| t.reported);
            if all_reported {
                rec.review_id = Some(new_id());
                rec.state = ThreadChannelState::Reviewing;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots);
        Ok(state)
    }

    /// Records an independent `Reviewer` verdict (`IndependentReviewGate`).
    ///
    /// - Verifies `reviewer_bot_id` has `CrewBotRole::Reviewer`.
    /// - Rejects self-review (a builder bot cannot review its own root task).
    /// - Enforces bounded review rounds (`MAX_REVIEW_ROUNDS`).
    /// - `RequestChanges` -> `Reviewing -> Dispatched` (bounded fix turn).
    /// - `Approve` -> `Reviewing -> Verifying`.
    pub(in crate::crew) fn record_review_verdict(
        &self,
        thread_id: &str,
        review_id: &str,
        reviewer_bot_id: &str,
        verdict: ReviewVerdict,
    ) -> Result<ThreadChannelState> {
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads
                .get_mut(thread_id)
                .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
            if rec.state != ThreadChannelState::Reviewing {
                return Err(CoreError::Invalid(format!(
                    "cannot record review verdict in state {:?}; expected Reviewing",
                    rec.state
                )));
            }
            if rec.review_id.as_deref() != Some(review_id) {
                return Err(CoreError::Invalid(
                    "This review is stale. Review the latest batch.".into(),
                ));
            }
            let is_author = rec
                .tasks
                .iter()
                .any(|t| t.is_builder_root && t.bot_id == reviewer_bot_id);
            if is_author {
                return Err(CoreError::Invalid(format!(
                    "IndependentReviewGate: bot '{reviewer_bot_id}' authored the builder diff and cannot approve its own review"
                )));
            }
            let role = rec.known_roles.get(reviewer_bot_id).copied();
            if role != Some(CrewBotRole::Reviewer) {
                return Err(CoreError::Invalid(format!(
                    "IndependentReviewGate: bot '{reviewer_bot_id}' is not a Reviewer (role = {role:?})"
                )));
            }
            match verdict {
                ReviewVerdict::RequestChanges => {
                    if rec.review_rounds >= MAX_REVIEW_ROUNDS {
                        return Err(CoreError::Invalid(format!(
                            "IndependentReviewGate: bounded review limit ({MAX_REVIEW_ROUNDS} rounds) reached; escalate to human"
                        )));
                    }
                    rec.review_rounds += 1;
                    rec.reviewer_approved = false;
                    rec.checks_passed = false;
                    // New fix turns get new IDs. Keep the prior reports in scope but
                    // never wait on their already-finished turns to report again.
                    rec.review_id = None;
                    rec.state = ThreadChannelState::Dispatched;
                }
                ReviewVerdict::Approve => {
                    rec.reviewer_approved = true;
                    rec.state = ThreadChannelState::Verifying;
                }
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots);
        Ok(state)
    }

    /// Only the proof checker can produce a verified batch. Recheck its identity
    /// while holding the channel lock, after any asynchronous checkout reads.
    pub(in crate::crew) fn record_verified_review(
        &self,
        thread_id: &str,
        proof: VerifiedReview,
    ) -> Result<()> {
        let bots = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads
                .get_mut(thread_id)
                .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
            if rec.state != ThreadChannelState::Verifying
                || !rec.reviewer_approved
                || rec.review_id.as_deref() != Some(proof.review_id())
                || rec.any_live_bots()
            {
                return Err(CoreError::Invalid(
                    "IndependentReviewGate: the review changed or workers are still active.".into(),
                ));
            }
            rec.checks_passed = true;
            rec.has_substantial_builder_diff = false;
            rec.state = ThreadChannelState::Idle;
            rec.review_id = None;
            rec.builder_reports.clear();
            rec.builder_starts.clear();
            rec.review_rounds = 0;
            for task in &mut rec.tasks {
                task.is_builder_root = false;
            }
            rec.sorted_bots()
        };
        self.emit(thread_id, ThreadChannelState::Idle, bots);
        Ok(())
    }

    /// Enforces `IndependentReviewGate` when closing a substantial builder diff.
    pub fn close_substantial_work(&self, thread_id: &str) -> Result<ThreadChannelState> {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads
            .get(thread_id)
            .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
        if rec.has_substantial_builder_diff && (!rec.reviewer_approved || !rec.checks_passed) {
            return Err(CoreError::Invalid(
                "IndependentReviewGate: substantial builder diff cannot close without independent Reviewer APPROVE and passing AnswerKey checks"
                    .into(),
            ));
        }
        Ok(rec.state)
    }

    /// Completes a `CoSDirect` reply (`CoSDirect -> Idle`).
    pub fn complete_cos_direct(&self, thread_id: &str) -> Result<ThreadChannelState> {
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads
                .get_mut(thread_id)
                .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
            if rec.state != ThreadChannelState::CoSDirect {
                return Err(CoreError::Invalid(format!(
                    "expected CoSDirect, found {:?}",
                    rec.state
                )));
            }
            rec.state = ThreadChannelState::Idle;
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots);
        Ok(state)
    }
}
