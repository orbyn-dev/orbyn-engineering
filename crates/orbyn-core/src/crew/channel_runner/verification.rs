//! Independent review for persistent Crew bots. Channel task IDs name scheduler
//! items, never protocol tasks. The lead explicitly binds a verification brief
//! to the current builder batch. Only the core reads the key and code evidence.

use std::collections::HashSet;
use std::path::Path;

use orbyn_contracts::{
    AnswerKey, BriefInput, CheckOutcome, CrewCommit, CrewHash, Evidence, Gate, GateDecider,
    GateDecision, GateStage, ThreadChannelState,
};
use serde::Deserialize;

use super::{ActiveChannelBotRun, Core, ReviewVerdict};
use crate::crew::{index_flags, verify};
use crate::source_control::git::git_hardened_capped;

#[derive(Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case", deny_unknown_fields)]
enum Review {
    Approve {
        #[serde(rename = "reviewId")]
        review_id: String,
        task: CrewHash,
        commit: CrewCommit,
        summary: String,
    },
    RequestChanges {
        #[serde(rename = "reviewId")]
        review_id: String,
        summary: String,
    },
}

const INVALID: &str =
    "Return one structured review for this batch with a summary and explicit verdict.";
const MISSING: &str = "The linked Crew task lacks matching, complete, passing check evidence.";
const STALE: &str = "The builder candidate is missing, changed, dirty or still in use. Review a clean current commit.";

pub(super) fn instructions(id: &str) -> String {
    format!(
        r#"

IndependentReviewGate: review batch {id}. Return exactly one JSON object, without fences.
For findings use {{"verdict":"request_changes","reviewId":"{id}","summary":"<findings>"}}.
For approval use {{"verdict":"approve","reviewId":"{id}","task":"<linked Crew protocol task ID, sha256:...>","commit":"<full reviewed commit>","summary":"<scope and findings>"}}.
Only approve what you independently reviewed. If the verification task or commit is unavailable, explain the gap instead. Never invent identifiers."#
    )
}

/// Constructed only after reading the linked task and every current checkout.
pub(in crate::crew) struct VerifiedReview(String);

impl VerifiedReview {
    pub(in crate::crew) fn review_id(&self) -> &str {
        &self.0
    }
}

fn covers_key(
    key: &AnswerKey,
    run_id: &str,
    commit: &CrewCommit,
    gates: &[Gate],
    evidence: &[Evidence],
) -> bool {
    let Some(gate) = gates.iter().rev().find(|g| g.stage == GateStage::Checks) else {
        return false;
    };
    if gate.decided_by != GateDecider::Code
        || gate.decision != GateDecision::Pass
        || gate.subject != key.brief
        || gate.crew_id != key.crew_id
        || gate.run_id.as_str() != run_id
        || gate.evidence.len() != key.checks.len()
        || key.checks.is_empty()
    {
        return false;
    }

    // The verifier annotates dirty evidence with a disclaimer. Comparing the
    // complete declared limit also rejects truncated or expanded disclaimers.
    let mut seen = HashSet::new();
    key.checks.iter().all(|check| {
        seen.insert(check.id.as_str())
            && evidence
                .iter()
                .rev()
                .find(|e| e.check == check.id)
                .is_some_and(|e| {
                    e.commit == *commit
                        && e.crew_id == key.crew_id
                        && e.run_id.as_str() == run_id
                        && e.outcome == CheckOutcome::Pass
                        && gate.evidence.contains(&e.id)
                        && e.proves == check.proves
                        && e.does_not_prove.as_str().chars().count() < 1000
                        && e.does_not_prove.as_str()
                            == check
                                .does_not_prove
                                .as_ref()
                                .map_or("Anything this check does not run.", |limit| limit.as_str())
                })
    })
}

pub(super) async fn current_checkout(root: &Path, expected: &CrewCommit) -> bool {
    !expected.as_str().bytes().all(|b| b == b'0')
        && verify::head(root).await.as_ref() == Some(expected)
        && index_flags::flagged(root)
            .await
            .is_ok_and(|flags| flags.is_empty())
        && git_hardened_capped(
            root,
            &[
                "status",
                "--porcelain",
                "--untracked-files=normal",
                "--ignore-submodules=none",
            ],
            4096,
        )
        .await
        .is_ok_and(|status| status.is_empty())
        && verify::head(root).await.as_ref() == Some(expected)
}

