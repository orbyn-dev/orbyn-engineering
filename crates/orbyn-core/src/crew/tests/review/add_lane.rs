//! Person-owned `add-lane`, `lane-after-pass`, `next_round` queueing, and `cancel-lane` tests.

use std::sync::Arc;

use orbyn_contracts::{
    CrewSameEngineAllowedBy, FlowCellState, FlowLane, FlowStage, RouteAssigner, RouteTier,
};
use serde_json::json;

use crate::crew::Page;
use crate::crew::tests::review::support::{arc, built, commit_all, crew, reviewed};
use crate::crew::tests::support::harness::{KEY_MARKER, Turn, brief, key, world, world_tiered};
use crate::error::CoreError;
use crate::store::AddedLane;

fn cell_state(detail: &orbyn_contracts::FlowTaskDetail, stage: FlowStage) -> FlowCellState {
    detail
        .row
        .cells
        .iter()
        .find(|c| c.stage == stage)
        .unwrap()
        .state
}

fn flow_lane<'a>(
    detail: &'a orbyn_contracts::FlowTaskDetail,
    lane: &str,
) -> &'a orbyn_contracts::FlowLane {
    detail
        .lanes
        .iter()
        .find(|l| l.lane == lane)
        .unwrap_or_else(|| panic!("no {lane} in detail.lanes: {:?}", detail.lanes))
}

fn assert_409(err: CoreError, expected_code: &str) {
    assert_eq!(err.status(), 409, "expected 409, got {err:?}");
    assert_eq!(
        err.code(),
        expected_code,
        "expected {expected_code}, got {err:?}"
    );
}

