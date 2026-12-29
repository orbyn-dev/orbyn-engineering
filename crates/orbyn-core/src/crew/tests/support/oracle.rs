//! Independent oracle end-to-end core + merge-gate tests (#2745).

use std::sync::Arc;

use orbyn_contracts as wire;

use crate::crew::oracle::{GateHook, Language, NOT_INSTALLED_MESSAGE, ScriptedGate};
use crate::crew::tests::forge::merge_queue::{merging, passed};
use crate::crew::tests::review::support::commit_all;
use crate::crew::tests::support::harness::{Turn, brief, key, report, world, world_with};
use crate::crew::{MergeOutcome, Mode, ModeScope};
use crate::error::CoreError;
use crate::testing::run_git;

const NOW: i64 = 1_800_000_000;

fn project_id(w: &crate::crew::tests::support::harness::World) -> String {
    w.core.store.thread(&w.lead).unwrap().project_id
}

fn commit_file(repo: &std::path::Path, path: &str, msg: &str) {
    run_git(repo, &["add", path]);
    run_git(
        repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-q",
            "-m",
            msg,
        ],
    );
}

#[tokio::test]
async fn oracle_defaults_to_off_and_reports_neutral_not_installed_when_missing() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project_id(&w);
    std::fs::write(w.repo.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();

    let state = w.core.crew_oracle_state(&project).await.unwrap();
    assert!(!state.enabled);
    assert!(!state.gate_enabled);
    assert_eq!(state.status_label, "Off");
    assert!(!state.settings_saved);

    // Override probe to report tool missing -> neutral "Oracle tool not installed".
    w.core.crew_oracle_use(Some(Arc::new(GateHook {
        language: Language::Rust,
        gate: ScriptedGate::surviving(3),
        installed_version: None,
    })));
    let saved = w
        .core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project: project.clone(),
            enabled: true,
            runner_kind: wire::OracleRunnerKind::MutationRunner,
            engine_id: None,
            tool_command: None,
            gate_enabled: true,
            rounds: Some(2),
        })
        .await
        .unwrap();
    assert!(saved.enabled);
    assert!(saved.gate_enabled);
    assert_eq!(saved.status_label, NOT_INSTALLED_MESSAGE);
    assert!(saved.setup_hint.is_some());
    assert!(
        saved
            .tools
            .iter()
            .any(|t| t.message == NOT_INSTALLED_MESSAGE
                && t.status == wire::OracleToolAvailability::NotInstalled)
    );
}

#[tokio::test]
async fn oracle_settings_refuses_bad_commands_and_excess_rounds() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let project = project_id(&w);

    let err = w
        .core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project: project.clone(),
            enabled: true,
            runner_kind: wire::OracleRunnerKind::MutationRunner,
            engine_id: None,
            tool_command: Some("cargo test; rm -rf /".into()),
            gate_enabled: false,
            rounds: Some(2),
        })
        .await
        .unwrap_err();
    assert!(
        err.public_message()
            .contains("unsupported shell characters")
    );

    let err = w
        .core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project,
            enabled: true,
            runner_kind: wire::OracleRunnerKind::SecondEngine,
            engine_id: Some("codex".into()),
            tool_command: None,
            gate_enabled: true,
            rounds: Some(9),
        })
        .await
        .unwrap_err();
    assert!(err.public_message().contains("rounds"));
}

