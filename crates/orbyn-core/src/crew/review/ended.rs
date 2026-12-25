//! What follows a task that passed, for the review group. A second run that passed decides its finding. A fix that
//! passed sends every lane of the reviewed task round again, on the fix's commit. A lane that passed tells the lead how
//! many findings it filed, and whether any is one a fix already answered (which stops the loop). All of it is code: the
//! lead is told, and nothing here asks a model to decide.

use std::sync::Arc;

use orbyn_contracts::CrewToken;

use crate::app::Core;
use crate::crew::channel_runner::wake_observation::WakeEdge;
use crate::crew::guard::refuse_secret;
use crate::error::Result;
use crate::store::{CrewReview, Store};

fn another_fix_is_running(store: &Store, subject_id: &str, fix_task: &str) -> Result<bool> {
    for other in store.crew_fixes_of(subject_id)? {
        if other.fix_task_id == fix_task {
            continue;
        }
        if store.crew_task(&other.fix_task_id)?.is_some_and(|task| {
            !matches!(
                task.state.as_str(),
                "passed" | "stopped" | "cancelled" | "needs_person"
            )
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Core {
    /// Queues a short notice for the lead of the crew `task_id` belongs to, as data.
    pub(in crate::crew) fn tell_lead_text(&self, task_id: &str, text: &str, notice_key: &str) {
        let Ok(Some(run)) = self.store.crew_run(task_id) else {
            return;
        };
        let body = text.replace('&', "&amp;").replace('<', "&lt;");
        let notice =
            format!("<crew-review task=\"{task_id}\" trust=\"data\">\n{body}\n</crew-review>");
        if refuse_secret(&serde_json::json!({ "notice": notice })).is_err() {
            return;
        }
        if self.crew_background_lead(&run.lead_thread_id) {
            return;
        }
        let notice = match self.formal_goal_notice(&run.lead_thread_id, task_id, notice) {
            Ok(Some(text)) => text,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, "could not confirm goal ownership of the review");
                return;
            }
        };
        let edge = WakeEdge::ReviewNotice {
            subject: task_id.to_owned(),
            notice: notice_key.to_owned(),
        };
        if let Err(error) = self.enqueue_for_lead_wake(&run.lead_thread_id, &notice, edge) {
            tracing::warn!(%error, "could not tell the lead about a review");
        }
    }

    /// Called when a task has passed. Cheap for a task that is neither a review run nor a fix.
    pub(crate) async fn review_task_passed(self: &Arc<Self>, task_id: &str) {
        if let Ok(Some(review)) = self.store.crew_review(task_id) {
            if review.role == "finding_check" {
                self.decide_second_run(&review).await;
            } else {
                self.review_lane_passed(&review);
            }
        }
        if let Ok(Some(fix)) = self.store.crew_fix_for_task(task_id) {
            self.rerun_lanes(task_id, &fix.subject_id).await;
        }
    }

    /// Starts `review_task_unpassed` for a task that ended or waits for a person without passing.
    pub(crate) fn spawn_review_unpassed(self: &Arc<Self>, task_id: &str) {
        if let Ok(Some(review)) = self.store.crew_review(task_id)
            && let Err(error) = self.snapshot_review_gates(&review.subject_id)
        {
            tracing::warn!(
                ?error,
                "could not snapshot lane Gates after the review ended"
            );
        }
        if !matches!(self.store.crew_fix_for_task(task_id), Ok(Some(_))) {
            return;
        }
        let (core, id) = (self.clone(), task_id.to_owned());
        tokio::spawn(async move { core.review_task_unpassed(&id).await });
    }

    /// A fix did not pass. If an earlier fix passed while this one was still running, the lanes did not run for it then, so
    /// they run now, once no fix is left running.
    async fn review_task_unpassed(self: &Arc<Self>, fix_task: &str) {
        let Ok(Some(fix)) = self.store.crew_fix_for_task(fix_task) else {
            return;
        };
        let Ok(fixes) = self.store.crew_fixes_of(&fix.subject_id) else {
            return;
        };
        let Ok(reviews) = self.store.crew_reviews_of(&fix.subject_id) else {
            return;
        };
        let task = |id: &str| self.store.crew_task(id).ok().flatten();
        let last_round = reviews
            .iter()
            .filter(|r| r.role == "review")
            .filter_map(|r| task(&r.task_id))
            .map(|t| t.created_at)
            .max()
            .unwrap_or_default();
        // The newest fix that passed after the last round of lanes started.
        let owed = fixes
            .iter()
            .filter_map(|f| task(&f.fix_task_id).filter(|t| t.state == "passed"))
            .filter(|t| t.updated_at > last_round)
            .max_by(|a, b| a.updated_at.cmp(&b.updated_at));
        if let Some(passed) = owed {
            self.rerun_lanes(&passed.id, &fix.subject_id).await;
        }
    }

    fn review_lane_passed(&self, review: &CrewReview) {
        if review.lane == super::SECURITY_LANE {
            let refreshed = self
                .store
                .merge_entry(&review.subject_id)
                .and_then(|entry| {
                    entry
                        .map(|entry| self.refresh_merge_review_risk(&entry))
                        .transpose()
                });
            if let Err(error) = refreshed {
                tracing::warn!(%error, "could not refresh queued Security review risk; merge admission will retry");
            }
        }
        if let Err(error) = self.snapshot_review_gates(&review.subject_id) {
            tracing::warn!(
                ?error,
                "could not snapshot lane Gates after review completion"
            );
        }
        let Ok(filed) = self.store.crew_findings_of_task(&review.task_id) else {
            return;
        };
        let Ok(fixes) = self.store.crew_fixes_of(&review.subject_id) else {
            return;
        };
        let fixed_places: Vec<(String, String)> = fixes
            .iter()
            .filter_map(|x| self.store.crew_finding(&x.finding_id).ok().flatten())
            .map(|f| (f.lane, f.finding.path.as_str().to_owned()))
            .collect();
        let again = filed
            .iter()
            .filter(|f| {
                fixed_places.contains(&(f.lane.clone(), f.finding.path.as_str().to_owned()))
            })
            .count();
        let mut text = format!(
            "Review lane {} (round {}) finished with {} findings. Call crew_review_status for where they stand.",
            review.lane,
            review.round,
            filed.len()
        );
        if again > 0 {
            text.push_str(&format!(
                " {again} of them were already sent to a builder once; the same finding after a fix stops the loop, so a person decides."
            ));
        }
        self.tell_lead_text(
            &review.subject_id,
            &text,
            &format!("review:{}:{}:{}", review.task_id, review.lane, review.round),
        );
    }

    /// A fix passed: every lane that has reviewed the work runs its next round on the fix's commit.
    pub(super) async fn rerun_lanes(self: &Arc<Self>, fix_task: &str, subject_id: &str) {
        let Ok(Some(subject)) = self.store.crew_task(subject_id) else {
            return;
        };
        let Ok(Some(run)) = self.store.crew_run(subject_id) else {
            return;
        };
        let Ok(thread) = self.store.thread(&run.lead_thread_id) else {
            return;
        };
        let Ok(stamper) = self.review_stamper(&thread, &thread.engine) else {
            return;
        };
        let Ok(Some(fix)) = self.store.crew_task(fix_task) else {
            return;
        };
        // Lanes read the shared checkout: while another fix of this work is still running its writes would fail their
        // read-only checks. The last fix to pass runs them.
        match another_fix_is_running(&self.store, subject_id, fix_task) {
            Ok(true) => return,
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(
                    %error,
                    "could not check for another running fix; no rerun started"
                );
                return;
            }
        }
        let Ok(commit) = self
            .review_commit(&fix, std::path::Path::new(&thread.cwd))
            .await
        else {
            return;
        };
        let Ok(reviews) = self.store.crew_reviews_of(subject_id) else {
            return;
        };
        let added_lanes = self.store.crew_added_lanes(subject_id).unwrap_or_default();
        let queued_rows: Vec<crate::store::AddedLane> = added_lanes
            .iter()
            .filter(|a| a.state == "queued" && a.when_mode == "next_round")
            .cloned()
            .collect();
        let mut lanes: Vec<String> = Vec::new();
        for review in reviews.iter().filter(|r| {
            r.role == "review"
                && !added_lanes.iter().any(|a| {
                    a.state == "cancelled" && a.lane_task_id.as_deref() == Some(r.task_id.as_str())
                })
        }) {
            if !lanes.contains(&review.lane) {
                lanes.push(review.lane.clone());
            }
        }
        for queued in &queued_rows {
            if !lanes.contains(&queued.lane) {
                lanes.push(queued.lane.clone());
            }
        }
        for lane in lanes {
            match self.review_lane_removed(subject_id, &lane) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%error, "could not read person lane removal; no reround started");
                    return;
                }
            }
            let Ok(token) = CrewToken::new(lane.clone()) else {
                continue;
            };
            let queued = queued_rows.iter().find(|q| q.lane == lane);
            let options = match queued {
                Some(q) => super::lanes::ReviewRunOptions::from_added(q),
                None => super::lanes::ReviewRunOptions::default(),
            };
            match self
                .start_review_run_with(super::lanes::ReviewRunRequest {
                    thread: &thread,
                    stamper: &stamper,
                    subject: &subject,
                    lane: &token,
                    commit: &commit,
                    kind: super::lanes::Run::Lane,
                    options: &options,
                })
                .await
            {
                Ok(answer) => {
                    if let Some(q) = queued
                        && answer["routed"] == true
                        && (answer["worker"].is_object() || answer["worker"].is_string())
                        && let Some(lane_task_id) = answer["task"].as_str()
                    {
                        let _ = self.store.mark_added_lane_launched(
                            &q.id,
                            lane_task_id,
                            crate::util::unix_now(),
                        );
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "could not run a lane again after a fix");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::error::CoreError;
    use crate::testing::TempDir;

    #[test]
    fn active_fix_guard_surfaces_store_errors_instead_of_skipping_the_guard() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        core.store
            .writer_for_test()
            .execute_batch("DROP TABLE crew_fixes")
            .unwrap();
        assert!(matches!(
            another_fix_is_running(&core.store, "subject", "fix"),
            Err(CoreError::Store(_))
        ));
    }
}