#[tokio::test]
async fn add_lane_now_validation_400_and_409_conflicts_and_lane_row() {
    // Two distinct engines (`alpha` builds, `beta` reviews).
    let w = crew(arc(|n, root| match n {
        0 => built(root),
        _ => reviewed(vec![]),
    }))
    .await;
    let subject = w.built_work().await;

    // Unknown subject -> 404 NotFound.
    assert!(matches!(
        w.core
            .crew_add_review_lane("sha256:none", &json!({ "role": "accessibility" }))
            .await,
        Err(CoreError::NotFound(_))
    ));

    // 400 Bad Request validation errors.
    for bad in [
        json!([]),
        json!({ "role": "accessibility", "extra": 1 }),
        json!({ "role": "accessibility", "lane": "docs" }),
        json!({ "role": "Not A Token" }),
        json!({ "role": "accessibility", "instructions": "   " }),
        json!({ "role": "accessibility", "instructions": "x".repeat(1001) }),
        json!({ "role": "accessibility", "engine": "no-such-engine" }),
        json!({ "role": "accessibility", "tier": "high" }),
        json!({ "role": "accessibility", "when": "later" }),
        json!({ "role": "accessibility", "instructions": format!("use ghp_{}", "a1".repeat(18)) }),
        json!({ "role": "accessibility", "instructions": format!("run echo {KEY_MARKER}") }),
        json!({ "role": "security", "tier": "standard" }),
    ] {
        let err = w
            .core
            .crew_add_review_lane(&subject, &bad)
            .await
            .unwrap_err();
        assert_eq!(err.status(), 400, "expected 400 for {bad}, got {err:?}");
    }

    // Locked repo-rule lane refuses `tier: "standard"` with 400.
    std::fs::create_dir_all(w.repo.join(".orbyn")).unwrap();
    std::fs::write(
        w.repo.join(".orbyn/crew.json"),
        r#"{"lanes":[{"lane":"docs","locked":true}]}"#,
    )
    .unwrap();
    commit_all(&w.repo, "add locked docs lane rule");
    let locked_subject = w.built_work().await;
    let err = w
        .core
        .crew_add_review_lane(
            &locked_subject,
            &json!({ "role": "docs", "tier": "standard" }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.status(), 400, "{err:?}");

    // Distinct-engine conflict -> 409 `same_engine_conflict` when `beta` is available and caller names `alpha`.
    let err = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({ "role": "accessibility", "engine": "alpha", "when": "now" }),
        )
        .await
        .unwrap_err();
    assert_409(err, "same_engine_conflict");

    // Removed lane -> 409 `lane_removed`.
    w.core
        .crew_remove_review_lane(
            &subject,
            &json!({ "lane": "correctness", "reason": "waived by person" }),
        )
        .await
        .unwrap();
    let err = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "correctness" }))
        .await
        .unwrap_err();
    assert_409(err, "lane_removed");

    // Valid launch with `role` + `beta` + `tier: "lead"` + instructions returns `lane_row`.
    let added = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({
                "role": "accessibility",
                "instructions": "Check keyboard focus",
                "engine": "beta",
                "tier": "lead",
                "when": "now"
            }),
        )
        .await
        .unwrap();
    assert_eq!(added["started"], true, "{added}");
    assert_eq!(added["added_by"], "person");
    assert_eq!(added["after_pass"], false);
    assert_eq!(added["when"], "now");
    assert_eq!(added["lane"], "accessibility");
    let lane_row: FlowLane = serde_json::from_value(added["lane_row"].clone()).unwrap();
    assert_eq!(lane_row.lane, "accessibility");
    assert!(lane_row.added_by_person);
    assert!(!lane_row.added_after_pass);

    let lane_task_id = added["lane_task_id"].as_str().unwrap().to_owned();
    assert_eq!(lane_row.task, lane_task_id);
    w.until_state(&lane_task_id, "passed").await;

    let prompts = w.sent_to(&w.worker(&lane_task_id)).join("\n");
    assert!(
        prompts.contains("Additional focus from a person: Check keyboard focus"),
        "{prompts}"
    );
    let decision = w
        .core
        .store
        .crew_route_decisions(&lane_task_id)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(decision.assigned_by, RouteAssigner::Person);
    assert_eq!(decision.engine.as_str(), "beta");
    assert_eq!(decision.tier, RouteTier::Lead);

    let audits = w.core.store.list_audit(None, 200).unwrap();
    assert!(
        audits
            .iter()
            .any(|a| a.action == "crew.review.add_lane" && a.target == subject)
    );

    // Merged task -> 409 `task_ended`.
    let (merged_ans, err) = w
        .start(
            brief(json!({ "outcome": "Will merge", "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!err, "{merged_ans}");
    let merged_id = merged_ans["task"].as_str().unwrap().to_owned();
    w.until_state(&merged_id, "passed").await;
    let mut record = crate::crew::fixtures::merge_record(&merged_id, "/repo", "main", "alpha");
    record.crew_id = w.task(&merged_id).crew_id;
    w.core.store.add_crew_merge(&record).unwrap();
    let err = w
        .core
        .crew_add_review_lane(&merged_id, &json!({ "role": "accessibility" }))
        .await
        .unwrap_err();
    assert_409(err, "task_ended");

    // 64-lane cap -> 409 `lane_limit` (while re-running an existing lane is allowed).
    let now = crate::util::unix_now();
    for i in 0..63 {
        w.core
            .store
            .insert_added_lane(&AddedLane {
                id: format!("cap-{i}"),
                subject_id: subject.clone(),
                lane: format!("lane-{i}"),
                instructions: None,
                requested_engine: None,
                requested_tier: None,
                when_mode: "next_round".into(),
                after_pass: false,
                lane_task_id: None,
                state: "queued".into(),
                actor: "person".into(),
                created_unix: now,
                updated_unix: now,
            })
            .unwrap();
    }
    let err = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "brand-new-65" }))
        .await
        .unwrap_err();
    assert_409(err, "lane_limit");

    let rerun = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "accessibility", "when": "now" }))
        .await
        .unwrap();
    assert_eq!(rerun["started"], true);

    // Preview off -> 404 NotFound.
    let off = world(false, arc(|_, _| Turn::Silent)).await;
    assert!(matches!(
        off.core
            .crew_add_review_lane(&subject, &json!({ "role": "accessibility" }))
            .await,
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn single_vendor_explicit_same_engine_allows_in_full_and_conflicts_on_security_outside_full()
{
    let w = world_tiered(
        true,
        arc(|n, root| {
            if n == 0 {
                built(root)
            } else {
                reviewed(vec![])
            }
        }),
        &[("alpha", false)],
        true,
    )
    .await;
    let subject = w.built_work().await;

    // In Full mode with only `alpha`, explicit `engine: "alpha"` automatically records PersonOnce consent
    // and sets `same_engine_security_high` on security.
    let sec = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({ "role": "security", "engine": "alpha", "tier": "lead", "when": "now" }),
        )
        .await
        .unwrap();
    assert_eq!(sec["started"], true, "{sec}");
    let sec_task = sec["lane_task_id"].as_str().unwrap().to_owned();
    w.until_state(&sec_task, "passed").await;

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert!(detail.same_engine_security_high);
    let sec_lane = flow_lane(&detail, "security");
    assert!(sec_lane.added_by_person);
    assert_eq!(sec_lane.same_engine, Some(true));
    assert_eq!(
        sec_lane.same_engine_allowed_by,
        Some(CrewSameEngineAllowedBy::PersonOnce)
    );

    // In `on` mode, Auto engine keeps `review_consent_needed` prompt, while explicit `security` + same-engine -> 409.
    w.core
        .store
        .set_crew_autopilot_mode("default", "on")
        .unwrap();
    let err = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({ "role": "security", "engine": "alpha", "when": "now" }),
        )
        .await
        .unwrap_err();
    assert_409(err, "same_engine_conflict");

    let auto_res = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "accessibility", "when": "now" }))
        .await
        .unwrap();
    assert_eq!(auto_res["started"], false, "{auto_res}");
    assert_eq!(auto_res["state"], "needs_person");
    assert!(auto_res["same_engine_consent"].is_object());
}

