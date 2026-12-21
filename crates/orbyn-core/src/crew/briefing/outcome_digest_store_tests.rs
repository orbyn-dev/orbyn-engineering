//! Store-backed, intervention-pairing, and restart-reconciliation tests for
//! the outcome, intervention, and cost digest (#4449).

use orbyn_contracts::{
    CheckOutcome, CrewAuthor, CrewHash, CrewId, CrewMember, CrewObject, CrewResult, CrewRole,
    CrewTimestamp, CrewToken, ResultCheck, ResultState, ResultUsage,
};
use serde_json::json;

use crate::app::{Core, CoreConfig};
use crate::crew::Stamper;
use crate::crew::briefing::outcome_digest::CandidateOutcomeState;
use crate::crew::briefing::outcome_digest_store::{
    classify_task_outcome, compute_interventions, merge_checks_outcome,
};
use crate::crew::fixtures::{self, ThreadSeed};
use crate::error::CoreError;
use crate::store::AutopilotEvent;
use crate::util::unix_now;

fn open_core_at(dir: &std::path::Path, crew_preview: bool) -> Core {
    let mut cfg = CoreConfig::new(dir.to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = crew_preview;
    cfg.crew_confine_workers = false;
    Core::open(cfg).expect("core opens")
}

fn test_stamper() -> Stamper {
    Stamper {
        crew_id: CrewId::new("crew-01").unwrap(),
        engine: CrewToken::new("claude").unwrap(),
        member: CrewMember::new("lead-01").unwrap(),
        now: CrewTimestamp::new("2026-11-12T09:00:00Z").unwrap(),
    }
}

fn seed_task(core: &Core, lead_thread_id: &str, outcome: &str, run_id: &str) -> String {
    let stamper = test_stamper();
    let brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": outcome,
            "inputs": [],
            "files": [{ "path": "crates/demo/src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["The change is verified."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .expect("valid brief");
    let key_draft = json!({
        "checks": [{
            "id": "chk-1",
            "kind": "command",
            "params": { "run": "echo ok" },
            "proves": "The command exits 0."
        }],
        "protected_paths": []
    });
    let key = stamper
        .answer_key(&key_draft, &brief.id)
        .expect("valid answer key");
    let task = core
        .store
        .create_crew_task(&brief, &key, run_id)
        .expect("task created");
    core.store
        .add_crew_run(&task.id, lead_thread_id, "member-01")
        .expect("crew run attached");
    task.id
}

fn make_event(kind: &str, at: &str, body: serde_json::Value) -> AutopilotEvent {
    AutopilotEvent {
        id: 1,
        crew_id: "crew-01".into(),
        task_id: "sha256:test".into(),
        kind: kind.into(),
        body,
        at: at.into(),
    }
}

#[test]
fn intervention_pairing_handles_hold_used_non_human_expiry_hard_rule_and_concurrent_holds() {
    // 1. Production sequence: held -> approved_once -> hold_used counts as 1 intervention.
    let seq1 = vec![
        make_event(
            "held",
            "2026-11-12T09:00:00Z",
            json!({ "hold": "h1", "decided_by": "autopilot" }),
        ),
        make_event(
            "approved_once",
            "2026-11-12T09:00:05Z",
            json!({ "hold": "h1", "decided_by": "person" }),
        ),
        make_event(
            "hold_used",
            "2026-11-12T09:00:06Z",
            json!({ "hold": "h1", "decided_by": "autopilot" }),
        ),
    ];
    let (c1, ms1, r1) = compute_interventions(&seq1, false);
    assert_eq!((c1, ms1), (1, 5_000));
    assert_eq!(r1.get("approved_once"), Some(&1));

    // 2. Non-human expiry (hold_ended) and hard_rule denial count as 0 human interventions.
    let seq2 = vec![
        make_event(
            "held",
            "2026-11-12T09:00:00Z",
            json!({ "hold": "h2", "decided_by": "autopilot" }),
        ),
        make_event(
            "hold_ended",
            "2026-11-12T09:05:00Z",
            json!({ "hold": "h2", "decided_by": "autopilot", "why": "expired" }),
        ),
        make_event(
            "held",
            "2026-11-12T09:06:00Z",
            json!({ "hold": "h3", "decided_by": "autopilot" }),
        ),
        make_event(
            "denied_by_person",
            "2026-11-12T09:06:01Z",
            json!({ "hold": "h3", "decided_by": "hard_rule" }),
        ),
    ];
    let (c2, ms2, r2) = compute_interventions(&seq2, false);
    assert_eq!((c2, ms2), (0, 0));
    assert!(r2.is_empty());

    // 3. Concurrent holds pair accurately by `hold` id.
    let seq3 = vec![
        make_event(
            "held",
            "2026-11-12T09:00:00Z",
            json!({ "hold": "h-a", "decided_by": "autopilot" }),
        ),
        make_event(
            "held",
            "2026-11-12T09:00:02Z",
            json!({ "hold": "h-b", "decided_by": "autopilot" }),
        ),
        make_event(
            "approved_once",
            "2026-11-12T09:00:05Z",
            json!({ "hold": "h-b", "decided_by": "person" }),
        ),
        make_event(
            "denied_by_person",
            "2026-11-12T09:00:10Z",
            json!({ "hold": "h-a", "decided_by": "local_caller" }),
        ),
    ];
    let (c3, ms3, r3) = compute_interventions(&seq3, true);
    assert_eq!(c3, 3);
    assert_eq!(ms3, 13_000); // (5s - 2s) + (10s - 0s)
    assert_eq!(r3.get("approved_once"), Some(&1));
    assert_eq!(r3.get("denied_by_person"), Some(&1));
    assert_eq!(r3.get("question_answered"), Some(&1));
}

#[test]
fn merge_checks_and_watch_broken_and_crew_result_only_classification() {
    let mut skipped_merge = fixtures::merge_record("t1", "/tmp/r", "main", "m");
    skipped_merge.proof = json!({
        "task_checks": [
            { "check": "chk-1", "outcome": "pass" },
            { "check": "chk-2", "outcome": "skipped" }
        ]
    });
    assert_eq!(merge_checks_outcome(&skipped_merge), None);
    assert_eq!(
        classify_task_outcome("passed", Some(&skipped_merge), None),
        CandidateOutcomeState::Unknown
    );

    // Passing checks but broken post-merge watch must classify as Failed, never Verified.
    let mut broken_watch = fixtures::merge_record("t2", "/tmp/r", "main", "m");
    broken_watch.watch = "broken".into();
    broken_watch.proof = json!({
        "task_checks": [{ "check": "chk-1", "outcome": "pass" }]
    });
    assert_eq!(
        classify_task_outcome("passed", Some(&broken_watch), None),
        CandidateOutcomeState::Failed
    );

    // CrewResult-only verified path (no merge record, passing checks on final Passed result).
    let mut result = CrewResult {
        v: 0,
        id: CrewHash::new(format!("sha256:{}", "0".repeat(64))).unwrap(),
        crew_id: CrewId::new("crew-01").unwrap(),
        author: CrewAuthor {
            role: CrewRole::Core,
            engine: CrewToken::new("claude").unwrap(),
            member: None,
        },
        created_at: CrewTimestamp::new("2026-11-12T09:00:00Z").unwrap(),
        run_id: CrewId::new("run-1").unwrap(),
        brief: CrewHash::new(format!("sha256:{}", "1".repeat(64))).unwrap(),
        state: ResultState::Passed,
        r#final: true,
        stop_reason: None,
        summary: "All checks passed.".into(),
        branch: None,
        commit: None,
        checks: vec![ResultCheck {
            check: CrewId::new("chk-1").unwrap(),
            evidence: CrewHash::new(format!("sha256:{}", "2".repeat(64))).unwrap(),
            outcome: CheckOutcome::Pass,
        }],
        not_verified: vec![],
        attempts: 1,
        usage: ResultUsage {
            turns: Some(3),
            minutes: Some(1),
            tokens_in: Some(800),
            tokens_out: Some(200),
            cost_micros: None,
        },
        route: None,
        report: None,
    };
    result.id = CrewObject::Result(result.clone()).computed_id().unwrap();
    assert_eq!(
        classify_task_outcome("passed", None, Some(&result)),
        CandidateOutcomeState::Verified
    );
}

#[test]
fn persisted_digest_reconciles_identically_across_core_restart() {
    let dir = crate::testing::TempDir::new();
    let repo_path = dir.path().to_string_lossy().to_string();
    let now_s = unix_now();
    let window_start_ms = (now_s - 3_600) * 1_000;
    let window_end_ms = (now_s + 3_600) * 1_000;

    // Preview-off core refuses crew_outcome_digest.
    {
        let preview_off = open_core_at(dir.path(), false);
        assert!(
            preview_off
                .crew_outcome_digest("any-proj", window_start_ms, window_end_ms)
                .is_err()
        );
    }

    let (project_id, before_restart) = {
        let core = open_core_at(dir.path(), true);
        let project = fixtures::project(&core, &repo_path, "DigestProj", false);

        assert!(matches!(
            core.crew_outcome_digest(&project.id, window_start_ms, window_end_ms),
            Err(CoreError::FolderUntrusted)
        ));
        core.store.trust_project(&project.id, "test").unwrap();

        let lead = fixtures::thread(
            &core,
            ThreadSeed::new(&project.id, "Lead thread", "claude", &repo_path),
        );

        // 1. Verified merge in same second as creation (tests sub-second clamping), real token usage,
        //    and real held -> approved_once -> hold_used sequence (counts as 1 intervention).
        let t_verified = seed_task(&core, &lead.id, "Verified feature A", "run-v1");
        let mut m1 = fixtures::merge_record(&t_verified, &repo_path, "main", "m1");
        m1.merged_unix = now_s;
        m1.not_verified = json!([]);
        m1.proof = json!({
            "task_checks": [{ "check": "chk-1", "outcome": "pass" }],
            "cost": { "tokens_in": 1_000, "tokens_out": 500, "cost_micros": null }
        });
        core.store.add_crew_merge(&m1).unwrap();
        core.store
            .add_crew_autopilot_event(
                &t_verified,
                "crew-01",
                "held",
                &json!({ "hold": "h-1", "decided_by": "autopilot" }),
            )
            .unwrap();
        core.store
            .add_crew_autopilot_event(
                &t_verified,
                "crew-01",
                "approved_once",
                &json!({ "hold": "h-1", "decided_by": "person" }),
            )
            .unwrap();
        core.store
            .add_crew_autopilot_event(
                &t_verified,
                "crew-01",
                "hold_used",
                &json!({ "hold": "h-1", "decided_by": "autopilot" }),
            )
            .unwrap();

        // 2. Verified merge that was subsequently reverted, with real token usage.
        let t_reverted = seed_task(&core, &lead.id, "Verified then reverted B", "run-v2");
        let mut m2 = fixtures::merge_record(&t_reverted, &repo_path, "main", "m2");
        m2.merged_unix = now_s + 120;
        m2.merge_commit = "d".repeat(40);
        m2.not_verified = json!([]);
        m2.proof = json!({
            "task_checks": [{ "check": "chk-1", "outcome": "pass" }],
            "cost": { "tokens_in": 2_000, "tokens_out": 500 }
        });
        core.store.add_crew_merge(&m2).unwrap();
        core.store
            .set_merge_reverted(&t_reverted, &"e".repeat(40))
            .unwrap();

        // 3. Failed check merge with tripwire intervention and missing usage.
        let t_failed = seed_task(&core, &lead.id, "Failed check C", "run-f1");
        let mut m3 = fixtures::merge_record(&t_failed, &repo_path, "main", "m3");
        m3.merged_unix = now_s + 180;
        m3.merge_commit = "f".repeat(40);
        m3.proof = json!({
            "task_checks": [{ "check": "chk-1", "outcome": "fail" }],
            "cost": null
        });
        core.store.add_crew_merge(&m3).unwrap();
        core.store
            .add_crew_autopilot_event(
                &t_failed,
                "crew-01",
                "tripwire",
                &json!({ "reason": "loop" }),
            )
            .unwrap();

        // 4. Unknown task (merely exists without verification proof or cost).
        let _t_unknown = seed_task(&core, &lead.id, "Unverified task D", "run-u1");

        // 5. Out-of-window verified task (excluded before crew_results read).
        let t_old = seed_task(&core, &lead.id, "Out of window task E", "run-old");
        let mut m_old = fixtures::merge_record(&t_old, &repo_path, "main", "m-old");
        m_old.merged_unix = now_s - 2 * 86_400;
        m_old.proof = json!({
            "task_checks": [{ "check": "chk-1", "outcome": "pass" }],
            "cost": { "tokens_in": 9_999, "tokens_out": 1 }
        });
        core.store.add_crew_merge(&m_old).unwrap();

        let digest = core
            .crew_outcome_digest(&project.id, window_start_ms, window_end_ms)
            .expect("digest computes before restart");
        (project.id, digest)
    };

    assert_eq!(before_restart.total_candidates, 4);
    assert_eq!(before_restart.verified_count, 2);
    assert_eq!(before_restart.failed_count, 1);
    assert_eq!(before_restart.unknown_count, 1);
    assert_eq!(before_restart.cancelled_count, 0);
    assert_eq!(before_restart.reversals_count, 1);
    assert_eq!(before_restart.verified_reversals_count, 1);
    assert!(before_restart.median_lead_time_ms.is_some());
    assert!(before_restart.p95_lead_time_ms.is_some());
    assert_eq!(before_restart.total_intervention_count, 2);
    assert_eq!(before_restart.intervention_rate_bps, Some(5_000));
    assert_eq!(
        before_restart.intervention_reasons.get("approved_once"),
        Some(&1)
    );
    assert_eq!(
        before_restart.intervention_reasons.get("tripwire"),
        Some(&1)
    );
    assert_eq!(before_restart.known_tokens_total, 4_000);
    assert_eq!(before_restart.known_token_candidates, 2);
    assert_eq!(before_restart.unknown_token_candidates, 2);
    assert_eq!(before_restart.tokens_per_verified, None);
    assert_eq!(before_restart.known_cost_micros, None);
    assert!(before_restart.partial_cost_data);
    assert_eq!(before_restart.evidence_links.len(), 4);

    // Reopen Core from the same SQLite directory (daemon restart) and verify identical digest.
    let reopened = open_core_at(dir.path(), true);
    let after_restart = reopened
        .crew_outcome_digest(&project_id, window_start_ms, window_end_ms)
        .expect("digest computes after restart");
    assert_eq!(after_restart, before_restart);
}