#[tokio::test]
async fn oracle_blocks_merge_only_on_full_or_on_with_gating_enabled() {
    let m = merging(Mode::Full, |_| {
        vec![("src/feature.rs", "pub fn ok() -> bool { true }\n")]
    })
    .await;
    std::fs::write(m.w.repo.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    commit_file(&m.w.repo, "Cargo.toml", "add Cargo.toml");
    let project = project_id(&m.w);

    // 1. Failing oracle (all mutants survived) with gating enabled on Full -> blocks merge!
    m.w.core.crew_oracle_use(Some(Arc::new(GateHook {
        language: Language::Rust,
        gate: ScriptedGate::surviving(4),
        installed_version: Some("25.0.0".into()),
    })));
    m.w.core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project: project.clone(),
            enabled: true,
            runner_kind: wire::OracleRunnerKind::MutationRunner,
            engine_id: None,
            tool_command: None,
            gate_enabled: true,
            rounds: Some(2),
        })
        .await
        .unwrap();

    let id = passed(&m.w, &["src/feature.rs"], "Add feature.").await;
    // Wait for `settle.rs`'s automatic post-pass oracle run instead of triggering a second run.
    m.w.until("automatic oracle run recorded", |w| {
        !w.core
            .store
            .crew_oracle_runs_for_task(&id)
            .unwrap()
            .is_empty()
    })
    .await;
    let run =
        m.w.core
            .crew_oracle_task_report(&id)
            .unwrap()
            .latest
            .unwrap();
    assert_eq!(run.status, wire::OracleRunStatus::Failed);
    assert_eq!(run.survived, 4);
    assert!(run.blocks_merge);

    let before = m.tip().await;
    m.w.core
        .crew_queue_merge(&id, &m.target, NOW)
        .await
        .unwrap();
    let outcomes = m.process(NOW + 1).await;
    assert!(
        matches!(&outcomes[..], [MergeOutcome::Blocked { why, .. }] if why.contains("independent oracle")),
        "expected oracle block on Full, got {outcomes:?}"
    );
    assert_eq!(m.tip().await, before);

    // 2. Same failing oracle on On with gating enabled -> also blocks merge!
    m.w.core
        .set_crew_autopilot_mode(&ModeScope::Default, Mode::On)
        .unwrap();
    let outcomes_on = m.process(NOW + 2).await;
    assert!(
        matches!(&outcomes_on[..], [MergeOutcome::Blocked { why, .. }] if why.contains("independent oracle")),
        "expected oracle block on On, got {outcomes_on:?}"
    );

    // 3. Report includes the failing run and survivors.
    let report = m.w.core.crew_oracle_report(&project, Some(60)).unwrap();
    assert_eq!(report.total_runs, 1);
    assert_eq!(report.failed, 1);
    assert_eq!(report.recent[0].survivors.len(), 4);

    // 4. Turning gate_enabled off (report-only) allows merge even with failed oracle!
    m.w.core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project: project.clone(),
            enabled: true,
            runner_kind: wire::OracleRunnerKind::MutationRunner,
            engine_id: None,
            tool_command: None,
            gate_enabled: false,
            rounds: Some(2),
        })
        .await
        .unwrap();
    let outcomes_unblocked = m.process(NOW + 3).await;
    assert!(
        matches!(&outcomes_unblocked[..], [MergeOutcome::Merged { .. }]),
        "report-only oracle must not block merge: {outcomes_unblocked:?}"
    );
}

#[tokio::test]
async fn oracle_passing_with_zero_survivors_unblocks_merge_on_full() {
    let m = merging(Mode::Full, |_| {
        vec![("src/feature.rs", "pub fn ok() -> bool { true }\n")]
    })
    .await;
    std::fs::write(m.w.repo.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    commit_file(&m.w.repo, "Cargo.toml", "add Cargo.toml");
    let project = project_id(&m.w);

    let id = passed(&m.w, &["src/feature.rs"], "Add feature.").await;
    m.w.core.crew_oracle_use(Some(Arc::new(GateHook {
        language: Language::Rust,
        gate: ScriptedGate::killing(2, vec![vec!["chk-ok"], vec!["chk-ok"]]),
        installed_version: Some("25.0.0".into()),
    })));
    m.w.core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project,
            enabled: true,
            runner_kind: wire::OracleRunnerKind::MutationRunner,
            engine_id: None,
            tool_command: None,
            gate_enabled: true,
            rounds: Some(2),
        })
        .await
        .unwrap();

    let run = m.w.core.crew_run_oracle_for_task(&id).await.unwrap();
    assert_eq!(run.status, wire::OracleRunStatus::Passed);
    assert_eq!(run.killed, 2);
    assert_eq!(run.survived, 0);
    assert!(!run.blocks_merge);

    m.w.core
        .crew_queue_merge(&id, &m.target, NOW)
        .await
        .unwrap();
    let outcomes = m.process(NOW + 1).await;
    assert!(
        matches!(&outcomes[..], [MergeOutcome::Merged { .. }]),
        "passing oracle with 0 survivors must merge on Full: {outcomes:?}"
    );
}