#[tokio::test]
async fn add_lane_next_round_queues_launches_on_crew_review_and_cancels() {
    let gate = Arc::new(tokio::sync::Notify::new());
    let gate_clone = gate.clone();
    let w = crew(Arc::new(move |n, root| match n {
        0 => {
            std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
            Turn::Linger(
                crate::crew::tests::support::harness::report("done"),
                gate_clone.clone(),
            )
        }
        _ => reviewed(vec![]),
    }))
    .await;

    let (answer, err) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            key(),
        )
        .await;
    assert!(!err, "{answer}");
    let subject = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&subject, "verifying").await;

    // `when: "now"` while running -> 409 `task_not_passed`.
    let err = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "accessibility", "when": "now" }))
        .await
        .unwrap_err();
    assert_409(err, "task_not_passed");

    // Queue `accessibility` and `docs` (using `lane` alias for `docs`).
    let q1 = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({
                "role": "accessibility",
                "instructions": "Check contrast",
                "engine": "beta",
                "tier": "lead",
                "when": "next_round"
            }),
        )
        .await
        .unwrap();
    assert_eq!(q1["when"], "next_round");
    assert_eq!(q1["state"], "queued");
    assert_eq!(q1["started"], false);
    assert_eq!(q1["after_pass"], false);

    // Duplicate queued lane -> 409 `lane_already_queued`.
    let err = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({ "role": "accessibility", "when": "next_round" }),
        )
        .await
        .unwrap_err();
    assert_409(err, "lane_already_queued");

    let q2 = w
        .core
        .crew_add_review_lane(&subject, &json!({ "lane": "docs", "when": "next_round" }))
        .await
        .unwrap();

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert_eq!(detail.queued_lanes.len(), 2);
    assert_eq!(detail.queued_lanes[0].lane, "accessibility");
    assert_eq!(detail.queued_lanes[0].group, "code");
    assert_eq!(
        detail.queued_lanes[0].requested_engine.as_deref(),
        Some("beta")
    );
    assert_eq!(
        detail.queued_lanes[0].requested_tier.as_deref(),
        Some("lead")
    );

    // Cancel queued `docs`.
    let cancelled = w
        .core
        .crew_cancel_added_lane(&subject, &json!({ "id": q2["id"] }))
        .await
        .unwrap();
    assert_eq!(cancelled["cancelled"], true);
    assert_eq!(cancelled["state"], "cancelled");

    // Cancelling a non-added lane fails NotFound.
    assert!(matches!(
        w.core
            .crew_cancel_added_lane(&subject, &json!({ "role": "correctness" }))
            .await,
        Err(CoreError::NotFound(_))
    ));

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert_eq!(detail.queued_lanes.len(), 1);
    assert_eq!(detail.queued_lanes[0].lane, "accessibility");

    gate.notify_one();
    w.until_state(&subject, "passed").await;

    let launched = w.review(&subject, &["correctness"]).await;
    assert_eq!(launched.len(), 2, "{launched:?}");
    for id in &launched {
        w.until_state(id, "passed").await;
    }

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert!(detail.queued_lanes.is_empty());
    let acc = flow_lane(&detail, "accessibility");
    assert!(acc.added_by_person);
    assert!(!acc.added_after_pass);
    let prompts = w.sent_to(&w.worker(&acc.task)).join("\n");
    assert!(
        prompts.contains("Additional focus from a person: Check contrast"),
        "{prompts}"
    );
}

