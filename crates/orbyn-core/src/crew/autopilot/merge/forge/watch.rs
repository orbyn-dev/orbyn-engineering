//! Bounded watch after confirmed forge merges; durable notices reuse the existing digest computation.

use std::sync::Arc;
use std::time::Duration;

use crate::app::Core;
use crate::crew::autopilot::merge::watch::{with_certain_run, with_failing_check};
use crate::crew::autopilot::merge::{MergeTarget, gitops::Scratch};
use crate::crew::guard::{redact, refuse_secret};
use crate::error::{CoreError, Result};
use crate::source_control::forge::crew::{CrewRepository, crew_base};
use crate::source_control::git::git;
use serde_json::json;

/// An HTTP future can be dropped independently of service shutdown. Release its read-only work
/// in this epoch; completed receipts and a newer epoch's claim are protected by the Store writer.
struct WatchClaim<'a> {
    store: &'a crate::store::Store,
    identity: &'a str,
    completed: bool,
}

impl Drop for WatchClaim<'_> {
    fn drop(&mut self) {
        if !self.completed
            && let Err(error) = self.store.release_crew_merge_watch(self.identity)
        {
            tracing::warn!(%error, "could not release an abandoned Crew watch claim");
        }
    }
}

impl Core {
    /// Checks the remote tip without moving local branches and writes nothing to the forge. A certain Crew culprit gets a
    /// locally verified corrective task and a note asking the person to choose Revert; uncertainty or Off asks the person.
    /// `crew_id` is the calling lead's crew: a lead only prepares and flags its own crew's merges. The person's route passes none.
    pub async fn crew_watch_forge_main(
        self: &Arc<Self>,
        target: &MergeTarget,
        crew_id: Option<&str>,
        now: i64,
    ) -> Result<()> {
        self.crew_preview_only()?;
        let serial = self.crew.merges.lock().await;
        let records = self
            .store
            .crew_merges(&target.repo.to_string_lossy(), &target.branch)?;
        let mut first = None;
        for record in &records {
            if self.store.crew_forge_merge(&record.task_id)?.is_some() {
                first = Some(record);
                break;
            }
        }
        let Some(first) = first else {
            self.crew_deliver_merge_notices(now)?;
            return Ok(());
        };
        let Some(intent) = self.store.crew_forge_merge(&first.task_id)? else {
            return Ok(());
        };
        let remote = crate::source_control::git::text(
            &git(&target.repo, &["remote", "get-url", "origin"]).await?,
        );
        if intent.remote != remote {
            return Err(CoreError::Invalid(
                "the watched forge remote changed".into(),
            ));
        }
        let selected = CrewRepository::for_checkout(&target.repo, &intent.remote).await?;
        let tip = crew_base(&selected, &target.repo, &target.branch).await?;
        // One claim per tip and caller scope, so another crew's earlier watch never uses up this crew's observation.
        let identity = format!(
            "watch:{}:{}:{tip}:{}",
            intent.remote,
            intent.branch,
            crew_id.unwrap_or("*")
        );
        if !self
            .store
            .claim_crew_merge_watch(&identity, &first.task_id)?
        {
            return self.crew_deliver_merge_notices(now);
        }
        let mut claim = WatchClaim {
            store: &self.store,
            identity: &identity,
            completed: false,
        };
        let watched: Result<Option<String>> = async {
            git(&target.repo, &["fetch", "--no-tags", &intent.remote, &tip]).await?;
            let commands = crate::crew::autopilot::merge::gitops::repo_checks(&target.repo, &first.before_commit).await?;
            if commands.is_empty() {
                return Err(CoreError::Invalid(
                    "NoChecks: the forge watch has no repository checks".into(),
                ));
            }
            let scratch =
                Scratch::at(&target.repo, &self.config.data_dir.join("crew-merge"), &tip).await?;
            let checked = async {
                for record in &records {
                    if self.store.crew_forge_merge(&record.task_id)?.is_some() {
                        git(
                            &scratch.dir,
                            &["merge-base", "--is-ancestor", &record.merge_commit, &tip],
                        )
                        .await?;
                    }
                }
                self.find_break(
                    &scratch,
                    &target.repo,
                    &first.before_commit,
                    &tip,
                    &commands,
                    &records,
                )
                .await
            }
            .await;
            scratch.finish().await;
            let found = checked?;
            let culprit = match found {
                crate::crew::autopilot::merge::watch::Found::Healthy => {
                    for record in &records {
                        if crew_id.is_none_or(|crew| record.crew_id == crew) {
                            self.store.set_merge_watch(&record.task_id, "green")?;
                        }
                    }
                    None
                }
                crate::crew::autopilot::merge::watch::Found::Unsure {
                    why,
                    culprit,
                    dependents,
                    failing_check,
                    flaky,
                } => {
                    for record in &records {
                        if crew_id.is_none_or(|crew| record.crew_id == crew)
                            && culprit.as_ref().is_none_or(|task| task == &record.task_id)
                        {
                            self.store.set_merge_watch(&record.task_id, "broken")?;
                            self.store
                                .set_merge_needs_person(&record.task_id, Some(&why))?;
                        }
                    }
                    // The same row the local watch writes, so the review read and the ledger see a forge break too.
                    if let Some(task) = culprit.as_ref().filter(|task| {
                        records.iter().any(|record| {
                            &record.task_id == *task
                                && crew_id.is_none_or(|crew| record.crew_id == crew)
                        })
                    }) {
                        let mut body = with_failing_check(
                            json!({ "why": why, "dependents": dependents, "asks": true }),
                            failing_check.as_ref(),
                        );
                        if flaky {
                            body["flaky"] = json!(true);
                        }
                        self.merge_event(task, "main_broken", &body);
                        self.merge_event(
                            task,
                            "person_told",
                            &json!({ "about": "main_broken", "why": why }),
                        );
                    }
                    None
                }
                crate::crew::autopilot::merge::watch::Found::Certain {
                    record,
                    failing_check,
                } => {
                    if crew_id.is_some_and(|crew| record.crew_id != crew) {
                        // Another crew's merge: its own lead or the person decides. This caller records nothing about it.
                        None
                    } else {
                        let off = self.merge_mode(&record.task_id)? == crate::crew::Mode::Off;
                        let why = if off {
                            "Autopilot is Off. A person must request the corrective PR."
                        } else {
                            "The default branch fails after this merge. A person chooses whether to publish the corrective PR."
                        };
                        self.store.set_merge_watch(&record.task_id, "broken")?;
                        let body = with_certain_run(
                            with_failing_check(
                                json!({ "why": why, "asks": true, "certain": true }),
                                failing_check.as_ref(),
                            ),
                            failing_check.as_ref(),
                        );
                        self.merge_event(&record.task_id, "main_broken", &body);
                        if off {
                            self.store
                                .set_merge_needs_person(&record.task_id, Some(why))?;
                            self.merge_event(
                                &record.task_id,
                                "person_told",
                                &json!({ "about": "main_broken", "why": why }),
                            );
                            None
                        } else {
                            Some(record.task_id)
                        }
                    }
                }
            };
            Ok(culprit)
        }
        .await;
        let culprit = watched?;
        drop(serial);
        if let Some(parent) = culprit {
            // Local verification only. A forge write follows a person's Revert answer and nothing else.
            match self
                .prepare_and_verify_forge_correction(&parent, target, "watch", now)
                .await
            {
                Ok(_) => {
                    self.store.set_merge_needs_person(
                        &parent,
                        Some("A verified corrective PR is ready. Choose Revert to publish it."),
                    )?;
                }
                Err(error) => {
                    self.store.set_merge_needs_person(
                        &parent,
                        Some("The corrective PR needs a person. Open the corrective task proof."),
                    )?;
                    tracing::warn!(%error,"a proven forge break could not prepare its corrective PR");
                }
            }
        }
        self.store.finish_crew_merge_watch(&identity)?;
        claim.completed = true;
        self.crew_deliver_merge_notices(now)
    }