impl Core {
    async fn check_review_proof(
        &self,
        active: &ActiveChannelBotRun,
        review_id: &str,
        builders: &[String],
        task_id: &str,
        commit: &CrewCommit,
    ) -> Result<VerifiedReview, &'static str> {
        let lead = active.parent_thread_id.as_str();
        let store = &self.store;
        let task = store
            .crew_task(task_id)
            .map_err(|_| MISSING)?
            .ok_or(MISSING)?;
        let run = store
            .crew_run(task_id)
            .map_err(|_| MISSING)?
            .ok_or(MISSING)?;
        if task.state != "passed"
            || task.crew_id != lead
            || run.lead_thread_id != lead
            || run.task_id != task_id
            || run.verifying_since.is_some()
            || store
                .crew_project_of_task(task_id)
                .map_err(|_| MISSING)?
                .as_deref()
                != Some(active.project_id.as_str())
            || store.require_trusted_crew_task(task_id).is_err()
            || self.refuse_open_worker(task_id).is_err()
        {
            return Err(MISSING);
        }
        let brief = store
            .crew_brief(task_id)
            .map_err(|_| MISSING)?
            .ok_or(MISSING)?;
        let marker = format!("team-review:{review_id}");
        if brief.kind != orbyn_contracts::BriefKind::Test
            || brief
                .files
                .iter()
                .any(|grant| grant.mode == orbyn_contracts::LeaseMode::Write)
            || !brief
                .inputs
                .iter()
                .any(|input| matches!(input, BriefInput::Text { text } if text.as_str() == marker))
        {
            return Err(MISSING);
        }
        let key = store
            .crew_answer_key(task_id)
            .map_err(|_| MISSING)?
            .ok_or(MISSING)?;
        if key.brief.as_str() != task_id || key.crew_id.as_str() != lead || builders.is_empty() {
            return Err(MISSING);
        }