#[tokio::test]
async fn lane_after_pass_reopens_code_stage_blocks_merge_and_cancel_restores() {
    let main_branch = Arc::new(std::sync::OnceLock::<String>::new());
    let main_clone = main_branch.clone();
    let w = crew(Arc::new(move |n, root| match n {
        0 => {
            let main = main_clone.get().expect("main branch");
            crate::testing::run_git(root, &["checkout", "-q", main]);
            crate::testing::run_git(root, &["checkout", "-q", "-b", "work-0"]);
            std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
            commit_all(root, "work 0");
            Turn::Report(crate::crew::tests::support::harness::report("done"))
        }
        1 => reviewed(vec![]),
        _ => Turn::Hang,
    }))
    .await;
    let main = crate::crew::tests::forge::merge_queue::main_branch(&w.repo).await;
    main_branch.set(main.clone()).unwrap();
    let subject = w.built_work().await;
    let crew_id = w.task(&subject).crew_id;

    let corr_tasks = w.review(&subject, &["correctness"]).await;
    w.until_state(&corr_tasks[0], "passed").await;

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert_eq!(cell_state(&detail, FlowStage::Code), FlowCellState::Done);

    let target = crate::crew::MergeTarget {
        repo: w.repo.clone(),
        branch: main,
        owed: Some(vec!["correctness".into()]),
    };
    w.core
        .crew_queue_merge(&subject, &target, 1_800_000_000)
        .await
        .unwrap();

    // `lane-after-pass`: add `accessibility` now (hangs so we inspect Running & Blocked).
    let added = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "accessibility", "when": "now" }))
        .await
        .unwrap();
    assert_eq!(added["started"], true, "{added}");
    assert_eq!(added["after_pass"], true, "{added}");
    let acc_task = added["lane_task_id"].as_str().unwrap().to_owned();
    w.until_state(&acc_task, "running").await;

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert_eq!(cell_state(&detail, FlowStage::Code), FlowCellState::Running);
    let acc = flow_lane(&detail, "accessibility");
    assert!(acc.added_by_person);
    assert!(acc.added_after_pass);
    let corr = flow_lane(&detail, "correctness");
    assert!(!corr.added_by_person);
    assert!(!corr.added_after_pass);
    assert_eq!(corr.state, "passed");

    let outcomes = w
        .core
        .crew_process_merges(&target, 1_800_000_001)
        .await
        .unwrap();
    assert!(
        matches!(
            outcomes.as_slice(),
            [crate::crew::MergeOutcome::Blocked { why, .. }] if why.contains("running")
        ),
        "{outcomes:?}"
    );

    // H1 check: forbidden field names never appear across Flow read JSON.
    let list_json = serde_json::to_string(
        &w.core
            .crew_flow_tasks(&crew_id, None, None, None, Page::new(None, None).unwrap())
            .unwrap(),
    )
    .unwrap();
    let detail_json = serde_json::to_string(&detail).unwrap();
    let crews_json = serde_json::to_string(
        &w.core
            .crew_flow_crews(Page::new(None, None).unwrap())
            .unwrap(),
    )
    .unwrap();
    let lane_detail_json = serde_json::to_string(
        &w.core
            .crew_flow_lane(&subject, "accessibility")
            .await
            .unwrap(),
    )
    .unwrap();
    let non_lane_reads = format!("{list_json} {detail_json} {crews_json}");
    for field in ["worktree", "thread", "protected", "repro", "answer_key"] {
        assert!(!non_lane_reads.contains(field), "H1 read names {field}");
    }
    for field in ["worktree", "protected", "repro", "answer_key"] {
        assert!(
            !lane_detail_json.contains(field),
            "H1 lane read names {field}"
        );
    }

    // Cancelling `correctness` via `cancel-lane` must be refused.
    assert!(matches!(
        w.core
            .crew_cancel_added_lane(&subject, &json!({ "role": "correctness" }))
            .await,
        Err(CoreError::NotFound(_))
    ));

    // Cancel `accessibility`.
    let cancelled = w
        .core
        .crew_cancel_added_lane(&subject, &json!({ "role": "accessibility" }))
        .await
        .unwrap();
    assert_eq!(cancelled["cancelled"], true);
    assert_eq!(cancelled["state"], "cancelled");
    assert_eq!(w.task(&acc_task).state, "cancelled");

    let audits = w.core.store.list_audit(None, 200).unwrap();
    assert!(
        audits
            .iter()
            .any(|a| a.action == "crew.review.cancel_lane" && a.target == subject)
    );

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert_eq!(cell_state(&detail, FlowStage::Code), FlowCellState::Done);
    assert_eq!(cell_state(&detail, FlowStage::Finding), FlowCellState::Done);

    let outcomes = w
        .core
        .crew_process_merges(&target, 1_800_000_002)
        .await
        .unwrap();
    assert!(
        !matches!(
            outcomes.as_slice(),
            [crate::crew::MergeOutcome::Blocked { .. }]
        ),
        "expected unblocked merge after cancel, got {outcomes:?}"
    );
}

