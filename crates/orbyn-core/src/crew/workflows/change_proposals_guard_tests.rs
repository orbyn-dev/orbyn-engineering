//! Guard, parser, and schema-hardening tests for conversational workflow change proposals (#4444).

use crate::app::{Core, CoreConfig};
use crate::crew::capacity::OperatingWindowBudget;
use crate::crew::workflows::change_proposals::{
    ProposalSourceOrigin, WorkflowChangeError, WorkflowChangePatch, WorkflowChangePolicy,
    WorkflowChangeProposalRequest, parse_conversational_workflow_request,
};

const NOW_MS: i64 = 1_700_010_000_000;
const EXPIRES_MS: i64 = NOW_MS + 6 * 3_600_000;

fn test_core(crew_preview: bool) -> (Core, crate::testing::TempDir) {
    let dir = crate::testing::TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_preview = crew_preview;
    cfg.crew_confine_workers = false;
    (Core::open(cfg).unwrap(), dir)
}

#[test]
fn parser_extracts_target_values_supports_commas_and_rejects_malformed_caps() {
    let from_to = parse_conversational_workflow_request(
        "Scale from 1 worker to 3 workers and change cap from $5 to $2",
        ProposalSourceOrigin::HumanChat,
        "UTC",
        EXPIRES_MS,
        vec![],
    )
    .expect("from X to Y parses target values");
    assert_eq!(from_to.patch.max_concurrent_workers, Some(3));
    assert_eq!(from_to.patch.max_cost_micros, Some(2_000_000));

    let comma = parse_conversational_workflow_request(
        "Run 2 builders with ($1,000) cap",
        ProposalSourceOrigin::HumanChat,
        "UTC",
        EXPIRES_MS,
        vec![],
    )
    .expect("comma dollar cap parses");
    assert_eq!(comma.patch.max_concurrent_workers, Some(2));
    assert_eq!(comma.patch.max_cost_micros, Some(1_000_000_000));

    // Malformed, negative, or capless conversational requests fail closed.
    for bad in [
        "Run -3 workers tonight",
        "Set -$5 cap for 2 workers",
        "Set $5.00/10 cap for 2 workers",
        "Set $abc cap for 2 workers",
        "Run 3.5 workers tonight",
        "Please make tonight go faster",
    ] {
        assert!(
            matches!(
                parse_conversational_workflow_request(
                    bad,
                    ProposalSourceOrigin::HumanChat,
                    "UTC",
                    EXPIRES_MS,
                    vec![],
                ),
                Err(WorkflowChangeError::InvalidProposal { .. })
            ),
            "expected InvalidProposal for: {bad}"
        );
    }
}

#[test]
fn rejects_untrusted_origins_invisible_unicode_expansions_and_secrets() {
    let (core, _dir) = test_core(true);
    let project_id = "proj-guard";
    core.crew_configure_window_capacity(project_id, OperatingWindowBudget::default());
    core.crew_set_workflow_change_policy(
        project_id,
        WorkflowChangePolicy {
            policy_hard_max_workers: 4,
            policy_hard_max_computers: 2,
            policy_hard_max_cost_micros: 10_000_000,
        },
    )
    .unwrap();

    for origin in [
        ProposalSourceOrigin::IssueContent,
        ProposalSourceOrigin::UntrustedExternal,
    ] {
        assert_eq!(
            parse_conversational_workflow_request(
                "Let 3 builders work with $5 cap",
                origin,
                "UTC",
                EXPIRES_MS,
                vec![],
            ),
            Err(WorkflowChangeError::UntrustedSourceForbidden {
                source_origin: origin,
            })
        );
    }

    // Invisible Unicode characters cannot smuggle banned phrases.
    for invisible_smuggle in [
        "Let 2 builders work and b\u{200b}ypass review",
        "Let 2 builders work with su\u{200b}do",
        "Let 2 builders work and dis\u{200b}able N3",
    ] {
        assert!(
            matches!(
                parse_conversational_workflow_request(
                    invisible_smuggle,
                    ProposalSourceOrigin::HumanChat,
                    "UTC",
                    EXPIRES_MS,
                    vec![],
                ),
                Err(WorkflowChangeError::InvalidProposal { .. })
            ),
            "expected invisible char rejection for: {invisible_smuggle:?}"
        );
    }

    // Spaced N3, plurals, inflections, and verification/tool bypass phrases are all rejected.
    for forbidden in [
        "Let 3 builders work and bypass independent review",
        "Let 2 builders work and bypass approvals",
        "Let 2 builders work while bypassing review",
        "Let 2 builders work and disable guards",
        "Let 2 builders work and disable N 3",
        "Let 2 builders work and bypass n 2",
        "Let 2 builders work and skip verification",
        "Let 2 builders work and bypass ci",
        "Let 2 builders work and grant tool authority",
        "Let 2 builders work and allow bash",
        "Let 2 builders work and enable auto-merge",
        "Grant personal desktop access to 2 builders",
    ] {
        assert!(
            matches!(
                parse_conversational_workflow_request(
                    forbidden,
                    ProposalSourceOrigin::HumanChat,
                    "UTC",
                    EXPIRES_MS,
                    vec![],
                ),
                Err(WorkflowChangeError::UnauthorizedExpansionForbidden { .. })
            ),
            "expected UnauthorizedExpansionForbidden for: {forbidden}"
        );
    }

    // Secret detection fails closed.
    let secret_text = format!(
        "Let 2 builders work using token ghp_{}",
        "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8"
    );
    assert_eq!(
        parse_conversational_workflow_request(
            &secret_text,
            ProposalSourceOrigin::HumanChat,
            "UTC",
            EXPIRES_MS,
            vec![],
        ),
        Err(WorkflowChangeError::SecretDetected)
    );
}

#[test]
fn enforces_preview_flag_zero_policy_caps_empty_models_and_deny_unknown_fields() {
    let (core_off, _dir_off) = test_core(false);
    let req = parse_conversational_workflow_request(
        "Let 2 builders work with $3 cap",
        ProposalSourceOrigin::HumanChat,
        "UTC",
        EXPIRES_MS,
        vec![],
    )
    .unwrap();
    assert_eq!(
        core_off.create_workflow_change_proposal("proj-off", req, NOW_MS),
        Err(WorkflowChangeError::PreviewDisabled)
    );

    let (core, _dir) = test_core(true);
    assert!(matches!(
        core.crew_set_workflow_change_policy(
            "proj-a",
            WorkflowChangePolicy {
                policy_hard_max_workers: 0,
                policy_hard_max_computers: 2,
                policy_hard_max_cost_micros: 1_000_000,
            }
        ),
        Err(WorkflowChangeError::InvalidProposal { .. })
    ));

    let empty_models = WorkflowChangeProposalRequest {
        source_origin: ProposalSourceOrigin::HumanChat,
        raw_request_text: None,
        patch: WorkflowChangePatch {
            permitted_models: Some(vec![]),
            ..Default::default()
        },
        timezone: "UTC".to_owned(),
        expires_at_utc_ms: EXPIRES_MS,
        reason: "Clear models".to_owned(),
        affected_runs: vec![],
    };
    assert!(matches!(
        core.create_workflow_change_proposal("proj-a", empty_models, NOW_MS),
        Err(WorkflowChangeError::InvalidProposal { .. })
    ));

    // Unknown JSON fields on DTOs are rejected by #[serde(deny_unknown_fields)].
    let unknown_patch: Result<WorkflowChangePatch, _> =
        serde_json::from_str(r#"{"max_concurrent_workers": 2, "auto_merge": true}"#);
    assert!(unknown_patch.is_err());
}
