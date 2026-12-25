//! Round-4 hardening regressions: the calibration fixture is refused by the Chief tools, and
//! dismissing an escalated finding stops its waiting Crew task in the same transaction.
use std::sync::Arc;

use orbyn_contracts::{CounterexampleFixture, FindingDecision, FindingState, FindingVerdict};
use serde_json::{Value, json};

use super::test_support::{
    binding, crew_task, finding, person_message, plain_core, repair_assignment, save_team_profile,
    scenario_draft, stub_core, trusted_project,
};
use crate::Core;
use crate::error::CoreError;
use crate::testing::TempDir;
use crate::tools::mcp::McpBinding;

const DRAFT_TOOL: &str = "crew_counterexample_draft";
const DISPATCH_TOOL: &str = "crew_counterexample_dispatch";

async fn call(core: &Arc<Core>, binding: &McpBinding, tool: &str, args: &Value) -> (Value, bool) {
    let (text, failed) = core.crew_tool_text(binding, tool, args).await;
    (
        serde_json::from_str(&text).unwrap_or_else(|_| json!(text)),
        failed,
    )
}

#[tokio::test]
async fn the_chief_draft_tool_refuses_the_calibration_fixture() {
    let dir = TempDir::new();
    let core = plain_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "calibration-draft");
    let binding = binding(&thread, "run-calibration");
    person_message(
        &core,
        &thread.id,
        "run-calibration",
        "The calibration page flickers.",
    );
    let mut spec = serde_json::to_value(super::test_support::scenario_spec()).unwrap();
    spec["fixture"] = json!("reviewsSwitchIdentityFixture");
    let (reply, failed) = call(
        &core,
        &binding,
        DRAFT_TOOL,
        &json!({ "title": "Calibration", "spec": spec }),
    )
    .await;
    assert!(failed, "{reply}");
    assert!(
        reply["message"]
            .as_str()
            .unwrap_or_default()
            .contains("calibration"),
        "{reply}"
    );
    assert!(
        core.crew_counterexample_project(&project)
            .await
            .unwrap()
            .scenarios
            .is_empty()
    );
}

#[tokio::test]
async fn the_chief_dispatch_tool_refuses_a_calibration_finding() {
    let dir = TempDir::new();
    let core = stub_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "calibration-dispatch");
    save_team_profile(&core, &project).await;
    let mut draft = scenario_draft("Calibration", None, None);
    draft.spec.fixture = CounterexampleFixture::ReviewsSwitchIdentityFixture;
    let scenario = core
        .crew_counterexample_create(&project, draft, true)
        .unwrap();
    let mut row = finding(
        &project,
        Some(&thread.id),
        FindingState::Assigned,
        Some(repair_assignment("builder", "reviewer", None)),
        0,
        "find-calibration",
    );
    row.scenario_id = scenario.id.clone();
    row.scenario_version = scenario.version;
    row.scenario_digest = scenario.digest.clone();
    core.store.counterexample_insert_finding(&row).unwrap();
    let binding = binding(&thread, "run-calibration-dispatch");
    let (reply, failed) = call(
        &core,
        &binding,
        DISPATCH_TOOL,
        &json!({ "finding_id": "find-calibration" }),
    )
    .await;
    assert!(failed, "{reply}");
    assert!(
        reply["message"]
            .as_str()
            .unwrap_or_default()
            .contains("calibration"),
        "{reply}"
    );
}

#[tokio::test]
async fn dismissing_an_escalated_finding_stops_its_linked_waiting_task() {
    let dir = TempDir::new();
    let core = stub_core(&dir);
    let (project, thread) = trusted_project(&core, &dir, "dismiss-stop");
    save_team_profile(&core, &project).await;
    let task_id = crew_task(&core, &thread.id, "Repair the reviews identity mismatch");
    let row = finding(
        &project,
        Some(&thread.id),
        FindingState::Assigned,
        Some(repair_assignment("builder", "reviewer", Some(&task_id))),
        0,
        "find-dismiss-stop",
    );
    core.store.counterexample_insert_finding(&row).unwrap();
    // Escalation moves the linked task to the person's queue.
    for _ in 0..2 {
        core.crew_counterexample_verify_finding(
            &project,
            "find-dismiss-stop",
            FindingVerdict {
                digest: "digest-find-dismiss-stop".into(),
                passed: false,
                run_id: None,
                variation_run_id: None,
                note: None,
            },
        )
        .unwrap();
    }
    let escalated = core
        .crew_counterexample_finding(&project, "find-dismiss-stop")
        .unwrap();
    assert_eq!(escalated.state, FindingState::Escalated);
    assert_eq!(
        core.store.crew_task(&task_id).unwrap().unwrap().state,
        "needs_person"
    );
    let dismissed = core
        .crew_counterexample_dismiss_finding(
            &project,
            "find-dismiss-stop",
            FindingDecision {
                digest: escalated.digest.clone(),
                reason: Some("Stop this repair.".into()),
            },
        )
        .unwrap();
    assert_eq!(dismissed.state, FindingState::Dismissed);
    assert_eq!(
        core.store.crew_task(&task_id).unwrap().unwrap().state,
        "stopped"
    );
    assert!(matches!(
        core.crew_counterexample_delete_finding(&project, "find-dismiss-stop"),
        Ok(())
    ));
    assert!(matches!(
        core.crew_counterexample_delete_finding(&project, "find-dismiss-stop"),
        Err(CoreError::NotFound(_))
    ));
    // The assignment is not re-authorised automatically.
    assert!(
        core.crew_needs_you()
            .unwrap()
            .items
            .iter()
            .all(|item| item.id != task_id)
    );
}
