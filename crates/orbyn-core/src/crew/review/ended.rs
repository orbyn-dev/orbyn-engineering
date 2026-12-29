//! What follows a task that passed, for the review group. A second run that passed decides its finding. A fix that
//! passed sends every lane of the reviewed task round again, on the fix's commit. A lane that passed tells the lead how
//! many findings it filed, and whether any is one a fix already answered (which stops the loop). All of it is code: the
//! lead is told, and nothing here asks a model to decide.

use std::sync::Arc;

use orbyn_contracts::CrewToken;

use crate::app::Core;
use crate::crew::channel_runner::wake_observation::WakeEdge;
use crate::crew::guard::refuse_secret;
use crate::store::CrewReview;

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
        let mut last_round = String::new();
        for review in reviews.iter().filter(|r| r.role == "review") {
            match self.store.crew_task(&review.task_id) {
                Ok(Some(task)) if task.created_at > last_round => last_round = task.created_at,
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, review_task = %review.task_id, "could not read review task while checking deferred reround");
                    return;
                }
            }
        }
        // The newest fix that passed after the last round of lanes started.
        let mut owed: Option<crate::store::CrewTask> = None;
        for fix_row in &fixes {
            match self.store.crew_task(&fix_row.fix_task_id) {
                Ok(Some(task)) if task.state == "passed" && task.updated_at > last_round => {
                    if owed
                        .as_ref()
                        .is_none_or(|current| task.updated_at > current.updated_at)
                    {
                        owed = Some(task);
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, fix_task = %fix_row.fix_task_id, "could not read fix task while checking deferred reround");
                    return;
                }
            }
        }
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
        let mut fixed_places: Vec<(String, String)> = Vec::new();
        for fix in &fixes {
            match self.store.crew_finding(&fix.finding_id) {
                Ok(Some(found)) => {
                    fixed_places.push((found.lane, found.finding.path.as_str().to_owned()));
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, finding = %fix.finding_id, "could not read fixed finding while summarizing review lane");
                    return;
                }
            }
        }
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
        let fixes = match self.store.crew_fixes_of(subject_id) {
            Ok(fixes) => fixes,
            Err(error) => {
                tracing::warn!(%error, subject = subject_id, "could not read fixes before rerunning review lanes");
                return;
            }
        };
        for other in fixes.iter().filter(|f| f.fix_task_id != fix_task) {
            match self.store.crew_task(&other.fix_task_id) {
                Ok(Some(t))
                    if !matches!(
                        t.state.as_str(),
                        "passed" | "stopped" | "cancelled" | "needs_person"
                    ) =>
                {
                    return;
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, fix_task = %other.fix_task_id, "could not read sibling fix task before rerunning review lanes");
                    return;
                }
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
        let added_lanes = match self.store.crew_added_lanes(subject_id) {
            Ok(added) => added,
            Err(error) => {
                tracing::warn!(%error, subject = subject_id, "could not read added review lanes; no reround started");
                return;
            }
        };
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
                        && let Err(error) = self.store.mark_added_lane_launched(
                            &q.id,
                            lane_task_id,
                            crate::util::unix_now(),
                        )
                    {
                        tracing::warn!(
                            %error,
                            added_lane = %q.id,
                            lane_task = lane_task_id,
                            "could not mark added review lane as launched"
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
    use std::sync::Arc;

    use serde_json::json;

    use crate::crew::tests::support::harness::{Turn, brief, key, report, world_tiered};

    #[tokio::test]
    async fn rerun_lanes_aborts_on_fixes_store_error_instead_of_bypassing_guard() {
        let w = world_tiered(
            true,
            Arc::new(|turn, root| {
                if turn == 0 {
                    std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
                    Turn::Report(report("done"))
                } else {
                    Turn::Hang
                }
            }),
            &[("alpha", false), ("beta", false)],
            true,
        )
        .await;
        let (started, is_err) = w
            .start(
                brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
                key(),
            )
            .await;
        assert!(!is_err, "{started}");
        let subject_id = started["task"].as_str().unwrap().to_owned();
        w.until("the work ends", |w| {
            matches!(
                w.task(&subject_id).state.as_str(),
                "passed" | "stopped" | "needs_person"
            )
        })
        .await;
        assert_eq!(w.task(&subject_id).state, "passed");

        let (review, is_err) = w
            .call(
                &w.lead_token,
                "crew_review",
                json!({ "task": subject_id, "lanes": ["security"] }),
            )
            .await;
        assert!(!is_err, "{review}");
        assert!(review["lanes"][0]["task"].is_string(), "{review}");
        let db_path = w.core.config.data_dir.join("orbyn.sqlite3");

        // Control: when `crew_fixes` is readable, `rerun_lanes` launches round 2 of `security`,
        // proving this fixture reaches `start_review_run_with` unless the active-fix guard aborts.
        let before_control = w.core.store.crew_tasks_in_crew(&w.lead).unwrap().len();
        w.core.rerun_lanes(&subject_id, &subject_id).await;
        let after_control = w.core.store.crew_tasks_in_crew(&w.lead).unwrap().len();
        assert_eq!(
            after_control,
            before_control + 1,
            "control fixture must launch a reround lane when crew_fixes is readable"
        );

        // Fault: when `crew_fixes` errors, `rerun_lanes` must fail closed instead of bypassing
        // the active-fix concurrency guard and starting round 3.
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute_batch("DROP TABLE crew_fixes")
            .unwrap();

        w.core.rerun_lanes(&subject_id, &subject_id).await;
        let after_error = w.core.store.crew_tasks_in_crew(&w.lead).unwrap().len();
        assert_eq!(
            after_error, after_control,
            "crew_fixes store error must abort rerun_lanes instead of launching another lane"
        );
    }
}
