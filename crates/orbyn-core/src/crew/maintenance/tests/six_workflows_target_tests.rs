use super::autonomous_pilot_support::PilotEnv;
use super::six_workflows_support::{BridgeDriver, configure_all_workflows};
use orbyn_contracts::{AutonomousJobStatus, AutonomousMaintenanceMode, AutonomousWorkflow};
use std::sync::Arc;

#[tokio::test]
async fn autonomous_tip_replay_requires_explicit_permission_and_passing_tests() {
    use super::six_workflows_support::commit_file;
    use orbyn_contracts::{SetMaintenancePolicyRequest, TimeMachineCheckOutcome as Check};

    for (grant, passes, expected) in [
        (false, true, Check::NotRun),
        (true, false, Check::Failed),
        (true, true, Check::Passed),
    ] {
        let env = PilotEnv::open_with(true, false, |r| Arc::new(BridgeDriver(r))).await;
        let test = format!(
            "import test from 'node:test'; import assert from 'node:assert/strict'; test('parent', () => assert.ok({passes}));"
        );
        commit_file(&env.project_dir, "src/parent.test.mjs", &test, "parent");
        let tip = commit_file(
            &env.project_dir,
            "src/parent.test.mjs",
            "throw Error('wrong revision');",
            "regression",
        );
        let tool = if grant {
            "time_machine_node_test"
        } else {
            "cargo_test"
        };
        let policy: SetMaintenancePolicyRequest = serde_json::from_value(serde_json::json!({
            "mode": "autonomous", "enabledWorkflows": ["time_machine"],
            "allowedTools": [tool], "allowedPaths": ["src/"], "allowedRoles": ["builder"],
            "approvedRunnerDigest": "pilot-digest", "maxConcurrency": 1,
            "timeBudgetSecs": 1200, "costBudgetCents": 1000
        }))
        .unwrap();
        env.core
            .set_autonomous_maintenance_policy(&env.project, policy, "person")
            .unwrap();
        let (job, report) = env
            .core
            .dispatch_autonomous_time_machine(&env.project, &tip, &tip, Some("HEAD"), true)
            .await
            .unwrap();
        let report = report.unwrap();
        assert!(report.git_replay_ok);
        assert_eq!(report.test_status, expected);
        assert_eq!(report.behaviorally_verified, grant && passes);
        assert_eq!(report.verification_commands.is_empty(), !grant);
        let key = job.unwrap().job_key.unwrap();
        let saved = env.jobs().into_iter().find(|j| j.job_key == key).unwrap();
        assert_eq!(saved.receipt_confirmed, grant && passes);
        assert_eq!(
            saved.status,
            if grant && passes {
                AutonomousJobStatus::Completed
            } else {
                AutonomousJobStatus::Blocked
            }
        );
        env.core.runs.shutdown().await;
    }
}