#[tokio::test]
async fn cancelling_added_lane_with_finding_clears_flow_high_risk_merge_and_forge_precondition() {
    // 1. Single-vendor Full mode: person-added same-engine `security` lane files & confirms a finding,
    //    raising `same_engine_security_high` and `review_security_requires_high`; cancelling clears all of them.
    let main_branch = Arc::new(std::sync::OnceLock::<String>::new());
    let main_clone = main_branch.clone();
    let w = world_tiered(
        true,
        arc(move |n, root| match n {
            0 => {
                let main = main_clone.get().expect("main branch");
                crate::testing::run_git(root, &["checkout", "-q", main]);
                crate::testing::run_git(root, &["checkout", "-q", "-b", "work-sec-1"]);
                std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
                commit_all(root, "work");
                Turn::Report(crate::crew::tests::support::harness::report("done"))
            }
            _ => reviewed(vec![crate::crew::tests::review::support::finding(
                "src/lib.txt",
                1,
                "Unsanitized input",
            )]),
        }),
        &[("alpha", false)],
        true,
    )
    .await;
    let main = crate::crew::tests::forge::merge_queue::main_branch(&w.repo).await;
    main_branch.set(main.clone()).unwrap();
    let subject = w.built_work().await;

    let target = crate::crew::MergeTarget {
        repo: w.repo.clone(),
        branch: main,
        owed: Some(Vec::new()),
    };
    w.core
        .crew_queue_merge(&subject, &target, 1_800_000_000)
        .await
        .unwrap();

    let sec = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({ "role": "security", "engine": "alpha", "tier": "lead", "when": "now" }),
        )
        .await
        .unwrap();
    assert_eq!(sec["started"], true, "{sec}");
    let sec_task = sec["lane_task_id"].as_str().unwrap().to_owned();
    w.until_state(&sec_task, "passed").await;

    let finding_id = w.first_finding(&subject);
    let (checked, check_err) = w
        .lead(
            "crew_check_finding",
            json!({
                "finding": finding_id,
                "repro": crate::crew::tests::review::support::repro("r-sec"),
            }),
        )
        .await;
    assert!(!check_err, "{checked}");

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert!(detail.lanes.iter().any(|l| l.lane == "security"));
    assert_eq!(detail.findings.len(), 1);
    assert!(detail.same_engine_security_high);
    assert!(w.core.review_security_requires_high(&subject).unwrap());
    let outcomes = w
        .core
        .crew_process_merges(&target, 1_800_000_001)
        .await
        .unwrap();
    assert!(
        matches!(
            outcomes.as_slice(),
            [crate::crew::MergeOutcome::Blocked { .. }]
        ),
        "{outcomes:?}"
    );

    w.core
        .crew_cancel_added_lane(&subject, &json!({ "role": "security" }))
        .await
        .unwrap();

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert!(
        !detail.lanes.iter().any(|l| l.lane == "security"),
        "{:?}",
        detail.lanes
    );
    assert!(detail.findings.is_empty(), "{:?}", detail.findings);
    assert!(!detail.same_engine_security_high);
    assert!(!w.core.review_security_requires_high(&subject).unwrap());
    let outcomes = w
        .core
        .crew_process_merges(&target, 1_800_000_002)
        .await
        .unwrap();
    assert!(
        !matches!(
            outcomes.as_slice(),
            [crate::crew::MergeOutcome::Blocked { .. }]
        ),
        "expected unblocked merge after cancel, got {outcomes:?}"
    );

    // 2. Forge precondition: cancelling an added `security` lane with a confirmed finding unblocks `forge_review_precondition`.
    let wf = crate::crew::tests::support::harness::world_forge_review(arc(|n, root| match n {
        0 => {
            std::fs::create_dir_all(root.join("src")).unwrap();
            std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
            commit_all(root, "work");
            Turn::Report(crate::crew::tests::support::harness::report("done"))
        }
        _ => reviewed(vec![crate::crew::tests::review::support::finding(
            "src/lib.txt",
            1,
            "Unsafe token check",
        )]),
    }))
    .await;
    let setup = crate::crew::tests::forge::merge::setup_world(
        r#"{"checks":[{"run":"echo repository-check"}]}"#,
        wf,
    )
    .await;
    let f_subject = setup.task.clone();
    let f_target = setup.target.clone();
    let (_state, fixture) = crate::crew::tests::forge::merge::fake(&setup).await;
    let entry = crate::source_control::forge::with_crew_fixture(fixture, async {
        setup
            .w
            .core
            .crew_queue_forge_merge(&f_subject, &f_target, 1_800_000_000)
            .await
            .unwrap()
    })
    .await;
    let f_sec = setup
        .w
        .core
        .crew_add_review_lane(&f_subject, &json!({ "role": "security", "when": "now" }))
        .await
        .unwrap();
    let f_sec_task = f_sec["lane_task_id"].as_str().unwrap().to_owned();
    setup.w.until_state(&f_sec_task, "passed").await;
    let f_finding = setup.w.first_finding(&f_subject);
    let (checked, check_err) = setup
        .w
        .lead(
            "crew_check_finding",
            json!({
                "finding": f_finding,
                "repro": crate::crew::tests::review::support::repro("r-forge-sec"),
            }),
        )
        .await;
    assert!(!check_err, "{checked}");
    assert!(
        setup
            .w
            .core
            .forge_review_precondition(&entry, &f_target)
            .await
            .unwrap()
            .is_some()
    );
    setup
        .w
        .core
        .crew_cancel_added_lane(&f_subject, &json!({ "role": "security" }))
        .await
        .unwrap();
    assert_eq!(
        setup
            .w
            .core
            .forge_review_precondition(&entry, &f_target)
            .await
            .unwrap(),
        None
    );

    // 3. Two-vendor merge queue: cancelling an added `accessibility` lane with an active `finding_check`
    //    cancels the `finding_check` task, clears `second_reviews` and `findings`, and unblocks `merge_blocker`.
    let main_branch = Arc::new(std::sync::OnceLock::<String>::new());
    let main_clone = main_branch.clone();
    let w2 = crew(arc(move |n, root| match n {
        0 => {
            let main = main_clone.get().expect("main branch");
            crate::testing::run_git(root, &["checkout", "-q", main]);
            crate::testing::run_git(root, &["checkout", "-q", "-b", "work-sec"]);
            std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
            commit_all(root, "work 0");
            Turn::Report(crate::crew::tests::support::harness::report("done"))
        }
        1 => reviewed(vec![]),
        2 => reviewed(vec![crate::crew::tests::review::support::finding(
            "src/lib.txt",
            1,
            "Low contrast button",
        )]),
        _ => Turn::Hang,
    }))
    .await;
    let main = crate::crew::tests::forge::merge_queue::main_branch(&w2.repo).await;
    main_branch.set(main.clone()).unwrap();
    let subject2 = w2.built_work().await;

    let corr = w2.review(&subject2, &["correctness"]).await;
    w2.until_state(&corr[0], "passed").await;

    let target2 = crate::crew::MergeTarget {
        repo: w2.repo.clone(),
        branch: main,
        owed: Some(vec!["correctness".into()]),
    };
    w2.core
        .crew_queue_merge(&subject2, &target2, 1_800_000_000)
        .await
        .unwrap();

    let acc = w2
        .core
        .crew_add_review_lane(
            &subject2,
            &json!({ "role": "accessibility", "when": "now" }),
        )
        .await
        .unwrap();
    let acc_task = acc["lane_task_id"].as_str().unwrap().to_owned();
    w2.until_state(&acc_task, "passed").await;

    let acc_finding = w2.first_finding(&subject2);
    let (check_ans, check_err) = w2
        .lead("crew_check_finding", json!({ "finding": acc_finding }))
        .await;
    assert!(!check_err, "{check_ans}");
    let check_task = check_ans["second_review"]["task"]
        .as_str()
        .unwrap()
        .to_owned();
    w2.until_state(&check_task, "running").await;

    w2.core
        .crew_cancel_added_lane(&subject2, &json!({ "role": "accessibility" }))
        .await
        .unwrap();
    assert_eq!(w2.task(&check_task).state, "cancelled");

    let detail2 = w2.core.crew_flow_task(&subject2).unwrap();
    assert!(
        !detail2.lanes.iter().any(|l| l.lane == "accessibility"),
        "{:?}",
        detail2.lanes
    );
    assert!(detail2.findings.is_empty(), "{:?}", detail2.findings);
    let status2 = w2.status(&subject2);
    assert!(
        status2["second_reviews"].as_array().unwrap().is_empty(),
        "{status2}"
    );

    let outcomes = w2
        .core
        .crew_process_merges(&target2, 1_800_000_001)
        .await
        .unwrap();
    assert!(
        !matches!(
            outcomes.as_slice(),
            [crate::crew::MergeOutcome::Blocked { .. }]
        ),
        "expected unblocked merge after cancel, got {outcomes:?}"
    );
}

