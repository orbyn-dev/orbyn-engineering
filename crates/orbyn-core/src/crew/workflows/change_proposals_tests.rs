//! Deterministic tests for typed, version-checked conversational workflow change proposals (#4444).

use crate::app::{Core, CoreConfig};
use crate::crew::capacity::{OperatingWindowBudget, WindowOverride};
use crate::crew::workflows::change_proposals::{
    ChangeProposalState, ProposalSourceOrigin, WorkflowChangeError, WorkflowChangeFieldDiff,
    WorkflowChangePatch, WorkflowChangePolicy, WorkflowChangeProposal,
    WorkflowChangeProposalRequest, parse_conversational_workflow_request,
};
use crate::error::CoreError;

const NOW_MS: i64 = 1_700_010_000_000;
const EXPIRES_MS: i64 = NOW_MS + 6 * 3_600_000;

fn test_core() -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = true;
    cfg.crew_confine_workers = false;
    (Core::open(cfg).unwrap(), dir)
}

fn seed_budget(core: &Core, project_id: &str) {
    core.crew_configure_window_capacity(
        project_id,
        OperatingWindowBudget {
            window_id: format!("win-{project_id}"),
            window_start_utc_ms: NOW_MS - 60_000,
            window_end_utc_ms: NOW_MS + 86_400_000,
            timezone: "UTC".to_owned(),
            max_concurrent_workers: 1,
            max_active_computers: 1,
            max_input_tokens: 1_000_000,
            max_output_tokens: 250_000,
            max_cost_micros: Some(2_000_000),
        },
    );
}

fn propose_chat(
    core: &Core,
    project_id: &str,
    text: &str,
    affected_runs: Vec<String>,
) -> WorkflowChangeProposal {
    let req = parse_conversational_workflow_request(
        text,
        ProposalSourceOrigin::HumanChat,
        "UTC",
        EXPIRES_MS,
        affected_runs,
    )
    .expect("valid human chat request parses");
    core.create_workflow_change_proposal(project_id, req, NOW_MS)
        .expect("proposal created")
}

#[test]
fn valid_human_chat_proposal_computes_typed_diff_without_mutating_live_settings() {
    let (core, _dir) = test_core();
    let project_id = "proj-chat";
    seed_budget(&core, project_id);

    let proposal = propose_chat(
        &core,
        project_id,
        "Let 3 builders work tonight until 06:00 UTC with $5 cap",
        vec!["run-overnight-1".to_owned(), "run-overnight-2".to_owned()],
    );

    assert_eq!(proposal.project_id, project_id);
    assert_eq!(proposal.base_revision, 1);
    assert_eq!(proposal.timezone, "UTC");
    assert_eq!(proposal.expires_at_utc_ms, EXPIRES_MS);
    assert_eq!(
        proposal.affected_runs,
        vec!["run-overnight-1", "run-overnight-2"]
    );
    assert_eq!(proposal.state, ChangeProposalState::Pending);
    assert!(proposal.diff.contains(&WorkflowChangeFieldDiff {
        field: "max_concurrent_workers".to_owned(),
        current_value: "1".to_owned(),
        proposed_value: "3".to_owned(),
    }));
    assert!(proposal.diff.contains(&WorkflowChangeFieldDiff {
        field: "max_cost_micros".to_owned(),
        current_value: "2000000".to_owned(),
        proposed_value: "5000000".to_owned(),
    }));

    let snap = core.crew_workflow_change_config_snapshot(project_id, NOW_MS);
    assert_eq!(snap.revision, 1);
    assert_eq!(snap.effective_budget.max_concurrent_workers, 1);
    assert_eq!(snap.effective_budget.max_cost_micros, Some(2_000_000));
    assert!(snap.active_override.is_none());
}

