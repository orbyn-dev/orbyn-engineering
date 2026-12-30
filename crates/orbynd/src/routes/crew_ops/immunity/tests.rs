//! HTTP transport tests for Bug Immunity (`/api/crew/projects/{id}/counterexamples/immunity`).

use std::sync::Arc;

use async_trait::async_trait;
use orbyn_core::crew::counterexamples::immunity::{
    ExecutionTrace, ImmunityRule, ImmunityTargetEvaluator, OwnerSlot, RulePattern, ScheduleKind,
    Terminal, TransferSchedule,
};
use orbyn_core::crew::fixtures;
use serde_json::json;
use tokio::sync::watch;

use super::fixture;

struct CleanEvaluator;

#[async_trait]
impl ImmunityTargetEvaluator for CleanEvaluator {
    async fn execute(
        &self,
        schedule: &TransferSchedule,
        cancel: watch::Receiver<bool>,
    ) -> orbyn_core::Result<ExecutionTrace> {
        if *cancel.borrow() {
            return Ok(ExecutionTrace {
                terminal: Terminal::FixtureError,
                reported_violation: false,
                events: Vec::new(),
            });
        }
        let owner = if schedule.kind == ScheduleKind::NegativeControl {
            OwnerSlot::Initial
        } else {
            OwnerSlot::Current
        };
        Ok(ExecutionTrace {
            terminal: Terminal::Completed,
            reported_violation: false,
            events: vec![(owner, Some(owner), false)],
        })
    }
}

fn sample_rule(id: &str) -> ImmunityRule {
    ImmunityRule::extract(
        id,
        "Stale completion owner guard",
        "voice",
        "09b225ae81",
        RulePattern::OwnershipHandoff,
    )
    .unwrap()
}