#[tokio::test]
async fn active_lane_after_pass_stopped_needs_person_or_unchecked_blocks_merge_until_cancelled() {
    let main_branch = Arc::new(std::sync::OnceLock::<String>::new());
    let main_clone = main_branch.clone();
    let w = crew(arc(move |n, root| match n {
        0 => {
            let main = main_clone.get().expect("main branch");
            crate::testing::run_git(root, &["checkout", "-q", main]);
            crate::testing::run_git(root, &["checkout", "-q", "-b", "work-gate"]);
            std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
            commit_all(root, "work 0");
            Turn::Report(crate::crew::tests::support::harness::report("done"))
        }
        // Turn 1: `correctness` passes cleanly.
        1 => reviewed(vec![]),
        // Turn 2: `accessibility` crashes -> `stopped`.
        2 => Turn::Crash,
        // Turn 3: `performance` hangs so we can transition it to `needs_person`.
        3 => Turn::Hang,
        // Turn 4: `docs` passes with an unchecked finding.
        _ => reviewed(vec![crate::crew::tests::review::support::finding(
            "src/lib.txt",
            1,
            "Undocumented behavior",
        )]),
    }))
    .await;
    let main = crate::crew::tests::forge::merge_queue::main_branch(&w.repo).await;
    main_branch.set(main.clone()).unwrap();
    let subject = w.built_work().await;

    let corr = w.review(&subject, &["correctness"]).await;
    w.until_state(&corr[0], "passed").await;

    let target = crate::crew::MergeTarget {
        repo: w.repo.clone(),
        branch: main,
        owed: Some(vec!["correctness".into()]),
    };
    w.core
        .crew_queue_merge(&subject, &target, 1_800_000_000)
        .await
        .unwrap();

    // 1. `stopped` lane-after-pass blocks merge until cancelled.
    let acc = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "accessibility", "when": "now" }))
        .await
        .unwrap();
    let acc_task = acc["lane_task_id"].as_str().unwrap().to_owned();
    w.until_state(&acc_task, "stopped").await;

    let outcomes = w
        .core
        .crew_process_merges(&target, 1_800_000_001)
        .await
        .unwrap();
    assert!(
        matches!(
            outcomes.as_slice(),
            [crate::crew::MergeOutcome::Blocked { why, .. }]
                if why.contains("accessibility review has no passing current-candidate lane Gate")
        ),
        "{outcomes:?}"
    );
    w.core
        .crew_cancel_added_lane(&subject, &json!({ "role": "accessibility" }))
        .await
        .unwrap();

    // 2. `needs_person` lane-after-pass blocks merge until cancelled.
    let perf = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "performance", "when": "now" }))
        .await
        .unwrap();
    let perf_task = perf["lane_task_id"].as_str().unwrap().to_owned();
    w.until("perf turn started", |w| w.handed.lock().unwrap().len() >= 4)
        .await;
    w.core
        .crew_needs_person(&perf_task, "waiting on a person", false);
    assert_eq!(w.task(&perf_task).state, "needs_person");

    let outcomes = w
        .core
        .crew_process_merges(&target, 1_800_000_002)
        .await
        .unwrap();
    assert!(
        matches!(
            outcomes.as_slice(),
            [crate::crew::MergeOutcome::Blocked { why, .. }]
                if why.contains("performance review has no passing current-candidate lane Gate")
        ),
        "{outcomes:?}"
    );
    w.core
        .crew_cancel_added_lane(&subject, &json!({ "role": "performance" }))
        .await
        .unwrap();

    // 3. `passed` lane-after-pass with an unchecked finding blocks merge until cancelled.
    let docs = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "docs", "when": "now" }))
        .await
        .unwrap();
    let docs_task = docs["lane_task_id"].as_str().unwrap().to_owned();
    w.until_state(&docs_task, "passed").await;

    let outcomes = w
        .core
        .crew_process_merges(&target, 1_800_000_003)
        .await
        .unwrap();
    assert!(
        matches!(
            outcomes.as_slice(),
            [crate::crew::MergeOutcome::Blocked { why, .. }]
                if why.contains("docs review has no passing current-candidate lane Gate")
        ),
        "{outcomes:?}"
    );

    w.core
        .crew_cancel_added_lane(&subject, &json!({ "role": "docs" }))
        .await
        .unwrap();
    let outcomes = w
        .core
        .crew_process_merges(&target, 1_800_000_004)
        .await
        .unwrap();
    assert!(
        !matches!(
            outcomes.as_slice(),
            [crate::crew::MergeOutcome::Blocked { .. }]
        ),
        "expected unblocked merge after cancel, got {outcomes:?}"
    );
}

