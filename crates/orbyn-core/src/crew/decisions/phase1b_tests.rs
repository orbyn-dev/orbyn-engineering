use std::collections::HashSet;
use std::sync::Arc;

use orbyn_contracts::{
    AttachDecisionEvidenceRequest, CrewDecisionScopeInput, DecisionEvidenceCheckKind,
    DecisionEvidenceResult, DecisionLifecycleState, DecisionScopeKind, DecisionSourceKind,
    FuturesFixture, FuturesOperation, RecordDecisionRequest, SkillReadState, SkillSatisfiedState,
    WorkspaceSetup,
};

use super::DecisionResolutionInput;
use crate::app::{Core, CoreConfig};
use crate::crew::fixtures;
use crate::error::CoreError;
use crate::testing::{TempDir, library};
use crate::util::sha256_hex;

pub(super) fn res_input<'a>(
    project_id: &'a str,
    task_text: &'a str,
    owned_paths: &'a [String],
    current_revision: Option<&'a str>,
) -> DecisionResolutionInput<'a> {
    DecisionResolutionInput {
        project_id,
        task_text,
        owned_paths,
        impacted_symbols: &[],
        current_revision,
    }
}

fn open_core(dir: &std::path::Path) -> Arc<Core> {
    let mut config = CoreConfig::new(dir.to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    core.mcp.bind_host(&core);
    core
}

#[tokio::test]
async fn native_skill_read_records_verified_fs_and_projects_satisfied_state_in_dna() {
    let dir = TempDir::new();
    let lib_root = library(&dir.path().join("library"));
    let core = open_core(dir.path());
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(lib_root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();

    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "NativeSkill", false);
    core.store.trust_project(&project.id, "test").unwrap();
    let thread = fixtures::thread(
        &core,
        fixtures::ThreadSeed::new(&project.id, "NativeRun", "claude", &project.path),
    );
    let run = fixtures::admit_run(&core, &thread.id, "Inspect native skill", "person");

    let skill_dir = dir.path().join(".claude/skills/how");
    std::fs::create_dir_all(&skill_dir).unwrap();
    let skill_file = skill_dir.join("SKILL.md");
    let body = "---\nname: how\ndescription: \"Trace\"\n---\n# how\n";
    std::fs::write(&skill_file, body).unwrap();

    // Non-skill file is ignored.
    let regular = dir.path().join("README.md");
    std::fs::write(&regular, "hello").unwrap();
    assert!(
        !core
            .note_native_skill_read(&run.id, &project.id, &regular)
            .unwrap()
    );

    // Native SKILL.md read records verified_fs with SHA-256 and Unknown satisfied_state.
    assert!(
        core.note_native_skill_read(&run.id, &project.id, &skill_file)
            .unwrap()
    );
    let reads = core.run_skill_reads(&run.id).unwrap();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].skill_name, "how");
    assert_eq!(reads[0].skill_revision, sha256_hex(body.as_bytes()));
    assert_eq!(reads[0].observed_read_state, SkillReadState::VerifiedFs);
    assert_eq!(reads[0].satisfied_state, SkillSatisfiedState::Unknown);

    // DNA projects verified_fs + unknown before verdict.
    let dna_before = crate::crew::futures::dna_resolve_for_test(
        &core,
        &project.id,
        &FuturesOperation::Paradox {
            fixture: FuturesFixture::Theme,
        },
        Some(&thread.id),
    );
    let how_before = dna_before["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "how")
        .unwrap();
    assert_eq!(how_before["read"], "verified_fs");
    assert_eq!(how_before["satisfiedState"], "unknown");

    // Verification gate transitions Unknown -> Verified.
    core.record_skill_obligation_verdict(
        &run.id,
        &project.id,
        "how",
        SkillSatisfiedState::Verified,
    )
    .unwrap();
    let dna_after = crate::crew::futures::dna_resolve_for_test(
        &core,
        &project.id,
        &FuturesOperation::Paradox {
            fixture: FuturesFixture::Theme,
        },
        Some(&thread.id),
    );
    let how_after = dna_after["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "how")
        .unwrap();
    assert_eq!(how_after["read"], "verified_fs");
    assert_eq!(how_after["satisfiedState"], "verified");

    // Failed and Waived transitions work as well.
    core.record_skill_obligation_verdict(&run.id, &project.id, "how", SkillSatisfiedState::Failed)
        .unwrap();
    assert_eq!(
        core.run_skill_reads(&run.id).unwrap()[0].satisfied_state,
        SkillSatisfiedState::Failed
    );
    core.record_skill_obligation_verdict(&run.id, &project.id, "how", SkillSatisfiedState::Waived)
        .unwrap();
    assert_eq!(
        core.run_skill_reads(&run.id).unwrap()[0].satisfied_state,
        SkillSatisfiedState::Waived
    );
}

#[test]
fn sem_symbol_scope_matches_impacted_symbols_and_verify_evidence_transitions_lifecycle() {
    let dir = TempDir::new();
    let core = open_core(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "SemDec", false);
    core.store.trust_project(&project.id, "test").unwrap();

    let dec = core
        .crew_record_decision(
            &project.id,
            RecordDecisionRequest {
                domain: "auth".into(),
                setting_key: None,
                title: "Session token verification".into(),
                rule_summary: "Always fail closed on expired session tokens".into(),
                choice_kind: "fail_closed".into(),
                rationale: Some("Security invariant".into()),
                assumptions: None,
                invalidation_conditions: None,
                source_kind: Some(DecisionSourceKind::PersonDirect),
                source_ref_id: None,
                origin_revision: Some("rev-001".into()),
                scopes: Some(vec![
                    CrewDecisionScopeInput {
                        scope_kind: DecisionScopeKind::SemSymbol,
                        scope_value: "verify_session_token".into(),
                    },
                    CrewDecisionScopeInput {
                        scope_kind: DecisionScopeKind::RepoPath,
                        scope_value: "src/auth/session.rs".into(),
                    },
                ]),
            },
        )
        .unwrap();
    let version_id = dec.current_version_id.clone().unwrap();

    // 1. SemSymbol scope matches via `sem_impact` impacted_symbols (qualified name suffix).
    let mut seen = HashSet::new();
    let res = core
        .resolve_decisions_for_task(
            &DecisionResolutionInput {
                project_id: &project.id,
                task_text: "Refactor handler",
                owned_paths: &[],
                impacted_symbols: &["auth::session::verify_session_token".into()],
                current_revision: Some("rev-002"),
            },
            &mut seen,
        )
        .unwrap();
    assert_eq!(res.matches.len(), 1);
    assert_eq!(res.matches[0].matched_by, "sem_symbol:verify_session_token");

    // 2. Fallback to repo_path when `sem` is unavailable (`impacted_symbols` empty).
    let mut seen_fallback = HashSet::new();
    let fallback = core
        .resolve_decisions_for_task(
            &DecisionResolutionInput {
                project_id: &project.id,
                task_text: "Refactor handler",
                owned_paths: &["src/auth/session.rs".into()],
                impacted_symbols: &[],
                current_revision: Some("rev-002"),
            },
            &mut seen_fallback,
        )
        .unwrap();
    assert_eq!(fallback.matches.len(), 1);
    assert_eq!(
        fallback.matches[0].matched_by,
        "repo_path:src/auth/session.rs"
    );

    // 3. Challenge the decision (Unknown evidence), then verify pass transitions Challenged -> Revalidated.
    core.crew_attach_decision_evidence(
        &project.id,
        &dec.id,
        AttachDecisionEvidenceRequest {
            version_id: Some(version_id.clone()),
            check_id: "initial_check".into(),
            check_kind: DecisionEvidenceCheckKind::ProjectTest,
            tested_revision: "rev-002".into(),
            config_digest: "cfg-1".into(),
            result: DecisionEvidenceResult::Unknown,
            evidence_uri: None,
        },
    )
    .unwrap();
    let challenged = &core.crew_decisions_project(&project.id).unwrap().decisions[0];
    assert_eq!(
        challenged.current_version.as_ref().unwrap().lifecycle_state,
        DecisionLifecycleState::Challenged
    );

    let count_pass = core
        .record_verification_decision_evidence(
            &project.id,
            std::slice::from_ref(&version_id),
            "crew_verify",
            DecisionEvidenceCheckKind::ProjectTest,
            "deadbeef01",
            true,
            Some("crew://task/t1/gate/g1"),
        )
        .unwrap();
    assert_eq!(count_pass, 1);
    let revalidated = &core.crew_decisions_project(&project.id).unwrap().decisions[0];
    let ver = revalidated.current_version.as_ref().unwrap();
    assert_eq!(ver.lifecycle_state, DecisionLifecycleState::Revalidated);
    assert_eq!(ver.evidence[0].tested_revision, "deadbeef01");
    assert_eq!(ver.evidence[0].result, DecisionEvidenceResult::Pass);

    // 4. Failing check transitions to Contradicted on exact tested commit SHA.
    let count_fail = core
        .record_verification_decision_evidence(
            &project.id,
            std::slice::from_ref(&version_id),
            "chk-auth-test",
            DecisionEvidenceCheckKind::ProjectTest,
            "deadbeef02",
            false,
            Some("crew://task/t2/gate/g2"),
        )
        .unwrap();
    assert_eq!(count_fail, 1);
    let contradicted = &core.crew_decisions_project(&project.id).unwrap().decisions[0];
    let ver2 = contradicted.current_version.as_ref().unwrap();
    assert_eq!(ver2.lifecycle_state, DecisionLifecycleState::Contradicted);
    assert_eq!(ver2.evidence[0].tested_revision, "deadbeef02");
    assert_eq!(ver2.evidence[0].result, DecisionEvidenceResult::Fail);
}

#[test]
fn note_native_skill_read_rejects_untrusted_symlinks_traversal_and_out_of_root() {
    let dir = TempDir::new();
    let outside = TempDir::new();
    let core = open_core(dir.path());

    let proj_dir = dir.path().join("proj");
    std::fs::create_dir_all(&proj_dir).unwrap();
    let untrusted_dir = dir.path().join("untrusted");
    std::fs::create_dir_all(&untrusted_dir).unwrap();

    let project = fixtures::project(&core, &proj_dir.to_string_lossy(), "Trusted", false);
    core.store.trust_project(&project.id, "test").unwrap();
    let untrusted = fixtures::project(&core, &untrusted_dir.to_string_lossy(), "Untrusted", false);

    let thread = fixtures::thread(
        &core,
        fixtures::ThreadSeed::new(&project.id, "Containment", "claude", &project.path),
    );
    let run = fixtures::admit_run(&core, &thread.id, "Check containment", "person");

    // 1. Untrusted project fails closed on both note_native_skill_read and verdict writes.
    let untrusted_skill = untrusted_dir.join(".claude/skills/how/SKILL.md");
    std::fs::create_dir_all(untrusted_skill.parent().unwrap()).unwrap();
    std::fs::write(&untrusted_skill, "---\nname: how\n---\n").unwrap();
    assert!(matches!(
        core.note_native_skill_read(&run.id, &untrusted.id, &untrusted_skill),
        Err(CoreError::FolderUntrusted)
    ));
    assert!(matches!(
        core.record_skill_obligation_verdict(
            &run.id,
            &untrusted.id,
            "how",
            SkillSatisfiedState::Verified,
        ),
        Err(CoreError::FolderUntrusted)
    ));

    // 2. Out-of-root path is rejected even for a trusted project.
    let outside_skill = outside.path().join(".claude/skills/how/SKILL.md");
    std::fs::create_dir_all(outside_skill.parent().unwrap()).unwrap();
    std::fs::write(&outside_skill, "---\nname: how\n---\n").unwrap();
    assert!(
        !core
            .note_native_skill_read(&run.id, &project.id, &outside_skill)
            .unwrap()
    );

    // 3. Parent-dir traversal segment `..` is rejected.
    let traversal = proj_dir
        .join(".claude/skills/how")
        .join("..")
        .join("how/SKILL.md");
    assert!(
        !core
            .note_native_skill_read(&run.id, &project.id, &traversal)
            .unwrap()
    );

    // 4. Symlink on SKILL.md or skill directory is rejected.
    #[cfg(unix)]
    {
        let sym_file_dir = proj_dir.join(".claude/skills/sym-file");
        std::fs::create_dir_all(&sym_file_dir).unwrap();
        let sym_file = sym_file_dir.join("SKILL.md");
        std::os::unix::fs::symlink(&outside_skill, &sym_file).unwrap();
        assert!(
            !core
                .note_native_skill_read(&run.id, &project.id, &sym_file)
                .unwrap()
        );

        let sym_dir_parent = proj_dir.join(".claude/skills");
        let sym_dir = sym_dir_parent.join("sym-dir");
        std::os::unix::fs::symlink(outside_skill.parent().unwrap(), &sym_dir).unwrap();
        assert!(
            !core
                .note_native_skill_read(&run.id, &project.id, &sym_dir.join("SKILL.md"))
                .unwrap()
        );
    }

    // 5. Verdict write records an append-only audit row before mutating.
    core.record_skill_obligation_verdict(
        &run.id,
        &project.id,
        "how",
        SkillSatisfiedState::Verified,
    )
    .unwrap();
    let audit_count: i64 = core
        .store
        .reader()
        .query_row(
            "SELECT count(*) FROM audit_events WHERE action = 'crew.decisions.skill_verdict' AND target = ?1",
            [&project.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 1);
}