    /// One owned future, with no spawned children or OS schedule. The service must opt in and await it on shutdown.
    pub async fn run_crew_merge_watch(
        self: &Arc<Self>,
        stop: tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        if !self.crew_enabled() {
            return Ok(());
        }
        if self.config.crew_merge_watch_interval.is_some_and(|every| {
            !(Duration::from_secs(60)..=Duration::from_secs(86400)).contains(&every)
        }) {
            return Err(CoreError::Invalid(
                "Crew watch interval must be 60 seconds to 24 hours".into(),
            ));
        }
        let stagger = if cfg!(test) {
            Duration::ZERO
        } else {
            self.config
                .crew_merge_watch_interval
                .map_or(Duration::from_secs(15), |d| {
                    (d / 2).min(Duration::from_secs(15))
                })
        };
        if !stagger.is_zero() {
            tokio::select! {
                biased;
                _ = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(stagger) => {}
            }
        }
        // Startup reconciles already-requested effects even with the periodic schedule off.
        tokio::select! { biased; _ = stop.cancelled() => return Ok(()), result = self.crew_merge_watch_tick() => result? }
        let Some(every) = self.config.crew_merge_watch_interval else {
            return Ok(());
        };
        let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = stop.cancelled() => return Ok(()),
                _ = timer.tick() => {}
            }
            tokio::select! {
                biased;
                _ = stop.cancelled() => return Ok(()),
                result = self.crew_merge_watch_tick() => result?,
            }
        }
    }

    async fn crew_merge_watch_tick(self: &Arc<Self>) -> Result<()> {
        // Local entries a crash left `merging` (the startup tick is the first); a forge entry is left to its own reconcile below.
        if let Err(error) = self.recover_crew_merging(crate::util::unix_now()).await {
            tracing::warn!(%error, "merges a crash interrupted could not be recovered");
        }
        if let Err(error) = self
            .recover_crew_forge_merges(crate::util::unix_now())
            .await
        {
            tracing::warn!(%error, "Crew forge intent reconciliation needs another observation");
        }
        if let Err(error) = self.resume_forge_corrections(crate::util::unix_now()).await {
            tracing::warn!(%error, "Crew correction resume needs another observation");
        }
        let mut targets = std::collections::BTreeSet::new();
        for record in self.store.crew_all_merges()? {
            if self.store.crew_forge_merge(&record.task_id)?.is_some() {
                targets.insert((record.repo, record.branch));
            }
        }
        if targets.len() > 32 {
            return Err(CoreError::Invalid(
                "Crew watch is limited to 32 forge targets per service".into(),
            ));
        }
        for (repo, branch) in targets {
            let target = MergeTarget {
                repo: repo.into(),
                branch,
                owed: None,
            };
            // Holds the whole watch and correction chain; boxed to keep it off this tick's stack.
            let watched =
                Box::pin(self.crew_watch_forge_main(&target, None, crate::util::unix_now())).await;
            if let Err(error) = watched {
                tracing::warn!(%error, "Crew forge watch needs another observation");
            }
        }
        self.crew_deliver_merge_notices(crate::util::unix_now())
    }

    /// Daily digest, one overdue notice per due window and one break notice per merge.
    /// Notice text is code-authored and contains no check commands or answer keys.
    ///
    /// The digest is due at most once per local day, at or after the stored send time
    /// (`merge::digest`). Its dedupe receipt carries that local day in the stored identity, so a
    /// restart the same day sends nothing again, and a day with nothing to say sends nothing at all.
    /// With no offset stored yet the digest sends nothing: the local time cannot be resolved.
    pub fn crew_deliver_merge_notices(&self, now: i64) -> Result<()> {
        self.crew_preview_only()?;
        let digest = self.autopilot_digest(now, Some(24))?;
        let digest_day = self.crew_digest_due_day(now)?;
        for record in self.store.crew_all_merges()? {
            let run = self
                .store
                .crew_run(&record.task_id)?
                .ok_or_else(|| CoreError::NotFound("merge lead".into()))?;
            let deliver = |identity: String, text: String| -> Result<()> {
                let text = redact(&text);
                refuse_secret(&serde_json::json!({"notice": text}))
                    .map_err(|e| CoreError::Invalid(e.message))?;
                self.store.crew_merge_notice(
                    &identity,
                    &record.task_id,
                    &run.lead_thread_id,
                    &text,
                )?;
                Ok(())
            };
            if !digest.quiet
                && let Some(day) = digest_day
            {
                deliver(
                    format!("digest:{}:{day}", run.lead_thread_id),
                    format!(
                        "Crew daily digest: {} merged in the last day; {} reverted; {} waiting for review; {} overdue; {} need a person.",
                        digest.merged_count,
                        digest.reverted_count,
                        digest.waiting_review,
                        digest.overdue,
                        digest.needs_person
                    ),
                )?;
            }
            if record.review_state == "waiting" && record.due_unix.is_some_and(|due| now > due) {
                deliver(
                    format!(
                        "overdue:{}:{}",
                        record.task_id,
                        record.due_unix.unwrap_or_default()
                    ),
                    format!(
                        "Crew review overdue: task {} ({}) is waiting for your review.",
                        record.task_id, record.risk
                    ),
                )?;
            }
            if record.needs_person.is_some() {
                deliver(
                    format!("break:{}:{}", record.task_id, record.merge_commit),
                    format!(
                        "Crew needs your review of task {}: the merged result needs a person. Open the Review queue for its proof.",
                        record.task_id
                    ),
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::WatchClaim;
    use orbyn_contracts::CrewObject;

    #[tokio::test]
    async fn dropped_watch_future_releases_its_claim_for_the_same_epoch() {
        let dir = crate::testing::TempDir::new();
        let store =
            crate::store::Store::open(&dir.path().join("watch.sqlite3"), "same-epoch").unwrap();
        let CrewObject::Brief(brief) = CrewObject::parse(
            &serde_json::from_str(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../docs/crew/protocol/schemas/examples/brief.valid.basic.json"
            )))
            .unwrap(),
        )
        .unwrap() else {
            panic!("brief fixture")
        };
        let CrewObject::AnswerKey(key) = CrewObject::parse(
            &serde_json::from_str(include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../docs/crew/protocol/schemas/examples/answer-key.valid.basic.json"
            )))
            .unwrap(),
        )
        .unwrap() else {
            panic!("key fixture")
        };
        let task = store.create_crew_task(&brief, &key, "run-01").unwrap();
        let identity = "watch:owned-fixture:main:commit";
        let (signal, reached) = tokio::sync::oneshot::channel();
        let mut abandoned = Box::pin(async {
            assert!(store.claim_crew_merge_watch(identity, &task.id).unwrap());
            let _claim = WatchClaim {
                store: &store,
                identity,
                completed: false,
            };
            signal.send(()).unwrap();
            std::future::pending::<()>().await;
        });
        tokio::select! { _ = &mut abandoned => panic!("the fixture should be waiting"), _ = reached => {} }
        assert!(!store.claim_crew_merge_watch(identity, &task.id).unwrap());
        drop(abandoned);
        assert!(store.claim_crew_merge_watch(identity, &task.id).unwrap());
        let mut complete = WatchClaim {
            store: &store,
            identity,
            completed: false,
        };
        store.finish_crew_merge_watch(identity).unwrap();
        complete.completed = true;
        drop(complete);
        assert!(!store.claim_crew_merge_watch(identity, &task.id).unwrap());
    }
}