#[tokio::test]
async fn cancelling_same_engine_added_lane_and_readding_exposes_round_2_consent() {
    let w = world_tiered(
        true,
        arc(|n, root| {
            if n == 0 {
                built(root)
            } else {
                reviewed(vec![])
            }
        }),
        &[("alpha", false)],
        true,
    )
    .await;
    let subject = w.built_work().await;

    // Pass `correctness` cleanly in Full mode so we can also verify `pending_consent_in_group` blocks `after_pass`.
    let corr = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({ "role": "correctness", "engine": "alpha", "when": "now" }),
        )
        .await
        .unwrap();
    let corr_task = corr["lane_task_id"].as_str().unwrap().to_owned();
    w.until_state(&corr_task, "passed").await;

    // Launch round 1 of same-engine `accessibility`, wait for it to pass, then cancel it.
    let round1 = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({ "role": "accessibility", "engine": "alpha", "when": "now" }),
        )
        .await
        .unwrap();
    assert_eq!(round1["started"], true, "{round1}");
    let round1_task = round1["lane_task_id"].as_str().unwrap().to_owned();
    w.until_state(&round1_task, "passed").await;

    w.core
        .crew_cancel_added_lane(&subject, &json!({ "role": "accessibility" }))
        .await
        .unwrap();

    // Switch to `on` mode so auto-routing `accessibility` requires person consent on round 2.
    w.core
        .store
        .set_crew_autopilot_mode("default", "on")
        .unwrap();
    let readd = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "accessibility", "when": "now" }))
        .await
        .unwrap();
    assert_eq!(readd["started"], false, "{readd}");
    assert_eq!(readd["state"], "needs_person", "{readd}");
    let consent_id = readd["same_engine_consent"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(readd["same_engine_consent"]["round"], 2, "{readd}");

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert_eq!(
        detail.review_consents.len(),
        1,
        "{:?}",
        detail.review_consents
    );
    assert_eq!(detail.review_consents[0].id, consent_id);
    assert_eq!(detail.review_consents[0].lane, "accessibility");
    assert_eq!(detail.review_consents[0].round, 2);
    assert!(detail.review_consents[0].can_answer);
    assert_eq!(
        cell_state(&detail, FlowStage::Code),
        FlowCellState::NeedsYou
    );

    // Pending `round = 2` consent in the `code` group keeps `after_pass == false` even though `correctness` passed.
    let queued = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "docs", "when": "next_round" }))
        .await
        .unwrap();
    assert_eq!(queued["after_pass"], false, "{queued}");
    w.core
        .crew_cancel_added_lane(&subject, &json!({ "id": queued["id"] }))
        .await
        .unwrap();

    // Answering the `round = 2` consent routes and runs round 2 cleanly.
    let answered = w
        .core
        .crew_review_consent(
            &subject,
            &json!({ "request": consent_id, "choice": "once" }),
        )
        .await
        .unwrap();
    assert_eq!(answered["routed"], true, "{answered}");
    assert_eq!(answered["state"], "running", "{answered}");
    let round2_task = answered["task"].as_str().unwrap().to_owned();
    w.until_state(&round2_task, "passed").await;

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert!(detail.review_consents.is_empty());
    assert_eq!(flow_lane(&detail, "accessibility").round, 2);
}

