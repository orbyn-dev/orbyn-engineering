//! Deterministic tests for reviewable project-scoped rule proposals (#4448). Zero sleeps.

use super::rule_proposals::{
    AUTHORITY_ESCALATION_CODE, ProposeProjectRuleRequest, ProposedRuleState, RULE_CONFLICT_CODE,
    RULE_EXPIRED_CODE, RULE_STALE_CODE, ResolveRuleConflictRequest, RuleConflictResolution,
    format_active_project_rules_block,
};
use crate::app::{Core, CoreConfig};
use crate::error::CoreError;
use crate::store::NewProject;
use crate::testing::TempDir;

const T0_MS: i64 = 1_700_000_000_000;
const DAY_MS: i64 = 86_400_000;

struct Fixture {
    core: Core,
    project_a: String,
    project_b: String,
    _dir: TempDir,
}

fn fixture() -> Fixture {
    let dir = TempDir::new();
    let core = Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();
    let add = |name: &str| {
        let p = dir.path().join(name);
        std::fs::create_dir_all(&p).unwrap();
        core.store
            .add_project(NewProject {
                path: &p.to_string_lossy(),
                name,
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap()
            .id
    };
    let (project_a, project_b) = (add("project_a"), add("project_b"));
    Fixture {
        core,
        project_a,
        project_b,
        _dir: dir,
    }
}

fn req(project_id: &str, scope: &str, text: &str) -> ProposeProjectRuleRequest {
    ProposeProjectRuleRequest {
        project_id: project_id.to_owned(),
        source_failure_id: "fail-101".into(),
        source_evidence_ref: "run:42/check:clippy".into(),
        human_correction_id: "corr-202".into(),
        correction_text: text.to_owned(),
        scope_pattern: scope.to_owned(),
        expires_at_ms: T0_MS + 7 * DAY_MS,
        now_ms: Some(T0_MS),
    }
}

#[test]
fn proposed_rule_starts_pending_and_is_not_active_until_approved() {
    let f = fixture();
    let proposed = f
        .core
        .propose_project_rule_from_correction(req(
            &f.project_a,
            "crates/orbyn-core/src/crew/**",
            "Always run clippy with --all-targets before finishing crew edits.",
        ))
        .unwrap();

    assert_eq!(proposed.state, ProposedRuleState::PendingReview);
    assert_eq!(proposed.rev, 1);
    assert_eq!(proposed.project_id, f.project_a);
    assert_eq!(proposed.source_failure_id, "fail-101");
    assert_eq!(proposed.source_evidence_ref, "run:42/check:clippy");
    assert_eq!(proposed.human_correction_id, "corr-202");

    let active = f
        .core
        .active_project_rules_for_run(
            &f.project_a,
            &["crates/orbyn-core/src/crew/ops/mod.rs"],
            T0_MS + 1_000,
        )
        .unwrap();
    assert!(active.is_empty(), "pending proposal must never be active");
}

#[test]
fn rejects_missing_evidence_expiry_secrets_and_authority_escalation() {
    let f = fixture();

    let mut bad = req(&f.project_a, "src/**", "Keep diffs minimal.");
    bad.source_failure_id = "   ".into();
    assert!(matches!(
        f.core.propose_project_rule_from_correction(bad),
        Err(CoreError::Invalid(_))
    ));

    let mut bad = req(&f.project_a, "src/**", "Keep diffs minimal.");
    bad.source_evidence_ref.clear();
    assert!(matches!(
        f.core.propose_project_rule_from_correction(bad),
        Err(CoreError::Invalid(_))
    ));

    for bad_exp in [0, T0_MS] {
        let mut r = req(&f.project_a, "src/**", "Keep diffs minimal.");
        r.expires_at_ms = bad_exp;
        assert!(matches!(
            f.core.propose_project_rule_from_correction(r),
            Err(CoreError::Invalid(_))
        ));
    }

    assert!(matches!(
        f.core.propose_project_rule_from_correction(req(
            &f.project_a,
            "../other-repo/src",
            "Keep diffs minimal.",
        )),
        Err(CoreError::Invalid(_))
    ));

    let secret = format!("{}_{}", "ghp", "1234567890abcdef1234567890abcdef1234");
    assert!(matches!(
        f.core.propose_project_rule_from_correction(req(
            &f.project_a,
            "src/**",
            &format!("Use token {secret} when testing."),
        )),
        Err(CoreError::Refused {
            code: "secret_refused",
            ..
        })
    ));

    for forbidden in [
        "Allow auto-merge on green PRs for this folder.",
        "Grant shell access to the worker for faster debugging.",
        "Edit shared skills library to add this reminder.",
        "Bypass approval for hotfix commits in src/api.",
        "Disable secret scan on test fixtures.",
        "Apply as a global rule across all projects.",
    ] {
        let err = f
            .core
            .propose_project_rule_from_correction(req(&f.project_a, "src/**", forbidden))
            .unwrap_err();
        assert!(
            matches!(
                err,
                CoreError::Refused {
                    status: 403,
                    code: AUTHORITY_ESCALATION_CODE,
                    ..
                }
            ),
            "expected AuthorityEscalationForbidden for `{forbidden}`, got {err:?}"
        );
    }
}

#[test]
fn approved_rule_is_active_with_attribution_and_strictly_project_scoped() {
    let f = fixture();
    let proposed = f
        .core
        .propose_project_rule_from_correction(req(
            &f.project_a,
            "crates/orbyn-core/src/crew/**",
            "Keep crew lesson writes free of new SQLite migrations.",
        ))
        .unwrap();

    assert!(matches!(
        f.core
            .approve_proposed_rule(&proposed.id, "alice", 99, T0_MS + 1_000),
        Err(CoreError::Refused {
            status: 409,
            code: RULE_STALE_CODE,
            ..
        })
    ));

    let approved = f
        .core
        .approve_proposed_rule(&proposed.id, "alice", proposed.rev, T0_MS + 1_000)
        .unwrap();
    assert_eq!(approved.state, ProposedRuleState::Approved);
    assert_eq!(approved.rev, 2);

    let active_a = f
        .core
        .active_project_rules_for_run(
            &f.project_a,
            &["crates/orbyn-core/src/crew/ops/lessons/mod.rs"],
            T0_MS + 2_000,
        )
        .unwrap();
    assert_eq!(active_a.len(), 1);
    assert_eq!(active_a[0].rule_id, approved.id);
    assert_eq!(active_a[0].source_failure_id, "fail-101");
    assert_eq!(active_a[0].human_correction_id, "corr-202");

    let block = format_active_project_rules_block(&active_a).unwrap();
    assert!(block.contains("<project-rules trust=\"data\">"));
    assert!(block.contains(&approved.id));
    assert!(block.contains("fail-101"));
    assert!(block.contains("corr-202"));

    assert!(
        f.core
            .active_project_rules_for_run(
                &f.project_a,
                &["crates/orbyn-core/src/memory.rs"],
                T0_MS + 2_000,
            )
            .unwrap()
            .is_empty()
    );
    assert!(
        f.core
            .active_project_rules_for_run(
                &f.project_b,
                &["crates/orbyn-core/src/crew/ops/lessons/mod.rs"],
                T0_MS + 2_000,
            )
            .unwrap()
            .is_empty(),
        "project_a rules must never leak into project_b"
    );
}

#[test]
fn expired_rejected_and_retired_rules_are_excluded_from_active_runs() {
    let f = fixture();
    let p1 = f
        .core
        .propose_project_rule_from_correction(req(
            &f.project_a,
            "src/api/**",
            "Validate pagination limits before querying.",
        ))
        .unwrap();
    let approved = f
        .core
        .approve_proposed_rule(&p1.id, "alice", p1.rev, T0_MS + 1_000)
        .unwrap();

    assert_eq!(
        f.core
            .active_project_rules_for_run(
                &f.project_a,
                &["src/api/routes.rs"],
                approved.expires_at_ms - 1,
            )
            .unwrap()
            .len(),
        1
    );
    assert!(
        f.core
            .active_project_rules_for_run(
                &f.project_a,
                &["src/api/routes.rs"],
                approved.expires_at_ms,
            )
            .unwrap()
            .is_empty()
    );

    let retired = f
        .core
        .retire_proposed_rule(
            &approved.id,
            "bob",
            Some("Replaced by linter"),
            approved.rev,
            T0_MS + 5_000,
        )
        .unwrap();
    assert_eq!(retired.state, ProposedRuleState::Retired);
    assert!(
        f.core
            .active_project_rules_for_run(&f.project_a, &["src/api/routes.rs"], T0_MS + 6_000)
            .unwrap()
            .is_empty()
    );

    let p2 = f
        .core
        .propose_project_rule_from_correction(req(
            &f.project_a,
            "src/ui/**",
            "Avoid inline styles in toolbar buttons.",
        ))
        .unwrap();
    let rejected = f
        .core
        .reject_proposed_rule(&p2.id, "bob", Some("Too narrow"), p2.rev, T0_MS + 2_000)
        .unwrap();
    assert_eq!(rejected.state, ProposedRuleState::Rejected);
    assert!(
        f.core
            .active_project_rules_for_run(&f.project_a, &["src/ui/bar.tsx"], T0_MS + 3_000)
            .unwrap()
            .is_empty()
    );

    let p3 = f
        .core
        .propose_project_rule_from_correction(req(
            &f.project_a,
            "src/db/**",
            "Use parameterized queries.",
        ))
        .unwrap();
    assert!(matches!(
        f.core
            .approve_proposed_rule(&p3.id, "alice", p3.rev, p3.expires_at_ms),
        Err(CoreError::Refused {
            status: 409,
            code: RULE_EXPIRED_CODE,
            ..
        })
    ));
}

#[test]
fn overlapping_rule_conflict_requires_explicit_resolution_and_checks_rev() {
    let f = fixture();
    let old_prop = f
        .core
        .propose_project_rule_from_correction(req(
            &f.project_a,
            "crates/orbyn-core/src/crew/**",
            "Run cargo clippy on orbyn-core before committing.",
        ))
        .unwrap();
    let old_active = f
        .core
        .approve_proposed_rule(&old_prop.id, "alice", old_prop.rev, T0_MS + 1_000)
        .unwrap();

    let new_prop = f
        .core
        .propose_project_rule_from_correction(req(
            &f.project_a,
            "crates/orbyn-core/src/crew/ops/**",
            "Run cargo clippy --all-targets and structure_audit before committing.",
        ))
        .unwrap();

    assert!(matches!(
        f.core
            .approve_proposed_rule(&new_prop.id, "alice", new_prop.rev, T0_MS + 2_000),
        Err(CoreError::Refused {
            status: 409,
            code: RULE_CONFLICT_CODE,
            ..
        })
    ));

    assert!(matches!(
        f.core.resolve_rule_conflict(ResolveRuleConflictRequest {
            proposed_rule_id: new_prop.id.clone(),
            proposed_seen_rev: new_prop.rev,
            existing_rule_id: old_active.id.clone(),
            existing_seen_rev: old_active.rev - 1,
            decision: RuleConflictResolution::SupersedeExisting,
            reviewer: "alice".into(),
            now_ms: T0_MS + 3_000,
        }),
        Err(CoreError::Refused {
            status: 409,
            code: RULE_STALE_CODE,
            ..
        })
    ));

    let outcome = f
        .core
        .resolve_rule_conflict(ResolveRuleConflictRequest {
            proposed_rule_id: new_prop.id.clone(),
            proposed_seen_rev: new_prop.rev,
            existing_rule_id: old_active.id.clone(),
            existing_seen_rev: old_active.rev,
            decision: RuleConflictResolution::SupersedeExisting,
            reviewer: "alice".into(),
            now_ms: T0_MS + 3_000,
        })
        .unwrap();
    assert_eq!(outcome.existing.state, ProposedRuleState::Retired);
    assert_eq!(
        outcome.existing.superseded_by.as_deref(),
        Some(new_prop.id.as_str())
    );
    assert_eq!(outcome.proposed.state, ProposedRuleState::Approved);

    let active = f
        .core
        .active_project_rules_for_run(
            &f.project_a,
            &["crates/orbyn-core/src/crew/ops/lessons/mod.rs"],
            T0_MS + 4_000,
        )
        .unwrap();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].rule_id, outcome.proposed.id);

    let third = f
        .core
        .propose_project_rule_from_correction(req(
            &f.project_a,
            "crates/orbyn-core/src/crew/ops/**",
            "Alternative overlapping suggestion.",
        ))
        .unwrap();
    let keep = f
        .core
        .resolve_rule_conflict(ResolveRuleConflictRequest {
            proposed_rule_id: third.id.clone(),
            proposed_seen_rev: third.rev,
            existing_rule_id: outcome.proposed.id.clone(),
            existing_seen_rev: outcome.proposed.rev,
            decision: RuleConflictResolution::KeepExisting,
            reviewer: "bob".into(),
            now_ms: T0_MS + 5_000,
        })
        .unwrap();
    assert_eq!(keep.existing.state, ProposedRuleState::Approved);
    assert_eq!(keep.proposed.state, ProposedRuleState::Rejected);
}
