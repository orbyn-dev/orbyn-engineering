use std::sync::Arc;

use orbyn_contracts::{
    AnswerKey, Brief, CheckKind, CrewError, CrewId, CrewObject, CrewToken, ErrorCode, RouteDecision,
};
use serde_json::{Value, json};

use super::repo_checks::inherit_repo_checks;
use super::{Launch, Links, TaskBinding, member_of};
use crate::app::Core;
use crate::crew::capacity::{PausedKind, PausedTrigger, Priority};
use crate::crew::classes::Routed;
use crate::crew::guard::{key_labeled, refuse_leak_in, refuse_secret};
use crate::crew::leases::{Grant, internal, is_reviewer, refuse_protected};
use crate::crew::lessons::LessonBrief;
use crate::crew::router::{RouteFailure, RouteInput, route};
use crate::crew::score::EvalHistory;
use crate::crew::tool::invalid;

fn validate_launch_objects(brief: &Brief, key: &AnswerKey, links: &Links) -> Result<(), CrewError> {
    // Only the core's recorded fix launch may install this internal byte check.
    for check in &key.checks {
        if check.id.as_str() == "chk-fix-touched" || check.params["name"] == "crew-fix-touched" {
            let Some(fix) = &links.fix else {
                return Err(invalid(
                    "the internal byte check is reserved for a core fix task",
                ));
            };
            if fix.fix_task_id != brief.id.as_str()
                || !matches!(check.kind, CheckKind::RepoRequired)
                || check.id.as_str() != "chk-fix-touched"
                || check.params["name"] != "crew-fix-touched"
                || check.params["note"].as_str().is_none_or(|digest| {
                    digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit())
                })
            {
                return Err(invalid(
                    "the internal byte check does not match its fix task",
                ));
            }
        }
    }
    // H2 on what the core wrote as well as what the lead sent.
    refuse_secret(&CrewObject::Brief(brief.clone()).to_value())?;
    refuse_secret(&CrewObject::AnswerKey(key.clone()).to_value())?;
    // H11: nothing the worker may write is a file the checks use.
    let writes: Vec<_> = brief.write_paths().collect();
    refuse_protected(&writes, &key.protected_paths)?;
    // H1: the brief the worker reads holds nothing of the key.
    refuse_leak_in(
        &CrewObject::Brief(brief.clone()).to_value(),
        "brief",
        &key_labeled(key),
    )?;
    if is_reviewer(brief) && !writes.is_empty() {
        return Err(CrewError::new(
            ErrorCode::NotAuthorized,
            "a review brief asks for no write files; a reviewer is never given a write lease",
        ));
    }
    Ok(())
}

impl Core {
    /// Starts a task: the checks every start passes (H1, H2, H10, H11), the stored task, the route, the
    /// leases and the worker's run through `delegate`. `crew_start` and the review lanes and fixes of
    /// [`crate::crew::review`] all come through here, so a brief the core writes is validated like the lead's.
    pub(in crate::crew) async fn launch_crew_task(
        self: &Arc<Self>,
        launch: Launch<'_>,
    ) -> Result<Value, CrewError> {
        self.launch_bound_task(launch, TaskBinding::Unbound).await
    }

    pub(in crate::crew) async fn launch_crew_task_with_plan(
        self: &Arc<Self>,
        launch: Launch<'_>,
        plan_step: Option<&orbyn_contracts::CrewPlanStepRef>,
    ) -> Result<Value, CrewError> {
        let binding = plan_step.map_or(TaskBinding::Unbound, TaskBinding::PlanStep);
        self.launch_bound_task(launch, binding).await
    }

