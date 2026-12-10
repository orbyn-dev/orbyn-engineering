//! Standalone review gate history read (`Core::gate_history`, `GET /api/gate/history`).
//!
//! Applies full redaction on every returned string field: built-in secret formats via
//! `Redactor::locked`, the person's custom redaction patterns via `Core::display_redactor`,
//! and Crew H1 answer-key / check withholding via `Scrub::of_crew`.

use std::collections::{HashMap, hash_map::Entry};

use orbyn_contracts::{GateHistoryEntry, GateHistorySummary};

use crate::app::Core;
use crate::crew::Scrub;
use crate::error::Result;
use crate::redaction::Redactor;
use crate::util::unix_now;

const TITLE_MAX: usize = 300;
const BRANCH_MAX: usize = 255;
const LOG_MAX: usize = 4000;

impl Core {
    /// Standalone review gate history for the last 7 days (`GET /api/gate/history`).
    pub fn gate_history(&self) -> Result<GateHistorySummary> {
        let person = self.display_redactor()?;
        let mut stored = self.store.gate_history_records(unix_now(), 100)?;
        let mut scrubs: HashMap<String, Scrub> = HashMap::new();
        let mut entries: Vec<GateHistoryEntry> = Vec::with_capacity(stored.items.len());
        for item in stored.items {
            let scrub = match scrubs.entry(item.crew_id) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let crew_id = entry.key().clone();
                    entry.insert(Scrub::of_crew(self, &person, &crew_id)?)
                }
            };
            let mut entry = item.entry;
            entry.title = scrub.text(&Redactor::locked().labelled(&entry.title), TITLE_MAX);
            entry.branch = scrub.text(&Redactor::locked().labelled(&entry.branch), BRANCH_MAX);
            if let Some(log) = entry.log.take() {
                let scrubbed = scrub.text(&Redactor::locked().labelled(&log), LOG_MAX);
                if !scrubbed.is_empty() {
                    entry.log = Some(scrubbed);
                }
            }
            entries.push(entry);
        }
        if let Some(notice) = &mut stored.error_notice {
            let locked = Redactor::locked().labelled(&notice.message);
            notice.message = person.labelled(&locked);
        }
        Ok(GateHistorySummary {
            period_label: stored.period_label,
            counts: stored.counts,
            entries,
            error_notice: stored.error_notice,
        })
    }
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{
        AnswerKey, Brief, BriefBudget, BriefEffect, BriefKind, CheckKind, CheckOutcome, CrewAuthor,
        CrewCheck, CrewCommit, CrewHash, CrewId, CrewMember, CrewObject, CrewRole, CrewShortText,
        CrewTimestamp, CrewToken, Evidence, Gate, GateDecider, GateDecision, GateHistoryOutcome,
        GateStage, PatternKind, PatternScope, RedactionPatternInput, RunState, Worktree,
    };
    use serde_json::json;

    use crate::store::{Admission, NewProject, NewThread};
    use crate::testing::TempDir;
    use crate::util::unix_now;
    use crate::{Core, CoreConfig};

    fn core(dir: &TempDir) -> Core {
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.known_engine_ids = Some(Vec::new());
        config.engines.lookup_latest = false;
        Core::open(config).unwrap()
    }

    fn hash(tag: u8) -> CrewHash {
        CrewHash::new(format!("sha256:{}", format!("{tag:02x}").repeat(32))).unwrap()
    }

    fn now_ts() -> CrewTimestamp {
        let text = time::OffsetDateTime::from_unix_timestamp(unix_now())
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap();
        CrewTimestamp::new(text).unwrap()
    }

    #[test]
    fn redacts_builtin_secrets_custom_patterns_and_withholds_non_final_answer_keys() {
        let dir = TempDir::new();
        let core = core(&dir);
        let stamp = now_ts();

        let canary = format!("{}-{}", "zebra", "canary");
        core.save_redaction_pattern(
            "local",
            None,
            &RedactionPatternInput {
                name: "Canary".into(),
                pattern: canary.clone(),
                kind: PatternKind::Text,
                applies_to: PatternScope::Anywhere,
                accept_broad: None,
            },
        )
        .unwrap();

        let builtin_token = format!("{}_{}", "ghp", "a1b2c3d4e5f6".repeat(3));
        let secret_check_cmd = "cargo test --hidden-oracle-cmd";

        let repo_dir = dir.path().join("repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: repo_dir.to_str().unwrap(),
                name: "repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        let lead = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: format!("Lead {builtin_token}"),
                engine: "claude".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let worker = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: format!("Worker {builtin_token} {canary} {secret_check_cmd}"),
                engine: "claude".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: Some(Worktree {
                    path: project.path.clone(),
                    branch: format!("fix/{builtin_token}-{canary}"),
                    base: "main".into(),
                }),
                skill_profile: None,
                parent_thread_id: Some(lead.id.clone()),
                relation: None,
                scratch: false,
            })
            .unwrap();

        let crew_id = CrewId::new("crew-01").unwrap();
        let mut brief = Brief {
            v: 0,
            id: hash(1),
            crew_id: crew_id.clone(),
            author: CrewAuthor {
                role: CrewRole::Lead,
                engine: CrewToken::new("claude").unwrap(),
                member: Some(CrewMember::new("lead-a").unwrap()),
            },
            created_at: stamp.clone(),
            kind: BriefKind::Implement,
            outcome: format!("Check {builtin_token} {canary} and {secret_check_cmd}"),
            inputs: vec![],
            files: vec![],
            allowed_effects: vec![BriefEffect::ReadRepo, BriefEffect::RunChecks],
            stop_when: vec![CrewShortText::new("Tests pass").unwrap()],
            budget: BriefBudget {
                turns: 10,
                minutes: 30,
            },
            needs: None,
            engine: None,
            refs: None,
        };
        brief.id = CrewObject::Brief(brief.clone()).computed_id().unwrap();

        let mut key = AnswerKey {
            v: 0,
            id: hash(2),
            crew_id: crew_id.clone(),
            author: CrewAuthor {
                role: CrewRole::Lead,
                engine: CrewToken::new("claude").unwrap(),
                member: Some(CrewMember::new("lead-a").unwrap()),
            },
            created_at: stamp.clone(),
            brief: brief.id.clone(),
            checks: vec![CrewCheck {
                id: CrewId::new("chk-secret").unwrap(),
                kind: CheckKind::Command,
                params: json!({ "run": secret_check_cmd }),
                proves: CrewShortText::new("Hidden check").unwrap(),
                does_not_prove: None,
            }],
            protected_paths: vec![],
        };
        key.id = CrewObject::AnswerKey(key.clone()).computed_id().unwrap();

        // Keep task non-final (`running`) to verify H1 withholding on live tasks.
        let task = core
            .store
            .create_crew_task(&brief, &key, "run-scrub-1")
            .unwrap();
        core.store.move_crew_task(&task.id, "routed", None).unwrap();
        core.store
            .move_crew_task(&task.id, "running", None)
            .unwrap();
        core.store
            .add_crew_run(&task.id, &lead.id, "worker-a")
            .unwrap();
        core.store
            .set_crew_worker(&task.id, &worker.id, &project.path, None)
            .unwrap();

        let mut ev = Evidence {
            v: 0,
            id: hash(3),
            crew_id: crew_id.clone(),
            author: CrewAuthor {
                role: CrewRole::Core,
                engine: CrewToken::new("orbyn").unwrap(),
                member: None,
            },
            created_at: stamp.clone(),
            run_id: CrewId::new("run-scrub-1").unwrap(),
            check: CrewId::new("chk-secret").unwrap(),
            claim: None,
            command: CrewShortText::new("check").unwrap(),
            outcome: CheckOutcome::Fail,
            exit_code: Some(1),
            duration_ms: 100,
            commit: CrewCommit::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
            log_hash: hash(4),
            excerpt: format!(
                "FAIL {builtin_token} {canary} running {secret_check_cmd} ({})",
                key.id.as_str()
            ),
            artifacts: vec![],
            proves: CrewShortText::new("Hidden check").unwrap(),
            does_not_prove: CrewShortText::new("Nothing else").unwrap(),
            page: None,
        };
        ev.id = CrewObject::Evidence(ev.clone()).computed_id().unwrap();
        core.store
            .add_crew_object(&task.id, &CrewObject::Evidence(ev.clone()))
            .unwrap();

        let mut gate = Gate {
            v: 0,
            id: hash(5),
            crew_id: crew_id.clone(),
            author: CrewAuthor {
                role: CrewRole::Core,
                engine: CrewToken::new("orbyn").unwrap(),
                member: None,
            },
            created_at: stamp.clone(),
            run_id: CrewId::new("run-scrub-1").unwrap(),
            stage: GateStage::Checks,
            subject: CrewHash::new(&task.id).unwrap(),
            decision: GateDecision::Fail,
            decided_by: GateDecider::Code,
            evidence: vec![ev.id],
            reason: CrewShortText::new("Gate blocked").unwrap(),
            lane: None,
        };
        gate.id = CrewObject::Gate(gate.clone()).computed_id().unwrap();
        core.store
            .add_crew_object(&task.id, &CrewObject::Gate(gate))
            .unwrap();

        let summary = core.gate_history().unwrap();
        assert_eq!(summary.entries.len(), 1);
        let entry = &summary.entries[0];
        let log = entry.log.as_deref().unwrap_or("");

        for field in [entry.title.as_str(), entry.branch.as_str(), log] {
            assert!(
                !field.contains(&builtin_token),
                "builtin token leaked: {field}"
            );
            assert!(!field.contains(&canary), "custom pattern leaked: {field}");
            assert!(
                !field.contains(secret_check_cmd),
                "answer key command leaked: {field}"
            );
            assert!(
                !field.contains(key.id.as_str()),
                "answer key id leaked: {field}"
            );
        }
        assert!(entry.title.contains("[hidden: GitHub token]"));
        assert!(entry.title.contains("[hidden: Canary]"));
        assert!(entry.title.contains("[check]"));
        assert!(entry.branch.contains("[hidden: GitHub token]"));
        assert!(entry.branch.contains("[hidden: Canary]"));
        assert!(log.contains("[hidden: GitHub token]"));
        assert!(log.contains("[hidden: Canary]"));
        assert!(log.contains("[check]"));
    }

    #[test]
    fn scrubs_secrets_and_answer_keys_from_worker_run_error_log() {
        let dir = TempDir::new();
        let core = core(&dir);
        let stamp = now_ts();

        let api_secret = format!("sk-ant-api03-{}", "a".repeat(24));
        let secret_check_cmd = "cargo test --hidden-run-error-cmd";

        let repo_dir = dir.path().join("repo-err-scrub");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: repo_dir.to_str().unwrap(),
                name: "repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "tester").unwrap();
        let lead = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Lead thread".into(),
                engine: "claude".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let worker = core
            .store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "Worker thread".into(),
                engine: "claude".into(),
                model: None,
                cwd: project.path.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: Some(lead.id.clone()),
                relation: None,
                scratch: false,
            })
            .unwrap();

        let crew_id = CrewId::new("crew-err").unwrap();
        let mut brief = Brief {
            v: 0,
            id: hash(11),
            crew_id: crew_id.clone(),
            author: CrewAuthor {
                role: CrewRole::Lead,
                engine: CrewToken::new("claude").unwrap(),
                member: Some(CrewMember::new("lead-a").unwrap()),
            },
            created_at: stamp.clone(),
            kind: BriefKind::Implement,
            outcome: "Check provider failure scrubbing".into(),
            inputs: vec![],
            files: vec![],
            allowed_effects: vec![BriefEffect::ReadRepo, BriefEffect::RunChecks],
            stop_when: vec![CrewShortText::new("Tests pass").unwrap()],
            budget: BriefBudget {
                turns: 10,
                minutes: 30,
            },
            needs: None,
            engine: None,
            refs: None,
        };
        brief.id = CrewObject::Brief(brief.clone()).computed_id().unwrap();

        let mut key = AnswerKey {
            v: 0,
            id: hash(12),
            crew_id,
            author: CrewAuthor {
                role: CrewRole::Lead,
                engine: CrewToken::new("claude").unwrap(),
                member: Some(CrewMember::new("lead-a").unwrap()),
            },
            created_at: stamp,
            brief: brief.id.clone(),
            checks: vec![CrewCheck {
                id: CrewId::new("chk-err-secret").unwrap(),
                kind: CheckKind::Command,
                params: json!({ "run": secret_check_cmd }),
                proves: CrewShortText::new("Hidden check").unwrap(),
                does_not_prove: None,
            }],
            protected_paths: vec![],
        };
        key.id = CrewObject::AnswerKey(key.clone()).computed_id().unwrap();

        let task = core
            .store
            .create_crew_task(&brief, &key, "run-err-scrub-1")
            .unwrap();
        core.store.move_crew_task(&task.id, "routed", None).unwrap();
        core.store
            .move_crew_task(&task.id, "running", None)
            .unwrap();
        core.store
            .add_crew_run(&task.id, &lead.id, "worker-a")
            .unwrap();
        core.store
            .set_crew_worker(&task.id, &worker.id, &project.path, None)
            .unwrap();
        core.store
            .move_crew_task(&task.id, "stopped", Some("engine_error"))
            .unwrap();

        let worker_run = core
            .store
            .admit_run(Admission {
                thread_id: &worker.id,
                prompt: "go",
                actor: "user",
            })
            .unwrap();
        core.store
            .finish_run(
                &worker_run.id,
                RunState::Failed,
                Some(&format!(
                    "Engine stopped with {api_secret} while running {secret_check_cmd} ({})",
                    key.id.as_str()
                )),
            )
            .unwrap();

        let summary = core.gate_history().unwrap();
        assert_eq!(summary.entries.len(), 1);
        let entry = &summary.entries[0];
        assert_eq!(entry.outcome, GateHistoryOutcome::Error);
        let log = entry.log.as_deref().expect("error log populated");
        assert!(!log.contains(&api_secret), "api secret leaked: {log}");
        assert!(
            !log.contains(secret_check_cmd),
            "answer key command leaked: {log}"
        );
        assert!(
            !log.contains(key.id.as_str()),
            "answer key id leaked: {log}"
        );
        assert!(log.contains("[hidden: API key]"), "{log}");
        assert!(log.contains("[check]"), "{log}");
    }
}