        let parent = store.thread(lead).map_err(|_| STALE)?;
        let checkout = Box::pin(self.team_review_checkout(&parent, &brief))
            .await?
            .ok_or(STALE)?;
        if checkout.commit != *commit
            || run.worktree.as_deref() != Some(checkout.cwd.as_str())
            || run.base_commit.as_deref() != Some(checkout.base.as_str())
        {
            return Err(STALE);
        }
        let gates = store.crew_gates(task_id).map_err(|_| MISSING)?;
        let evidence = store.crew_evidence(task_id).map_err(|_| MISSING)?;
        let reviewer_enabled = self
            .ready_team_profile_for_thread(&parent)
            .is_some_and(|profile| {
                profile.roster.iter().any(|bot| {
                    bot.enabled
                        && bot.id == active.bot_id
                        && bot.role == orbyn_contracts::CrewBotRole::Reviewer
                })
            });
        if !reviewer_enabled
            || store.require_trusted_crew_task(task_id).is_err()
            || !covers_key(&key, &task.run_id, commit, &gates, &evidence)
        {
            return Err(MISSING);
        }
        Ok(VerifiedReview(review_id.to_owned()))
    }

    pub(super) async fn finish_channel_review(
        &self,
        active: &ActiveChannelBotRun,
        review_id: &str,
        builders: &[String],
        response: Option<&str>,
    ) -> Result<String, String> {
        let lead = &active.parent_thread_id;
        let review =
            serde_json::from_str::<Review>(response.ok_or(INVALID)?).map_err(|_| INVALID)?;
        let (verdict, summary, candidate) = match review {
            Review::RequestChanges {
                review_id: id,
                summary,
            } if id == review_id => (ReviewVerdict::RequestChanges, summary, None),
            Review::Approve {
                review_id: id,
                summary,
                task,
                commit,
            } if id == review_id => (ReviewVerdict::Approve, summary, Some((task, commit))),
            _ => return Err(INVALID.into()),
        };
        if summary.trim().is_empty() {
            return Err(INVALID.into());
        }
        let state = self
            .crew_channels
            .record_review_verdict(lead, review_id, &active.bot_id, verdict)
            .map_err(|err| err.public_message())?;
        let Some((task, commit)) = candidate else {
            return Ok(format!("Changes requested. {summary}"));
        };
        if state != ThreadChannelState::Verifying {
            return Err(STALE.into());
        }
        let proof = self
            .check_review_proof(active, review_id, builders, task.as_str(), &commit)
            .await?;
        self.crew_channels
            .record_verified_review(lead, proof)
            .map_err(|err| err.public_message())?;
        // Link the verified review approval to any matching project decisions on this commit.
        // Scope strictly by changed/owned paths (never LLM-authored review summary prose).
        if !active.owned_paths.is_empty() {
            let mut seen = HashSet::new();
            let input = crate::crew::decisions::DecisionResolutionInput {
                project_id: &active.project_id,
                task_text: "",
                owned_paths: &active.owned_paths,
                impacted_symbols: &[],
                current_revision: Some(commit.as_str()),
            };
            match self.resolve_decisions_for_task(&input, &mut seen) {
                Ok(resolution) if !resolution.matches.is_empty() => {
                    let version_ids: Vec<String> = resolution
                        .matches
                        .into_iter()
                        .map(|m| m.version_id)
                        .collect();
                    let uri = format!("crew://review/{review_id}/task/{task}");
                    if let Err(error) = self.record_verification_decision_evidence(
                        &active.project_id,
                        &version_ids,
                        "independent_review",
                        orbyn_contracts::DecisionEvidenceCheckKind::ReviewVerdict,
                        commit.as_str(),
                        true,
                        Some(&uri),
                    ) {
                        tracing::debug!(
                            %error,
                            review_id = %review_id,
                            task = %task,
                            "could not link independent review approval to project decisions"
                        );
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::debug!(
                        %error,
                        review_id = %review_id,
                        "could not resolve project decisions for verified review"
                    );
                }
            }
        }
        Ok(format!(
            "Independent review approved. Crew task {task} passed all keyed checks at {commit}. {summary}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::Stamper;
    use crate::crew::channel_runner::tests::{stub_core, test_bot, test_profile};
    use crate::store::{NewProject, NewThread};
    use crate::testing::{TempDir, run_git};
    use orbyn_contracts::{
        BotEffort, CrewBotRole, CrewId, CrewMember, CrewToken, DelegationOrigin,
    };
    use serde_json::json;

    #[test]
    fn only_structured_reviews_can_express_approval() {
        for malformed in [
            "",
            "APPROVE",
            "I would not approve",
            r#"{"verdict":"approve","reviewId":"a","summary":"fine"}"#,
            r#"{"verdict":"request_changes","reviewId":"a","summary":"x","unexpected":true}"#,
            r#"{"verdict":"request_changes","reviewId":"a","summary":"x"} APPROVE"#,
            r#"{"verdict":"approve","verdict":"request_changes","reviewId":"a","summary":"x"}"#,
        ] {
            assert!(
                serde_json::from_str::<Review>(malformed).is_err(),
                "{malformed}"
            );
        }
        assert!(matches!(
            serde_json::from_str::<Review>(
                r#"{"verdict":"request_changes","reviewId":"a","summary":"needs tests"}"#
            ),
            Ok(Review::RequestChanges { .. })
        ));
    }

    #[tokio::test]
    async fn review_binds_the_actual_verifier_to_the_current_builder_commit() {
        exercise_review(false).await;
    }

    #[tokio::test]
    async fn resetting_one_builder_cannot_drop_its_reported_commit_from_review() {
        exercise_review(true).await;
    }

    async fn exercise_review(two_builders: bool) {
        use super::super::BuilderStart;

        let dir = TempDir::new();
        let core = stub_core(&dir, vec![]);
        let repo = dir.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        run_git(&repo, &["init", "-q"]);
        run_git(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "-qm",
                "candidate",
            ],
        );
        let base = verify::head(&repo).await.unwrap();
        let path = repo.to_str().unwrap();
        let isolated = dir.path().join("isolated");
        let checkout = isolated.to_str().unwrap();
        run_git(&repo, &["worktree", "add", "-q", "-b", "builder", checkout]);
        let save = || {
            run_git(&isolated, &["add", "-A"]);
            run_git(
                &isolated,
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "-qm",
                    "builder",
                ],
            );
        };
        let store = &core.store;
        let project = store
            .add_project(NewProject {
                path,
                name: "review",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.trust_project(&project.id, "test").unwrap();
        let thread = |parent: Option<&str>, cwd: &str| {
            store
                .create_thread(NewThread {
                    project_id: project.id.clone(),
                    title: "Team".into(),
                    engine: "alpha".into(),
                    model: None,
                    cwd: cwd.to_owned(),
                    worktree: None,
                    skill_profile: None,
                    parent_thread_id: parent.map(str::to_owned),
                    relation: parent.map(|_| "subagent".into()),
                    scratch: false,
                })
                .unwrap()
                .id
        };
        let lead = thread(None, path);
        let builder_child = thread(Some(&lead), checkout);
        let worker = thread(Some(&lead), checkout);
        let builder = test_bot(BotEffort::Medium);
        let mut profile = test_profile(&project.id, builder.clone());
        let mut reviewer = builder.clone();
        reviewer.id = "reviewer".into();
        reviewer.name = "Reviewer".into();
        reviewer.role = CrewBotRole::Reviewer;
        profile.roster.push(reviewer.clone());
        let profile = core
            .crew_save_project_profile(&project.id, profile)
            .await
            .unwrap();

        let channels = &core.crew_channels;
        let (builder_id, _, _) = channels
            .dispatch_bot_delegation(&lead, &profile, &builder, "implement", vec![], 0)
            .unwrap();
        let second = two_builders.then(|| {
            let mut other = builder.clone();
            other.id = "second-builder".into();
            let (task, _, _) = channels
                .dispatch_bot_delegation(&lead, &profile, &other, "second", vec![], 0)
                .unwrap();
            (task, thread(Some(&lead), path))
        });
        core.crew_bot_drain
            .try_acquire(&lead, "builder", 4)
            .unwrap();
        core.crew_bot_drain
            .grant_execution(&lead, "builder")
            .unwrap();
        // A failed attempt on the primary is reassigned to the isolated checkout.
        channels.record_builder_start(
            &lead,
            &builder_id,
            BuilderStart::capture(path).await.unwrap(),
        );
        let start = BuilderStart::capture(checkout).await.unwrap();
        channels.record_builder_start(&lead, &builder_id, start);
        std::fs::write(isolated.join("outside.txt"), "off scope").unwrap();
        save();
        let commit = verify::head(&isolated).await.unwrap();
        // A retry on the same checkout must still compare against the original base.
        let retry = BuilderStart::capture(checkout).await.unwrap();
        channels.record_builder_start(&lead, &builder_id, retry);
        let snap = core.crew_bot_drain.complete_turn(&lead, "builder").unwrap();
        channels.sync_bot_finished(&lead, "builder", &snap, "Done".into(), None, None);
        channels
            .report_builder_task(
                &lead,
                &builder_id,
                &builder_child,
                BuilderStart::capture(checkout).await,
            )
            .unwrap();
        if let Some((task, child)) = second {
            run_git(&isolated, &["reset", "--hard", base.as_str()]);
            let start = BuilderStart::capture(path).await.unwrap();
            channels.record_builder_start(&lead, &task, start);
            std::fs::write(repo.join("second.txt"), "second").unwrap();
            run_git(&repo, &["add", "second.txt"]);
            run_git(
                &repo,
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "-qm",
                    "second",
                ],
            );
            channels
                .report_builder_task(&lead, &task, &child, BuilderStart::capture(path).await)
                .unwrap();
        }
        let (id, builders) = channels.review_scope(&lead).unwrap();
        let active = ActiveChannelBotRun {
            parent_thread_id: lead.clone(),
            project_id: project.id.clone(),
            bot_id: reviewer.id,
            bot_name: "Reviewer".into(),
            role: CrewBotRole::Reviewer,
            worktree_isolated: false,
            task_id: "reviewer-job".into(),
            depth: 0,
            origin: DelegationOrigin::ChiefOfStaff,
            batch_run_id: None,
            caller_thread_id: None,
            worktree: None,
            owned_paths: vec![],
            engine: "alpha".into(),
            reports_subagents: false,
            native_subagents: Default::default(),
            waiting_approval: false,
            turn_budget: 4,
            turns_used: 1,
            step_count: 0,
            turn_budget_hit: false,
        };

        let stamp = Stamper {
            crew_id: CrewId::new(&lead).unwrap(),
            engine: CrewToken::new("alpha").unwrap(),
            member: CrewMember::new("lead-01").unwrap(),
            now: crate::crew::tool::stamp_now().unwrap(),
        };
        let brief = stamp
            .brief(&json!({
                "kind": "test", "outcome": "Check candidate scope",
                "inputs": [{"kind":"text", "text":format!("team-review:{id}")}],
                "files": [], "allowed_effects":["read_repo","run_checks"],
                "stop_when":["checked"], "budget":{"turns":2,"minutes":1}
            }))
            .unwrap();
        let key = stamp.answer_key(&json!({
            "checks":[
                {"id":"size","kind":"diff_size","params":{"max_files":1},"proves":"Size is bounded."},
                {"id":"scope","kind":"file_scope","params":{"only":["src/**"]},"proves":"Scope is bounded."}
            ],
            "protected_paths":[]
        }), &brief.id).unwrap();
        let parent = store.thread(&lead).unwrap();
        if two_builders {
            // Both live heads now fit the second builder's history, but A is missing.
            assert!(core.team_review_checkout(&parent, &brief).await.is_err());
            run_git(
                &repo,
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "merge",
                    "--no-edit",
                    commit.as_str(),
                ],
            );
            let merged = core
                .team_review_checkout(&parent, &brief)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(merged.commit, verify::head(&repo).await.unwrap());
            return;
        }
        let selected = core
            .team_review_checkout(&parent, &brief)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(selected.cwd, checkout);
        assert_eq!(selected.commit, commit);
        assert_eq!(selected.base, base.as_str());
        assert_ne!(selected.commit, base);
        let task = store
            .create_crew_task(&brief, &key, "verification-run")
            .unwrap();
        store.add_crew_run(&task.id, &lead, "qa").unwrap();
        store
            .set_crew_worker(&task.id, &worker, &selected.cwd, Some(&selected.base))
            .unwrap();
        let run = store.crew_run(&task.id).unwrap().unwrap();
        for state in ["routed", "running", "verifying"] {
            store.move_crew_task(&task.id, state, None).unwrap();
        }
        assert!(
            core.check_review_proof(&active, &id, &builders, &task.id, &commit)
                .await
                .is_err()
        );
        // A committed file outside src/ must fail even with an entirely clean worktree.
        let rejected = core.crew_verify(&task, &run).await.unwrap();
        assert!(!rejected.passed());
        assert!(
            store
                .crew_evidence(&task.id)
                .unwrap()
                .iter()
                .any(|e| e.check.as_str() == "scope" && e.outcome == CheckOutcome::Fail)
        );
        std::fs::remove_file(isolated.join("outside.txt")).unwrap();
        std::fs::create_dir(isolated.join("src")).unwrap();
        std::fs::write(isolated.join("src/change"), "in scope").unwrap();
        save();
        let commit = verify::head(&isolated).await.unwrap();
        assert_eq!(verify::head(&repo).await.as_ref(), Some(&base));
        let checked = core.crew_verify(&task, &run).await.unwrap();
        assert!(checked.passed());
        let receipts: Vec<_> = checked.evidence.iter().map(ToString::to_string).collect();
        store.pass_crew_task(&task.id, &receipts).unwrap();

        let gates = store.crew_gates(&task.id).unwrap();
        let mut evidence = store.crew_evidence(&task.id).unwrap();
        assert!(covers_key(&key, &task.run_id, &commit, &gates, &evidence));
        assert!(!covers_key(&key, "other-run", &commit, &gates, &evidence));
        assert!(!covers_key(
            &key,
            &task.run_id,
            &commit,
            &gates,
            &evidence[..1]
        ));
        for outcome in [
            CheckOutcome::Fail,
            CheckOutcome::Error,
            CheckOutcome::Skipped,
        ] {
            evidence.last_mut().unwrap().outcome = outcome;
            assert!(!covers_key(&key, &task.run_id, &commit, &gates, &evidence));
        }
        assert!(
            core.check_review_proof(&active, "wrong-batch", &builders, &task.id, &commit)
                .await
                .is_err()
        );
        std::fs::write(isolated.join("unreviewed"), "changed").unwrap();
        assert!(
            core.check_review_proof(&active, &id, &builders, &task.id, &commit)
                .await
                .is_err()
        );
        std::fs::remove_file(isolated.join("unreviewed")).unwrap();
        let response = json!({
            "verdict":"approve", "reviewId":id, "task":task.id,
            "commit":commit, "summary":"Scope and size checked."
        })
        .to_string();
        let response = crate::crew::redact(&response);
        core.finish_channel_review(&active, &id, &builders, Some(&response))
            .await
            .unwrap();
        assert_eq!(
            channels.close_substantial_work(&lead).unwrap(),
            ThreadChannelState::Idle
        );
        assert!(channels.review_scope(&lead).is_none());
        assert!(
            core.finish_channel_review(&active, &id, &builders, Some(&response))
                .await
                .is_err()
        );
    }
}