#[tokio::test]
async fn oracle_gating_does_not_block_when_area_mode_is_off() {
    let m = merging(Mode::Off, |_| {
        vec![("src/feature.rs", "pub fn ok() -> bool { true }\n")]
    })
    .await;
    std::fs::write(m.w.repo.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    commit_file(&m.w.repo, "Cargo.toml", "add Cargo.toml");
    let project = project_id(&m.w);

    let id = passed(&m.w, &["src/feature.rs"], "Add feature.").await;
    m.w.core.crew_oracle_use(Some(Arc::new(GateHook {
        language: Language::Rust,
        gate: ScriptedGate::surviving(3),
        installed_version: Some("25.0.0".into()),
    })));
    m.w.core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project,
            enabled: true,
            runner_kind: wire::OracleRunnerKind::MutationRunner,
            engine_id: None,
            tool_command: None,
            gate_enabled: true,
            rounds: Some(2),
        })
        .await
        .unwrap();

    let run = m.w.core.crew_run_oracle_for_task(&id).await.unwrap();
    assert_eq!(run.status, wire::OracleRunStatus::Failed);

    // Under Off, `oracle_merge_blocker` returns None because oracle blocks ONLY on Full or On.
    assert!(
        m.w.core
            .oracle_merge_blocker(&id, &["src".to_owned()], &run.commit, NOW)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn missing_oracle_tool_records_neutral_not_installed_and_never_blocks() {
    let m = merging(Mode::Full, |_| {
        vec![("src/feature.rs", "pub fn ok() -> bool { true }\n")]
    })
    .await;
    std::fs::write(m.w.repo.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    commit_file(&m.w.repo, "Cargo.toml", "add Cargo.toml");
    let project = project_id(&m.w);

    let id = passed(&m.w, &["src/feature.rs"], "Add feature.").await;
    m.w.core.crew_oracle_use(Some(Arc::new(GateHook {
        language: Language::Rust,
        gate: ScriptedGate::surviving(3),
        installed_version: None,
    })));
    m.w.core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project,
            enabled: true,
            runner_kind: wire::OracleRunnerKind::MutationRunner,
            engine_id: None,
            tool_command: None,
            gate_enabled: true,
            rounds: Some(2),
        })
        .await
        .unwrap();

    let run = m.w.core.crew_run_oracle_for_task(&id).await.unwrap();
    assert_eq!(run.status, wire::OracleRunStatus::NotInstalled);
    assert_eq!(run.summary, NOT_INSTALLED_MESSAGE);
    assert!(!run.blocks_merge);

    m.w.core
        .crew_queue_merge(&id, &m.target, NOW)
        .await
        .unwrap();
    let outcomes = m.process(NOW + 1).await;
    assert!(
        matches!(&outcomes[..], [MergeOutcome::Merged { .. }]),
        "missing oracle tool must not block merge: {outcomes:?}"
    );
}

#[tokio::test]
async fn oracle_refuses_untrusted_project_before_probing_or_executing() {
    let m = merging(Mode::Full, |_| {
        vec![("src/feature.rs", "pub fn ok() -> bool { true }\n")]
    })
    .await;
    let project = project_id(&m.w);
    std::fs::write(m.w.repo.join("package.json"), "{\"name\":\"demo\"}\n").unwrap();
    let local_bin = m.w.repo.join("node_modules/.bin");
    std::fs::create_dir_all(&local_bin).unwrap();
    let stryker = local_bin.join("stryker");
    std::fs::write(&stryker, "#!/bin/sh\necho 9.9.9\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stryker, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    commit_file(&m.w.repo, "package.json", "add package.json");

    let id = passed(&m.w, &["src/feature.rs"], "Add feature.").await;
    m.w.core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project: project.clone(),
            enabled: true,
            runner_kind: wire::OracleRunnerKind::MutationRunner,
            engine_id: None,
            tool_command: None,
            gate_enabled: true,
            rounds: Some(2),
        })
        .await
        .unwrap();
    m.w.core
        .store
        .writer_for_test()
        .execute_batch("UPDATE projects SET trusted = 0")
        .unwrap();

    // GET state must not probe project-local binaries when untrusted.
    let state = m.w.core.crew_oracle_state(&project).await.unwrap();
    assert!(
        state
            .tools
            .iter()
            .all(|t| t.status != wire::OracleToolAvailability::Installed),
        "untrusted project must not probe local binaries: {:?}",
        state.tools
    );

    // POST /run must fail closed with FolderUntrusted.
    let err = m.w.core.crew_run_oracle_for_task(&id).await.unwrap_err();
    assert!(matches!(err, CoreError::FolderUntrusted), "{err}");

    // Post-pass hook must also do nothing on an untrusted project.
    m.w.core.crew_run_oracle_after_pass(&id).await;
    assert!(
        m.w.core
            .store
            .crew_oracle_runs_for_task(&id)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn oracle_second_engine_enforces_asks_person_when_same_engine_as_builder() {
    let w = world_with(
        true,
        Arc::new(|_, root| {
            if let Some(parent) = root.join("src/feature.rs").parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(
                root.join("src/feature.rs"),
                "pub fn ok() -> bool { true }\n",
            )
            .unwrap();
            commit_all(root, "work");
            Turn::Report(report("done"))
        }),
        &[("alpha", false), ("beta", false)],
    )
    .await;
    let project = project_id(&w);
    let (answer, error) = w.start(brief(json_brief_with_engine("alpha")), key()).await;
    assert!(!error, "{answer}");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;

    w.core.crew_oracle_use(Some(Arc::new(GateHook {
        language: Language::Rust,
        gate: ScriptedGate::killing(2, vec![vec!["chk-run"], vec!["chk-run"]]),
        installed_version: Some("25.0.0".into()),
    })));

    // Selecting the builder's own engine ("alpha") triggers SameEngine -> asks_person -> not_measured.
    w.core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project: project.clone(),
            enabled: true,
            runner_kind: wire::OracleRunnerKind::SecondEngine,
            engine_id: Some("alpha".into()),
            tool_command: None,
            gate_enabled: true,
            rounds: Some(2),
        })
        .await
        .unwrap();

    let same = w.core.crew_run_oracle_for_task(&id).await.unwrap();
    assert_eq!(same.status, wire::OracleRunStatus::NotMeasured);
    assert_eq!(
        same.independence,
        Some(wire::OracleIndependence::SameEngine)
    );
    assert_eq!(same.made, 0);
    assert_eq!(same.killed, 0);
    assert!(!same.blocks_merge);
    assert!(same.summary.contains("same engine as builder"));

    // Selecting a distinct second engine ("beta") proceeds to run and measures independence.
    w.core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project,
            enabled: true,
            runner_kind: wire::OracleRunnerKind::SecondEngine,
            engine_id: Some("beta".into()),
            tool_command: None,
            gate_enabled: true,
            rounds: Some(2),
        })
        .await
        .unwrap();

    let distinct = w.core.crew_run_oracle_for_task(&id).await.unwrap();
    assert_eq!(distinct.status, wire::OracleRunStatus::Passed);
    assert_eq!(
        distinct.independence,
        Some(wire::OracleIndependence::AnotherVendor)
    );
    assert_eq!(distinct.killed, 2);
}