#[tokio::test]
async fn immunity_routes_enforce_preview_auth_person_key_and_lifecycle_happy_path() {
    // 1. Crew Preview off -> 404 on all three immunity endpoints.
    let off = fixture::serve_crew_with(
        "orbynd-crew-immunity-off",
        false,
        false,
        fixture::person_access("person-key"),
    );
    let off_base = "/api/crew/projects/proj-1/counterexamples/immunity";
    assert_eq!(off.call_person("GET", off_base, None, true).await.0, 404);
    assert_eq!(
        off.call_person(
            "POST",
            &format!("{off_base}/rules/r1/decide"),
            Some(json!({ "action": "accept" })),
            true,
        )
        .await
        .0,
        404
    );
    assert_eq!(
        off.call_person(
            "POST",
            &format!("{off_base}/evaluate"),
            Some(json!({})),
            true
        )
        .await
        .0,
        404
    );

    // 2. Crew Preview on: missing auth -> 401; missing person key -> 403; authorized -> 200.
    let served = fixture::serve_crew_with(
        "orbynd-crew-immunity",
        true,
        false,
        fixture::person_access("person-key"),
    );
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "Immunity",
        false,
    );

    let base = format!("/api/crew/projects/{}/counterexamples/immunity", project.id);
    let decide_path = format!("{base}/rules/rule-1/decide");
    let eval_path = format!("{base}/evaluate");
    let eval_body = json!({
        "ruleId": "rule-1",
        "target": {
            "componentId": "billing",
            "ownerTokenKind": "session_gen",
            "startOp": "start",
            "transferOp": "transfer",
            "completeOp": "complete",
            "stateProbeOp": "probe"
        }
    });

    // Untrusted project -> 403 on all three immunity endpoints even with valid auth + person key.
    assert_eq!(served.call_person("GET", &base, None, true).await.0, 403);
    assert_eq!(
        served
            .call_person(
                "POST",
                &decide_path,
                Some(json!({ "action": "accept" })),
                true,
            )
            .await
            .0,
        403
    );
    assert_eq!(
        served
            .call_person("POST", &eval_path, Some(eval_body.clone()), true)
            .await
            .0,
        403
    );

    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    served
        .core
        .crew_immunity_propose_rule(&project.id, sample_rule("rule-1"))
        .unwrap();
    served
        .core
        .set_immunity_evaluator_for_test(Some(Arc::new(CleanEvaluator)));

    // Missing service token -> 401.
    assert_eq!(served.call_as("GET", &base, None, None, None).await.0, 401);
    assert_eq!(
        served
            .call_as(
                "POST",
                &decide_path,
                Some(json!({ "action": "accept" })),
                None,
                None,
            )
            .await
            .0,
        401
    );
    assert_eq!(
        served
            .call_as("POST", &eval_path, Some(eval_body.clone()), None, None)
            .await
            .0,
        401
    );

    // Missing person key -> 403 on enforced Person POST routes.
    assert_eq!(
        served
            .call_person(
                "POST",
                &decide_path,
                Some(json!({ "action": "accept" })),
                false,
            )
            .await
            .0,
        403
    );
    assert_eq!(
        served
            .call_person("POST", &eval_path, Some(eval_body.clone()), false)
            .await
            .0,
        403
    );

    // Local GET -> 200.
    let (status, initial_view) = served.call_person("GET", &base, None, false).await;
    assert_eq!(status, 200, "{initial_view}");
    assert_eq!(initial_view["enabled"], json!(true));
    assert_eq!(initial_view["rules"][0]["state"], json!("proposed"));
    assert_eq!(initial_view["runs"], json!([]));

    // Provisional evaluation with person key -> 200, does not auto-promote rule.
    let (status, prov_report) = served
        .call_person("POST", &eval_path, Some(eval_body), true)
        .await;
    assert_eq!(status, 200, "{prov_report}");
    assert_eq!(prov_report["provisional"], json!(true));
    assert_eq!(prov_report["verdict"], json!("fixVerifiedWithControls"));

    let (status, after_prov) = served.call_person("GET", &base, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(after_prov["rules"][0]["state"], json!("proposed"));
    assert_eq!(after_prov["runs"].as_array().unwrap().len(), 1);

    // Person accepts rule -> 200 (`active`).
    let (status, accepted) = served
        .call_person(
            "POST",
            &decide_path,
            Some(json!({ "action": "accept", "reason": "Verified on billing" })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{accepted}");
    assert_eq!(accepted["state"], json!("active"));
    assert_eq!(accepted["decisionReason"], json!("Verified on billing"));

    // Non-provisional evaluation on active rule -> 200.
    let (status, active_report) = served
        .call_person(
            "POST",
            &eval_path,
            Some(json!({
                "ruleId": "rule-1",
                "provisional": false,
                "target": {
                    "componentId": "permissions",
                    "ownerTokenKind": "session_gen",
                    "startOp": "start",
                    "transferOp": "transfer",
                    "completeOp": "complete",
                    "stateProbeOp": "probe"
                }
            })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{active_report}");
    assert_eq!(active_report["provisional"], json!(false));
    assert_eq!(active_report["verdict"], json!("fixVerifiedWithControls"));

    // Person retires active rule -> 200 (`retired`).
    let (status, retired) = served
        .call_person(
            "POST",
            &decide_path,
            Some(json!({ "action": "retire" })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{retired}");
    assert_eq!(retired["state"], json!("retired"));

    let (status, final_view) = served.call_person("GET", &base, None, false).await;
    assert_eq!(status, 200);
    assert_eq!(final_view["rules"][0]["state"], json!("retired"));
    assert_eq!(final_view["runs"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn immunity_evaluate_route_uses_default_production_evaluator_without_test_hook() {
    let served = fixture::serve_crew_with(
        "orbynd-crew-immunity-prod",
        true,
        false,
        fixture::person_access("person-key"),
    );
    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    let project = fixtures::project(
        &served.core,
        &repo_root.to_string_lossy(),
        "ImmunityProd",
        true,
    );
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    served
        .core
        .crew_immunity_propose_rule(&project.id, sample_rule("rule-prod"))
        .unwrap();

    let eval_path = format!(
        "/api/crew/projects/{}/counterexamples/immunity/evaluate",
        project.id
    );
    let (status, report) = served
        .call_person(
            "POST",
            &eval_path,
            Some(json!({
                "ruleId": "rule-prod",
                "target": {
                    "componentId": "diff_open_changed",
                    "ownerTokenKind": "session_gen",
                    "startOp": "start",
                    "transferOp": "transfer",
                    "completeOp": "complete",
                    "stateProbeOp": "probe"
                }
            })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["verdict"], json!("fixVerifiedWithControls"));
    assert_eq!(report["positiveControlPassed"], json!(true));
    assert_eq!(report["negativeControlPassed"], json!(true));

    // Missing revision fails explicitly via HTTP 404.
    let (status, missing) = served
        .call_person(
            "POST",
            &eval_path,
            Some(json!({
                "ruleId": "rule-prod",
                "targetRevision": "0000000000deadbeef",
                "target": {
                    "componentId": "diff_open_changed",
                    "ownerTokenKind": "session_gen",
                    "startOp": "start",
                    "transferOp": "transfer",
                    "completeOp": "complete",
                    "stateProbeOp": "probe"
                }
            })),
            true,
        )
        .await;
    assert_eq!(status, 404, "{missing}");
}