#[tokio::test]
async fn stale_explicit_targets_never_switch_to_other_eligible_work() {
    use super::autonomous_helpers::cx_job;
    use super::six_workflows_support::seed_all_workflow_prereqs;
    use tokio_util::sync::CancellationToken;
    let mut env = PilotEnv::open_with(true, false, |r| Arc::new(BridgeDriver(r))).await;
    let (head, _, _) = seed_all_workflow_prereqs(&mut env);
    configure_all_workflows(&env, AutonomousMaintenanceMode::Autonomous);
    for (workflow, target) in [
        (AutonomousWorkflow::BugImmunity, "missing:billing"),
        (AutonomousWorkflow::BugImmunity, "escape:unknown"),
        (AutonomousWorkflow::IntentDebugger, "decision:missing"),
        (AutonomousWorkflow::IntentDebugger, "dep:missing"),
        (AutonomousWorkflow::ComplexityReduction, "missing-run"),
        (AutonomousWorkflow::TimeMachine, "missing-revision"),
    ] {
        let mut job = cx_job(
            "test".into(),
            &env.project,
            &head,
            "dependency_change",
            "stale".into(),
        );
        job.workflow = workflow;
        job.feature_key = Some(target.to_owned());
        let result = env
            .core
            .execute_autonomous_maintenance_job(
                &env.project,
                true,
                &job,
                None,
                &CancellationToken::new(),
            )
            .await;
        assert_eq!(result.status, AutonomousJobStatus::Blocked, "{target}");
        assert!(!result.receipt_confirmed);
    }
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn observe_producers_keep_the_bound_reality_run_across_revalidation_and_drift() {
    let mut env = PilotEnv::open_with(true, false, |r| Arc::new(BridgeDriver(r))).await;
    let (head, _, watcher) = super::six_workflows_support::seed_all_workflow_prereqs(&mut env);
    let run = env
        .core
        .store
        .list_reality_runs(&env.project)
        .unwrap()
        .remove(0);
    configure_all_workflows(&env, AutonomousMaintenanceMode::Observe);
    env.core
        .record_feature_revalidation(
            &env.project,
            &watcher,
            &head,
            true,
            Some("ci://pass/observe"),
        )
        .unwrap();
    let files = ["src/client.rs", "b.rs", "c.rs", "d.rs", "e.rs"].map(String::from);
    let affected = env
        .core
        .record_semantic_impact_drift(&env.project, &files)
        .unwrap();
    assert!(affected.iter().any(|feat| feat.id == watcher));
    let jobs: Vec<_> = env
        .jobs()
        .into_iter()
        .filter(|j| j.workflow == AutonomousWorkflow::ComplexityReduction)
        .collect();
    assert_eq!(jobs.len(), 2);
    for job in jobs {
        assert_eq!(job.feature_key.as_deref(), Some(run.id.as_str()));
        assert_eq!(job.status, AutonomousJobStatus::Queued);
    }
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn ownership_producer_requires_unique_current_rule_and_changed_source_blob() {
    use super::hooks::VOICE_SOURCE;
    use super::six_workflows_support::{commit_file, immunity_rule, seed_all_workflow_prereqs};
    let mut env = PilotEnv::open_with(true, false, |r| Arc::new(BridgeDriver(r))).await;
    let (head, _, _) = seed_all_workflow_prereqs(&mut env);
    let notify = |path: &str| {
        env.core
            .mark_features_at_risk_for_change(&env.project, &[path.into()], &[], &[])
            .unwrap();
    };
    notify(VOICE_SOURCE); // No policy.
    configure_all_workflows(&env, AutonomousMaintenanceMode::Observe);
    notify("other/session.rs");
    env.core
        .crew_immunity_propose_rule(&env.project, immunity_rule("first-voice", &head))
        .unwrap();
    env.core
        .crew_immunity_propose_rule(&env.project, immunity_rule("other-voice", &head))
        .unwrap();
    notify(VOICE_SOURCE); // Two eligible rules are ambiguous.
    let next = commit_file(
        &env.project_dir,
        "unrelated.rs",
        "// not a fix",
        "unrelated",
    );
    notify(VOICE_SOURCE); // Existing rules are stale.
    env.core
        .crew_immunity_propose_rule(&env.project, immunity_rule("unchanged", &next))
        .unwrap();
    notify(VOICE_SOURCE); // Even a current rule needs a changed source blob.
    assert!(
        !env.jobs()
            .iter()
            .any(|j| j.workflow == AutonomousWorkflow::BugImmunity)
    );
    env.core.runs.shutdown().await;
}

#[tokio::test]
async fn rejected_redial_fix_and_unrelated_edits_cannot_create_proposals() {
    use super::hooks::{REDIAL_TEST, VOICE_SOURCE};
    use super::six_workflows_support::{immunity_rule, seed_all_workflow_prereqs};
    use crate::testing::run_git;
    use orbyn_contracts::{
        ImmunityRuleDecisionAction, ImmunityRuleDecisionRequest, ImmunityRuleState,
    };
    let mut env = PilotEnv::open_with(true, false, |r| Arc::new(BridgeDriver(r))).await;
    let (head, _, _) = seed_all_workflow_prereqs(&mut env);
    configure_all_workflows(&env, AutonomousMaintenanceMode::Observe);
    env.core
        .crew_immunity_propose_rule(&env.project, immunity_rule("declined", &head))
        .unwrap();
    env.core
        .crew_immunity_decide_rule(
            &env.project,
            "declined",
            ImmunityRuleDecisionRequest {
                action: ImmunityRuleDecisionAction::Reject,
                reason: Some("not applicable".into()),
                digest: None,
            },
        )
        .unwrap();
    let notify = || {
        env.core
            .mark_features_at_risk_for_change(
                &env.project,
                &[VOICE_SOURCE.into(), REDIAL_TEST.into()],
                &[],
                &[],
            )
            .unwrap()
    };
    notify();
    for path in [VOICE_SOURCE, REDIAL_TEST] {
        let file = env.project_dir.join(path);
        let content = std::fs::read_to_string(&file).unwrap();
        std::fs::write(file, format!("// unrelated edit\n{content}")).unwrap();
    }
    run_git(
        &env.project_dir,
        &["commit", "-qam", "unrelated edits to both files"],
    );
    notify();
    let rules = env.core.store.crew_immunity_rules(&env.project).unwrap();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].state, ImmunityRuleState::Rejected);
    assert!(
        !env.jobs()
            .iter()
            .any(|j| j.workflow == AutonomousWorkflow::BugImmunity)
    );
    env.core.runs.shutdown().await;
}