    pub(super) async fn launch_bound_task(
        self: &Arc<Self>,
        launch: Launch<'_>,
        binding: TaskBinding<'_>,
    ) -> Result<Value, CrewError> {
        let (candidate, plan_step) = match binding {
            TaskBinding::Unbound => (None, None),
            TaskBinding::PlanStep(step) => (None, Some(step)),
            TaskBinding::Goal(candidate) => (Some(candidate), None),
        };
        let Launch {
            lead: thread,
            now: created_at,
            brief,
            key,
            role,
            lane,
            lane_keeps_lead,
            author_engine,
            prefix,
            prompt,
            links,
        } = launch;
        // Review callers may already have selected a correction checkout; policy uses the persisted lead.
        let bus_lead = self.store.thread(&thread.id).map_err(internal)?;
        if bus_lead.project_id != thread.project_id {
            return Err(invalid(
                "crew bus repository binding changed or is untrusted",
            ));
        }
        let selected_thread = if let Some(subject) = links.correction_subject.as_deref() {
            if links
                .review
                .as_ref()
                .is_none_or(|review| review.subject_id != subject)
            {
                return Err(invalid(
                    "a corrective checkout is reserved for its recorded review",
                ));
            }
            Some(self.correction_review_thread(thread, subject).await?)
        } else {
            None
        };
        if bus_lead.cwd != thread.cwd {
            let recorded_correction = match (
                links.correction_subject.as_deref(),
                selected_thread.as_ref(),
            ) {
                (Some(subject), Some(selected)) => {
                    selected.cwd == thread.cwd
                        && self
                            .store
                            .crew_correction_for_task(subject)
                            .map_err(internal)?
                            .is_some()
                }
                _ => false,
            };
            if !recorded_correction {
                return Err(invalid(
                    "crew bus repository binding changed or is untrusted",
                ));
            }
        }
        // The caller can name a review batch, never a path. Resolve only after
        // validating the persisted bus lead, and keep its identity for policy.
        let team = Box::pin(self.team_review_checkout(&bus_lead, &brief))
            .await
            .map_err(invalid)?;
        if team.is_some()
            && (candidate.is_some()
                || links.review.is_some()
                || links.fix.is_some()
                || selected_thread.is_some())
        {
            return Err(invalid(
                "Team verification requires a separate read-only task",
            ));
        }
        let team_thread = team.as_ref().map(|checkout| {
            let mut selected = bus_lead.clone();
            selected.cwd = checkout.cwd.clone();
            selected.worktree = None;
            selected
        });
        let thread = team_thread
            .as_ref()
            .or(selected_thread.as_ref())
            .unwrap_or(thread);
        validate_launch_objects(&brief, &key, &links)?;
        let member = member_of(prefix, &brief)?;
        let run_id = CrewId::new(crate::util::new_id()).map_err(invalid)?;
        // One start at a time, so two briefs cannot both be granted the same paths.
        let _one_at_a_time = self.crew.starts.lock().await;
        // Before anything is stored, routed or started: a crew that spent its turn budget starts
        // no new task, and one whose budget or spend cannot be read starts none either. It never
        // stops a task already running.
        self.refuse_spent_turn_budget(brief.crew_id.as_str())?;
        // Before anything is stored, routed or started: a lead whose volume is low on disk starts no worker.
        self.refuse_low_disk_at(std::path::Path::new(&thread.cwd), None)
            .await?;
        self.crew_start_bus_limits(&bus_lead).await?;
        let now = crate::util::unix_now();
        // Before anything is stored: when no allowed engine is left because the run start would refuse the ones that are, the
        // start is refused here with the reason, and no task, lease, run or ledger row exists.
        let machine = self
            .crew_machine(Some(&thread.project_id))
            .await
            .map_err(|e| invalid(e.public_message()))?;
        self.refuse_unrunnable_route(
            &RouteInput {
                brief: &brief,
                run_id: run_id.clone(),
                created_at: created_at.clone(),
                role,
                lane: lane.clone(),
                lane_keeps_lead,
                author_engine: author_engine.clone(),
                lead_engine: CrewToken::new(thread.engine.clone()).ok(),
                default_engine: machine.default_engine.clone(),
                classes: None,
            },
            &machine.views,
            &thread.project_id,
        )?;
        // H10: the live-lease check below and the grants it allows are one step with every other
        // grant, so a member's request cannot slip between them.
        let _lease_granting = self.crew.lease_grants.lock().await;
        self.refuse_lease_conflict(&brief, &member, now)?;
        // A goal's formal task and its review lanes trust the pre-integration rules,
        // while classification still covers every path in the integrated tree.
        let reviewed = self.goal_review_base(thread, links.review.as_ref()).await?;
        let subject = candidate
            .map(|c| (c.goal.baseline_head.as_str(), c.head))
            .or_else(|| {
                reviewed
                    .as_ref()
                    .map(|(base, head)| (base.as_str(), head.as_str()))
            });
        let (base, classes) = self
            .crew_path_classes_at(thread, &brief, true, subject)
            .await;
        // Classes describe the current candidate. Diff checks and inherited
        // repository checks must start before the builder's committed changes.
        let base = team.as_ref().map(|checkout| checkout.base.clone()).or(base);
        // Issue #795: the repository's own checks join the key of every task that writes, read at the commit
        // this task starts from. It is added here, after H1, H2 and H11 above, and before anything is stored:
        // the check holds fixed text and none of the file's lines, so no text from the repository can reach
        // the key, the brief or a secret scan, and the file is read again at that commit when it runs.
        let mut key = key;
        inherit_repo_checks(thread, &brief, &mut key, base.as_deref()).await?;
        // KC5 slice 2: the lessons this worker's brief carries. Chosen here, after H1, H2 and H11 and before anything
        // is stored, so their use is counted in the transaction that stores the brief; they never join the `Brief`
        // object, so routing, the leases and the checks cannot read them. A review lane's prompt is its own, not the
        // brief: the recorded review link is what decides that, so a caller cannot forget to pass a prompt and leak
        // lessons into a reviewer.
        let lessons = if prompt.is_none() && links.review.is_none() {
            self.crew_lessons_brief(&thread.project_id, &key)
        } else {
            LessonBrief::none()
        };
        let trigger = links.crew_started.then(|| {
            links.trigger.clone().unwrap_or_else(|| {
                tracing::warn!(
                    "a Crew-started launch named no trigger, so its held row is kind unknown"
                );
                PausedTrigger {
                    kind: PausedKind::Unknown,
                    key: brief.id.as_str().to_owned(),
                }
            })
        });
        // Before anything is stored: a background crew's start is refused when the engine the router would give the run has
        // spent the crew's daily budget (PR 2). It comes before the capacity pause, which would hold the event: a daily
        // refusal is never queued.
        if links
            .trigger
            .as_ref()
            .is_some_and(|trigger| trigger.kind == PausedKind::Background)
        {
            self.refuse_background_daily(
                &RouteInput {
                    brief: &brief,
                    run_id: run_id.clone(),
                    created_at: created_at.clone(),
                    role,
                    lane: lane.clone(),
                    lane_keeps_lead,
                    author_engine: author_engine.clone(),
                    lead_engine: CrewToken::new(thread.engine.clone()).ok(),
                    default_engine: machine.default_engine.clone(),
                    classes: Some(&classes),
                },
                &machine.views,
                &thread.project_id,
                &thread.id,
            )?;
        }
        self.capacity_start_check(
            &thread.project_id,
            links.crew_started.then_some((Priority::Low, true)),
            trigger.as_ref(),
        )?;
        if let Some(c) = candidate {
            self.validate_goal_candidate_start(thread, c).await?;
        }
        let task = self
            .store
            .create_crew_task_with_plan(
                &brief,
                &key,
                run_id.as_str(),
                &lessons.used,
                &lessons.left_out,
                plan_step,
            )
            .map_err(internal)?;
        self.capacity_mark_started(&task.id, links.crew_started);
        self.capacity_held_started(&thread.project_id, trigger.as_ref());
        self.store
            .add_crew_run(&task.id, &thread.id, member.as_str())
            .map_err(internal)?;
        if let Some(c) = candidate
            && let Err(error) = self
                .store
                .bind_crew_goal_subject(&thread.id, &task.id, &c.goal, c.head)
        {
            self.crew_needs_person(&task.id, &error.public_message(), false);
            return Err(internal(error));
        }
        if let Some(review) = &links.review {
            self.store.add_crew_review(review).map_err(internal)?;
        }
        if let Some(reason) = links.protocol.unavailable() {
            // A saved protocol selection that no longer resolves or is no longer offered holds
            // the task for a person, exactly as a route refusal does; no worker thread starts.
            self.crew_needs_person(&task.id, reason, false);
            return Ok(json!({
                "task": task.id,
                "run": task.run_id,
                "state": "needs_person",
                "routed": false,
                "refusal": {
                    "message": reason,
                    "requested": null,
                    "rejected": [],
                },
            }));
        }
        // A correction review keeps the checkout it recorded for its subject, so whether this start
        // gives its worker a checkout of its own (#436) is decided here, before the baselines: they
        // describe the checkout the worker's checks read.
        let correction_subject = match self.correction_subject_of(brief.id.as_str()) {
            Ok(subject) => subject,
            Err(error) => {
                // The task and its worker row exist, so a failed read settles the start like any other
                // refusal here, rather than leaving a `briefed` task that no one is working on. The
                // person is told this error's message, as they are when a worker cannot start: the
                // same failure, the same outcome for whoever is watching the task.
                self.crew_needs_person(&task.id, &error.message, false);
                return Err(error);
            }
        };
        // The protected files and the index flags are the record of the checkout the verifier reads:
        // `run.worktree` when the worker has a checkout of its own, the lead's checkout when it runs
        // there. A worker with its own checkout is recorded from it further down, as soon as it
        // exists and before its thread does, so the record and the checkout the checks read are one
        // checkout; taken from the lead's, they name another directory and the verifier refuses the
        // worker's and runs no check at all ("the index flags were recorded for another directory
        // than the one checked"). A worker that runs in the lead's checkout — every start with the
        // flag off — is recorded from it here, exactly as before.
        let own_checkout = self.writer_worktree_wanted(&brief, correction_subject.as_deref());
        if !own_checkout {
            self.record_crew_baselines(&task.id, &thread.cwd, &key.protected_paths)
                .await?;
        }

        let input = RouteInput {
            brief: &brief,
            run_id: run_id.clone(),
            created_at,
            role,
            lane,
            lane_keeps_lead,
            author_engine,
            lead_engine: CrewToken::new(thread.engine.clone()).ok(),
            default_engine: machine.default_engine.clone(),
            classes: Some(&classes),
        };
        let router_config = match self.crew_router_config_with_mappings(&thread.project_id) {
            Ok(config) => config,
            Err(error) => {
                self.crew_needs_person(&task.id, &error.message, false);
                return Err(error);
            }
        };
        let mut decision = match route(
            &input,
            &machine.views,
            &router_config,
            &EvalHistory::default(),
        ) {
            Ok(decision) => decision,
            Err(RouteFailure::Invalid(error)) => {
                self.crew_needs_person(&task.id, &error.message, false);
                return Err(error);
            }
            Err(RouteFailure::Refused(refusal)) => {
                // The whole list of rejections is kept with the task, not only the sentence.
                if let Err(error) = self.record_route_class(
                    &task.id,
                    &task.crew_id,
                    &classes,
                    &refusal.rejected,
                    &Routed::Refused {
                        message: &refusal.message,
                        requested: refusal.requested.as_ref(),
                    },
                ) {
                    tracing::warn!(%error, "could not write a routing's ledger row");
                }
                self.crew_needs_person(&task.id, &refusal.message, false);
                return Ok(json!({
                    "task": task.id,
                    "run": task.run_id,
                    "state": "needs_person",
                    "routed": false,
                    "refusal": {
                        "message": refusal.message,
                        "requested": refusal.requested,
                        "rejected": refusal.rejected,
                    },
                }));
            }
        };
        if let Err(error) = self
            .admit_review_route(
                thread,
                links.review.as_ref(),
                &mut decision,
                &machine.views,
                now,
            )
            .await
        {
            self.crew_needs_person(&task.id, &error.message, false);
            return Err(error);
        }
        if let Err(error) = crate::crew::start::reconcile_route(&mut decision, &links.protocol) {
            self.crew_needs_person(&task.id, &error.message, false);
            return Err(error);
        }
        self.route_crew_task(&task.id, &decision)?;
        // The row names the engine only once the decision is stored, so a failed route leaves no row that says one was chosen. A
        // decision with no record is not one: if the row cannot be written, the task waits for a person.
        if let Err(error) = self.record_route_class(
            &task.id,
            &task.crew_id,
            &classes,
            &decision.rejected,
            &Routed::Chosen(decision.engine.as_str()),
        ) {
            self.crew_needs_person(
                &task.id,
                "The routing could not be recorded in the ledger, so nothing was started.",
                false,
            );
            return Err(internal(error));
        }
        let leases = match (Grant {
            brief: &brief,
            run_id: &run_id,
            holder: &member,
            now,
        })
        .leases()
        {
            Ok(leases) => leases,
            Err(error) => {
                self.crew_needs_person(&task.id, &error.message, false);
                return Err(error);
            }
        };
        for lease in leases {
            if let Err(error) = self.store.add_crew_lease_grant(&task.id, &lease) {
                let err = internal(error);
                let _ = self.release_crew_leases(&task.id);
                self.crew_needs_person(&task.id, &err.message, false);
                return Err(err);
            }
        }
        drop(_lease_granting);
        // A fix uses up its finding's one only once the start is accepted (routed, and its files granted).
        if let Some(fix) = &links.fix
            && let Err(error) = self.store.add_crew_fix(fix)
        {
            let err = internal(error);
            let _ = self.release_crew_leases(&task.id);
            self.crew_needs_person(&task.id, &err.message, false);
            return Err(err);
        }
        if let Some((_, head)) = subject
            && self.clean_goal_delivery_head(thread).await.ok().as_deref() != Some(head)
        {
            if let Some(fix) = &links.fix {
                let _ = self.store.remove_crew_fix(&fix.finding_id);
            }
            let _ = self.release_crew_leases(&task.id);
            let why = "The goal checkout changed before the worker could start.";
            self.crew_needs_person(&task.id, why, false);
            return Err(invalid(why));
        }
        // The reviewer receives the subject's original policy and diff, but its own
        // zero-write check measures edits since the exact integrated commit.
        let worker_base = reviewed
            .as_ref()
            .map(|(_, head)| head.as_str())
            .or(base.as_deref());
        match self
            .start_crew_worker(
                thread,
                &brief,
                &decision,
                &member,
                prompt,
                worker_base,
                lessons.block.as_deref(),
                correction_subject.as_deref(),
                team.as_ref(),
                &key.protected_paths,
                links.protocol.selection(),
            )
            .await
        {
            Ok(worker) => {
                self.watch_crew_budget(&task.id, crate::crew::recover::timer(brief.budget.minutes));
                Ok(json!({
                "task": task.id,
                "run": task.run_id,
                "state": "running",
                "routed": true,
                "worker": worker,
                "route": {
                    "engine": decision.engine,
                    "model": decision.model,
                    "tier": decision.tier,
                    "role": decision.role,
                    "lane": decision.lane,
                    "effort": decision.effort,
                    "reasons": decision.reasons,
                    "rejected": decision.rejected,
                },
                }))
            }
            Err(error) => {
                if let Some(fix) = &links.fix {
                    let _ = self.store.remove_crew_fix(&fix.finding_id);
                }
                let _ = self.release_crew_leases(&task.id);
                self.crew_needs_person(&task.id, &error.message, false);
                Err(error)
            }
        }
    }

    /// Stores a decision with its task and moves the task `briefed` (or `needs_person`) to
    /// `routed` (SPEC.md section 6). A move the lifecycle does not allow is refused.
    pub fn route_crew_task(
        &self,
        task_id: &str,
        decision: &RouteDecision,
    ) -> Result<(), CrewError> {
        self.store_route_decision(task_id, decision)
            .map_err(|e| invalid(e.public_message()))?;
        self.store
            .move_crew_task(task_id, "routed", None)
            .map(|_| ())
            .map_err(|e| CrewError::new(ErrorCode::InvalidTransition, e.public_message()))
    }
}