fn json_brief_with_engine(engine: &str) -> serde_json::Value {
    serde_json::json!({
        "engine": { "id": engine, "assigned_by": "person" },
        "files": [{ "path": "src/feature.rs", "mode": "write" }],
        "outcome": "Add feature."
    })
}

#[tokio::test]
async fn oracle_unsupported_language_and_disabled_gate_report_honestly() {
    let m = merging(Mode::Full, |_| {
        vec![("src/feature.rs", "pub fn ok() -> bool { true }\n")]
    })
    .await;
    let project = project_id(&m.w);

    let id = passed(&m.w, &["src/feature.rs"], "Add feature.").await;

    // Project has no Cargo.toml / package.json / pyproject.toml -> Language::Other -> Not measured.
    let saved =
        m.w.core
            .crew_set_oracle_settings(&wire::OracleSettingsInput {
                project: project.clone(),
                enabled: true,
                runner_kind: wire::OracleRunnerKind::MutationRunner,
                engine_id: None,
                tool_command: None,
                gate_enabled: true,
                rounds: Some(2),
            })
            .await
            .unwrap();
    assert_eq!(saved.status_label, "Not measured");

    let unmeasured = m.w.core.crew_run_oracle_for_task(&id).await.unwrap();
    assert_eq!(unmeasured.status, wire::OracleRunStatus::NotMeasured);
    assert_eq!(unmeasured.made, 0);
    assert_eq!(unmeasured.killed, 0);

    // Record a failing run with gating enabled, then turn `enabled: false` while leaving `gate_enabled: true`.
    std::fs::write(m.w.repo.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    commit_file(&m.w.repo, "Cargo.toml", "add Cargo.toml");
    m.w.core.crew_oracle_use(Some(Arc::new(GateHook {
        language: Language::Rust,
        gate: ScriptedGate::surviving(2),
        installed_version: Some("25.0.0".into()),
    })));
    let failed = m.w.core.crew_run_oracle_for_task(&id).await.unwrap();
    assert!(failed.blocks_merge);

    m.w.core
        .crew_set_oracle_settings(&wire::OracleSettingsInput {
            project: project.clone(),
            enabled: false,
            runner_kind: wire::OracleRunnerKind::MutationRunner,
            engine_id: None,
            tool_command: None,
            gate_enabled: true,
            rounds: Some(2),
        })
        .await
        .unwrap();

    let report = m.w.core.crew_oracle_report(&project, Some(60)).unwrap();
    assert!(!report.recent[0].blocks_merge);
    let task_report = m.w.core.crew_oracle_task_report(&id).unwrap();
    assert!(!task_report.latest.unwrap().blocks_merge);
}