#[test]
fn apply_and_undo_update_window_override_and_advance_monotonic_revisions() {
    let (core, _dir) = test_core();
    let project_id = "proj-apply-undo";
    seed_budget(&core, project_id);

    let req = WorkflowChangeProposalRequest {
        source_origin: ProposalSourceOrigin::HumanChat,
        raw_request_text: Some("Run 3 builders and 2 computers with $5 cap".to_owned()),
        patch: WorkflowChangePatch {
            max_concurrent_workers: Some(3),
            max_active_computers: Some(2),
            max_cost_micros: Some(5_000_000),
            permitted_models: Some(vec![
                "gpt-5.4".to_owned(),
                "claude-sonnet-4".to_owned(),
                "gpt-5.4".to_owned(),
            ]),
            scope_summary: Some("Overnight bugfix window until 06:00 UTC".to_owned()),
        },
        timezone: "UTC".to_owned(),
        expires_at_utc_ms: EXPIRES_MS,
        reason: "Overnight bugfix sprint".to_owned(),
        affected_runs: vec!["run-42".to_owned()],
    };

    let proposal = core
        .create_workflow_change_proposal(project_id, req, NOW_MS)
        .unwrap();
    let receipt = core
        .apply_workflow_change_proposal(project_id, &proposal.proposal_id, 1, true, NOW_MS + 1_000)
        .expect("person apply succeeds");
    assert_eq!(receipt.applied_revision, 2);

    let applied = core.crew_workflow_change_config_snapshot(project_id, NOW_MS + 1_000);
    assert_eq!(applied.revision, 2);
    assert_eq!(applied.effective_budget.max_concurrent_workers, 3);
    assert_eq!(applied.effective_budget.max_active_computers, 2);
    assert_eq!(applied.effective_budget.max_cost_micros, Some(5_000_000));
    assert_eq!(applied.permitted_models, vec!["gpt-5.4", "claude-sonnet-4"]);
    assert_eq!(
        applied.scope_summary,
        "Overnight bugfix window until 06:00 UTC"
    );

    // Wrong undo_token fails closed without mutating state.
    assert_eq!(
        core.undo_workflow_change_proposal(
            project_id,
            &proposal.proposal_id,
            2,
            "wrong-token",
            true,
            NOW_MS + 2_000,
        ),
        Err(WorkflowChangeError::InvalidUndoToken {
            proposal_id: proposal.proposal_id.clone(),
        })
    );
    assert_eq!(core.crew_workflow_change_revision(project_id), 2);

    let undone = core
        .undo_workflow_change_proposal(
            project_id,
            &proposal.proposal_id,
            2,
            &receipt.undo_token,
            true,
            NOW_MS + 2_000,
        )
        .expect("person undo succeeds");
    assert_eq!(undone.undo_revision, 3);

    let restored = core.crew_workflow_change_config_snapshot(project_id, NOW_MS + 2_000);
    assert_eq!(restored.revision, 3);
    assert_eq!(restored.effective_budget.max_concurrent_workers, 1);
    assert_eq!(restored.effective_budget.max_active_computers, 1);
    assert_eq!(restored.effective_budget.max_cost_micros, Some(2_000_000));
    assert!(restored.permitted_models.is_empty());
    assert_eq!(restored.scope_summary, "default operating window");
    assert!(restored.active_override.is_none());
}