#[tokio::test]
async fn after_pass_requires_passing_lane_gates_without_undismissed_findings_or_stopped_siblings() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let crash_next = Arc::new(AtomicBool::new(false));
    let crash_flag = crash_next.clone();
    let w = crew(arc(move |n, root| {
        if crash_flag.load(Ordering::SeqCst) {
            return Turn::Crash;
        }
        match n {
            0 => built(root),
            // Turn 1 (`correctness`): files an unchecked finding.
            1 => reviewed(vec![crate::crew::tests::review::support::finding(
                "src/lib.txt",
                1,
                "Unchecked issue",
            )]),
            _ => reviewed(vec![]),
        }
    }))
    .await;
    let subject = w.built_work().await;

    let corr = w.review(&subject, &["correctness"]).await;
    w.until_state(&corr[0], "passed").await;
    let finding_id = w.first_finding(&subject);

    // 1. Undismissed unchecked finding in `correctness` -> `after_pass == false`.
    let q1 = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({ "role": "accessibility", "when": "next_round" }),
        )
        .await
        .unwrap();
    assert_eq!(q1["after_pass"], false, "{q1}");
    w.core
        .crew_cancel_added_lane(&subject, &json!({ "id": q1["id"] }))
        .await
        .unwrap();

    // 2. Confirmed blocking finding in `correctness` -> `after_pass == false`.
    let (checked, check_err) = w
        .lead(
            "crew_check_finding",
            json!({
                "finding": finding_id,
                "repro": crate::crew::tests::review::support::repro("r-after-pass"),
            }),
        )
        .await;
    assert!(!check_err, "{checked}");

    let q2 = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({ "role": "accessibility", "when": "next_round" }),
        )
        .await
        .unwrap();
    assert_eq!(q2["after_pass"], false, "{q2}");
    w.core
        .crew_cancel_added_lane(&subject, &json!({ "id": q2["id"] }))
        .await
        .unwrap();

    // 3. Launch sibling `docs` (crashes -> `stopped`), then dismiss `finding_id`:
    //    `docs` is `stopped`, so `after_pass` stays `false` until `docs` is cancelled.
    crash_next.store(true, Ordering::SeqCst);
    let docs = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "docs", "when": "now" }))
        .await
        .unwrap();
    let docs_task = docs["lane_task_id"].as_str().unwrap().to_owned();
    w.until_state(&docs_task, "stopped").await;
    crash_next.store(false, Ordering::SeqCst);

    w.core
        .crew_dismiss_finding(&finding_id, &json!({ "reason": "Not a problem" }))
        .await
        .unwrap();

    let q3 = w
        .core
        .crew_add_review_lane(
            &subject,
            &json!({ "role": "accessibility", "when": "next_round" }),
        )
        .await
        .unwrap();
    assert_eq!(q3["after_pass"], false, "{q3}");
    w.core
        .crew_cancel_added_lane(&subject, &json!({ "id": q3["id"] }))
        .await
        .unwrap();

    // 4. Cancel the `stopped` `docs` sibling: now `correctness` passes its gate and `after_pass == true`.
    w.core
        .crew_cancel_added_lane(&subject, &json!({ "role": "docs" }))
        .await
        .unwrap();
    let acc = w
        .core
        .crew_add_review_lane(&subject, &json!({ "role": "accessibility", "when": "now" }))
        .await
        .unwrap();
    assert_eq!(acc["started"], true, "{acc}");
    assert_eq!(acc["after_pass"], true, "{acc}");
}