#[test]
fn partial_patch_respects_lowered_policy_caps_and_never_extends_prior_ttl() {
    let (core, _dir) = test_core();
    let project_id = "proj-partial";
    seed_budget(&core, project_id);

    let short_expiry = NOW_MS + 1_000_000;
    let long_expiry = NOW_MS + 9_000_000;
    core.crew_set_window_capacity_override(
        project_id,
        WindowOverride {
            override_id: "prior-ov".to_owned(),
            expires_at_utc_ms: short_expiry,
            max_concurrent_workers: Some(5),
            max_active_computers: None,
            max_input_tokens: None,
            max_output_tokens: None,
            max_cost_micros: None,
            reason: "prior worker boost".to_owned(),
        },
    );

    // Partial cost-only patch with longer expiry cannot extend the prior 5-worker override TTL.
    let cost_req = WorkflowChangeProposalRequest {
        source_origin: ProposalSourceOrigin::HumanChat,
        raw_request_text: None,
        patch: WorkflowChangePatch {
            max_cost_micros: Some(4_000_000),
            ..Default::default()
        },
        timezone: "UTC".to_owned(),
        expires_at_utc_ms: long_expiry,
        reason: "Raise cost cap".to_owned(),
        affected_runs: vec![],
    };
    let p_ttl = core
        .create_workflow_change_proposal(project_id, cost_req.clone(), NOW_MS)
        .unwrap();
    core.apply_workflow_change_proposal(project_id, &p_ttl.proposal_id, 1, true, NOW_MS + 100)
        .unwrap();
    let active = core
        .crew_workflow_change_config_snapshot(project_id, NOW_MS + 100)
        .active_override
        .unwrap();
    assert_eq!(active.expires_at_utc_ms, short_expiry);
    assert_eq!(active.max_concurrent_workers, Some(5));
    assert_eq!(active.max_cost_micros, Some(4_000_000));

    // Lowering policy_hard_max_workers below carried-over 5 blocks another cost-only patch at apply.
    let p_lowered = core
        .create_workflow_change_proposal(
            project_id,
            WorkflowChangeProposalRequest {
                patch: WorkflowChangePatch {
                    max_cost_micros: Some(4_500_000),
                    ..Default::default()
                },
                ..cost_req
            },
            NOW_MS + 200,
        )
        .unwrap();
    core.crew_set_workflow_change_policy(
        project_id,
        WorkflowChangePolicy {
            policy_hard_max_workers: 3,
            policy_hard_max_computers: 2,
            policy_hard_max_cost_micros: 10_000_000,
        },
    )
    .unwrap();
    assert!(matches!(
        core.apply_workflow_change_proposal(
            project_id,
            &p_lowered.proposal_id,
            2,
            true,
            NOW_MS + 300
        ),
        Err(WorkflowChangeError::UnauthorizedExpansionForbidden { .. })
    ));
}

#[test]
fn external_ledger_change_or_expiry_makes_proposal_stale_and_protects_undo() {
    let (core, _dir) = test_core();
    let project_id = "proj-toctou";
    seed_budget(&core, project_id);

    let p1 = propose_chat(&core, project_id, "Let 3 builders work with $5 cap", vec![]);
    // External ledger mutation between preview and apply invalidates the proposal.
    core.crew_set_window_capacity_override(
        project_id,
        WindowOverride {
            override_id: "external-ov".to_owned(),
            expires_at_utc_ms: EXPIRES_MS,
            max_concurrent_workers: Some(2),
            max_active_computers: None,
            max_input_tokens: None,
            max_output_tokens: None,
            max_cost_micros: None,
            reason: "external override".to_owned(),
        },
    );
    assert_eq!(
        core.apply_workflow_change_proposal(project_id, &p1.proposal_id, 1, true, NOW_MS + 100),
        Err(WorkflowChangeError::StaleProposalRevision {
            expected_revision: 1,
            current_revision: 1,
        })
    );

    // Non-capacity patch undo must not clobber an external WindowOverride.
    let scope_prop = core
        .create_workflow_change_proposal(
            project_id,
            WorkflowChangeProposalRequest {
                source_origin: ProposalSourceOrigin::HumanChat,
                raw_request_text: None,
                patch: WorkflowChangePatch {
                    scope_summary: Some("Docs-only sprint".to_owned()),
                    ..Default::default()
                },
                timezone: "UTC".to_owned(),
                expires_at_utc_ms: EXPIRES_MS,
                reason: "Narrow scope".to_owned(),
                affected_runs: vec![],
            },
            NOW_MS + 200,
        )
        .unwrap();
    let scope_rcpt = core
        .apply_workflow_change_proposal(project_id, &scope_prop.proposal_id, 1, true, NOW_MS + 250)
        .unwrap();
    core.undo_workflow_change_proposal(
        project_id,
        &scope_prop.proposal_id,
        scope_rcpt.applied_revision,
        &scope_rcpt.undo_token,
        true,
        NOW_MS + 300,
    )
    .unwrap();
    assert_eq!(
        core.crew_window_capacity_snapshot(project_id, NOW_MS + 300)
            .active_override
            .unwrap()
            .override_id,
        "external-ov"
    );

    // Capacity patch undo fails closed if an external override replaced ours.
    let cap_prop = propose_chat(&core, project_id, "Let 4 builders work with $6 cap", vec![]);
    let cap_rcpt = core
        .apply_workflow_change_proposal(
            project_id,
            &cap_prop.proposal_id,
            cap_prop.base_revision,
            true,
            NOW_MS + 400,
        )
        .unwrap();
    core.crew_set_window_capacity_override(
        project_id,
        WindowOverride {
            override_id: "manual-override-2".to_owned(),
            expires_at_utc_ms: EXPIRES_MS,
            max_concurrent_workers: Some(1),
            max_active_computers: None,
            max_input_tokens: None,
            max_output_tokens: None,
            max_cost_micros: None,
            reason: "manual throttle".to_owned(),
        },
    );
    assert_eq!(
        core.undo_workflow_change_proposal(
            project_id,
            &cap_prop.proposal_id,
            cap_rcpt.applied_revision,
            &cap_rcpt.undo_token,
            true,
            NOW_MS + 500,
        ),
        Err(WorkflowChangeError::StaleProposalRevision {
            expected_revision: cap_rcpt.applied_revision,
            current_revision: cap_rcpt.applied_revision,
        })
    );
    assert_eq!(
        core.crew_window_capacity_snapshot(project_id, NOW_MS + 500)
            .active_override
            .unwrap()
            .override_id,
        "manual-override-2"
    );
}

#[test]
fn stale_expired_agent_reject_and_error_mapping_fail_closed() {
    let (core, _dir) = test_core();
    seed_budget(&core, "proj-a");
    seed_budget(&core, "proj-b");

    let p1 = propose_chat(&core, "proj-a", "Let 2 builders work with $4 cap", vec![]);
    let p2 = propose_chat(&core, "proj-a", "Let 4 builders work with $8 cap", vec![]);
    let pb = propose_chat(&core, "proj-b", "Let 2 builders work with $3 cap", vec![]);

    // Agent cannot apply, reject, or undo.
    assert_eq!(
        core.apply_workflow_change_proposal("proj-a", &p1.proposal_id, 1, false, NOW_MS),
        Err(WorkflowChangeError::PersonActorRequired)
    );
    assert_eq!(
        core.reject_workflow_change_proposal("proj-a", &p1.proposal_id, false, NOW_MS),
        Err(WorkflowChangeError::PersonActorRequired)
    );

    // Apply p1 (rev 1 -> 2), making p2 stale; proj-b stays isolated at rev 1.
    let r1 = core
        .apply_workflow_change_proposal("proj-a", &p1.proposal_id, 1, true, NOW_MS + 100)
        .unwrap();
    assert_eq!(
        core.apply_workflow_change_proposal("proj-a", &p2.proposal_id, 1, true, NOW_MS + 200),
        Err(WorkflowChangeError::StaleProposalRevision {
            expected_revision: 1,
            current_revision: 2
        })
    );
    assert_eq!(
        core.undo_workflow_change_proposal(
            "proj-a",
            &p1.proposal_id,
            r1.applied_revision,
            &r1.undo_token,
            false,
            NOW_MS + 200
        ),
        Err(WorkflowChangeError::PersonActorRequired)
    );
    assert_eq!(core.crew_workflow_change_revision("proj-b"), 1);

    // Expired proposal fails closed on both apply and reject.
    assert!(matches!(
        core.reject_workflow_change_proposal("proj-b", &pb.proposal_id, true, EXPIRES_MS),
        Err(WorkflowChangeError::ProposalExpired { .. })
    ));
    assert_eq!(
        core.crew_get_workflow_change_proposal("proj-b", &pb.proposal_id)
            .unwrap()
            .state,
        ChangeProposalState::Expired
    );
    assert!(matches!(
        core.apply_workflow_change_proposal("proj-b", &pb.proposal_id, 1, true, EXPIRES_MS),
        Err(WorkflowChangeError::InvalidStateTransition {
            current_state: "expired",
            ..
        })
    ));

    // CoreError conversion preserves HTTP status & machine codes.
    let core_err: CoreError = WorkflowChangeError::StaleProposalRevision {
        expected_revision: 1,
        current_revision: 2,
    }
    .into();
    assert!(matches!(
        core_err,
        CoreError::Refused {
            status: 409,
            code: "stale_proposal_revision",
            ..
        }
    ));
}
