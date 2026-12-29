mod resume;

use orbyn_contracts::{
    AgUiEvent, CheckpointStatus, CrewBotConfig, CrewBotRole, FallbackPolicyMode, FallbackTarget,
    ProjectCrewProfile, ProjectCrewProfileState, ProviderHoldReason, ReplaySafetyClass,
    ResumeDecision, SaveCheckpointRequest, SetFallbackPolicyRequest,
};
use rusqlite::Connection;

use super::{InterruptionContext, TargetCapabilities};
use crate::app::{Core, CoreConfig};
use crate::error::CoreError;
use crate::store::{Admission, MIGRATIONS, NewProject, NewThread, Snapshot, Store};
use crate::testing::TempDir;

fn open_core(dir: &TempDir) -> (Core, String) {
    let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Core::open(config).unwrap();
    let project = core
        .store
        .add_project(NewProject {
            path: &dir.path().to_string_lossy(),
            name: "Continuity",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "tester").unwrap();
    (core, project.id)
}

fn caps(provider: &str, model: &str, capabilities: &[&str]) -> TargetCapabilities {
    TargetCapabilities {
        provider: provider.to_owned(),
        model: model.to_owned(),
        effort: None,
        capabilities: capabilities.iter().map(|s| (*s).to_owned()).collect(),
    }
}

#[test]
fn startup_failure_strict_default_refuses_silent_swap_and_authorized_fallback_selects_capable_target()
 {
    let dir = TempDir::new();
    let (core, project_id) = open_core(&dir);
    let now_ts = "2026-12-14T10:00:00Z";
    let reset_ts = "2026-12-14T11:00:00Z";

    // Default (no policy row) is Strict: rate-limit with reset time waits for reset, never swaps.
    let wait = core
        .evaluate_interruption(&InterruptionContext {
            project_id: project_id.clone(),
            bot_id: "bot-builder".into(),
            run_id: Some("run-1".into()),
            thread_id: Some("thread-1".into()),
            replay_safety: ReplaySafetyClass::BeforeAccept,
            turn_acted: false,
            interruption_reason: Some(ProviderHoldReason::RateLimit),
            hold_until: Some(reset_ts.into()),
            required_capabilities: vec!["tools".into(), "code_edit".into()],
            available_capabilities: vec![
                caps("claude", "claude-sonnet-4-6", &["tools", "code_edit"]),
                caps("codex", "gpt-5.4", &["tools", "code_edit"]),
            ],
            now: Some(now_ts.into()),
        })
        .unwrap();
    assert!(
        matches!(wait, ResumeDecision::WaitForHoldReset { ref held_until, .. } if held_until == reset_ts),
        "strict default should wait for reset, got {wait:?}"
    );

    // Default Strict with transient outage (no reset) pauses for owner, never swaps.
    let paused = core
        .evaluate_interruption(&InterruptionContext {
            project_id: project_id.clone(),
            bot_id: "bot-builder".into(),
            run_id: Some("run-1".into()),
            thread_id: Some("thread-1".into()),
            replay_safety: ReplaySafetyClass::BeforeAccept,
            turn_acted: false,
            interruption_reason: Some(ProviderHoldReason::TransientOutage),
            hold_until: None,
            required_capabilities: vec!["tools".into()],
            available_capabilities: vec![caps("codex", "gpt-5.4", &["tools"])],
            now: Some(now_ts.into()),
        })
        .unwrap();
    assert!(
        matches!(paused, ResumeDecision::PauseForOwner { .. }),
        "strict default should pause on outage, got {paused:?}"
    );

    // Configure explicit AuthorizedFallback with two targets: first lacks capability parity, second matches.
    core.crew_set_fallback_policy(
        &project_id,
        SetFallbackPolicyRequest {
            bot_id: "bot-builder".into(),
            mode: FallbackPolicyMode::AuthorizedFallback,
            ordered_targets: vec![
                FallbackTarget {
                    provider: "gemini".into(),
                    model: "gemini-2.5-flash".into(),
                    effort: None,
                },
                FallbackTarget {
                    provider: "codex".into(),
                    model: "gpt-5.4".into(),
                    effort: Some("medium".into()),
                },
            ],
            require_capability_parity: true,
        },
    )
    .unwrap();

    let decision = core
        .evaluate_interruption(&InterruptionContext {
            project_id: project_id.clone(),
            bot_id: "bot-builder".into(),
            run_id: Some("run-2".into()),
            thread_id: Some("thread-1".into()),
            replay_safety: ReplaySafetyClass::BeforeAccept,
            turn_acted: false,
            interruption_reason: Some(ProviderHoldReason::RateLimit),
            hold_until: Some(reset_ts.into()),
            required_capabilities: vec!["tools".into(), "code_edit".into()],
            available_capabilities: vec![
                // Lacks "code_edit" -> fails capability parity!
                caps("gemini", "gemini-2.5-flash", &["tools"]),
                caps("codex", "gpt-5.4", &["tools", "code_edit", "reasoning"]),
            ],
            now: Some(now_ts.into()),
        })
        .unwrap();

    assert_eq!(
        decision,
        ResumeDecision::UseAuthorizedFallback {
            target: FallbackTarget {
                provider: "codex".into(),
                model: "gpt-5.4".into(),
                effort: Some("medium".into()),
            },
            reason: "Authorized fallback selected codex/gpt-5.4 before request acceptance.".into(),
        }
    );

    // Verify audit row `crew.continuity.fallback_authorized` was written before dispatch.
    let audit_count: i64 = core
        .store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM audit_events
             WHERE action = 'crew.continuity.fallback_authorized'
               AND target = ?1
               AND run_id = 'run-2'",
            [&project_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 1);

    // If no target satisfies capability parity, pauses for owner.
    let no_match = core
        .evaluate_interruption(&InterruptionContext {
            project_id: project_id.clone(),
            bot_id: "bot-builder".into(),
            run_id: Some("run-3".into()),
            thread_id: Some("thread-1".into()),
            replay_safety: ReplaySafetyClass::BeforeAccept,
            turn_acted: false,
            interruption_reason: Some(ProviderHoldReason::RateLimit),
            hold_until: Some(reset_ts.into()),
            required_capabilities: vec!["tools".into(), "vision".into()],
            available_capabilities: vec![caps("codex", "gpt-5.4", &["tools", "code_edit"])],
            now: Some(now_ts.into()),
        })
        .unwrap();
    assert!(matches!(no_match, ResumeDecision::PauseForOwner { .. }));
}

#[test]
fn quota_exhaustion_hold_survives_restart_and_expires_cleanly() {
    let dir = TempDir::new();
    let (core, project_id) = open_core(&dir);

    core.crew_set_fallback_policy(
        &project_id,
        SetFallbackPolicyRequest {
            bot_id: "bot-builder".into(),
            mode: FallbackPolicyMode::AuthorizedFallback,
            ordered_targets: vec![
                FallbackTarget {
                    provider: "claude".into(),
                    model: "claude-sonnet-4-6".into(),
                    effort: None,
                },
                FallbackTarget {
                    provider: "codex".into(),
                    model: "gpt-5.4".into(),
                    effort: None,
                },
            ],
            require_capability_parity: true,
        },
    )
    .unwrap();

    let hold = core
        .crew_record_provider_hold(
            &project_id,
            "claude",
            "claude-sonnet-4-6",
            ProviderHoldReason::QuotaExhausted,
            "2026-12-14T12:00:00Z",
        )
        .unwrap();
    assert!(hold.cleared_at.is_none());
    drop(core);

    // Reopen Core on the same data directory to simulate daemon restart.
    let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let reopened = Core::open(config).unwrap();

    // Before expiry: claude hold is active, so codex is selected.
    let active_before = reopened
        .crew_active_provider_holds(&project_id, Some("2026-12-14T11:30:00Z"))
        .unwrap();
    assert_eq!(active_before.len(), 1);
    assert_eq!(active_before[0].id, hold.id);

    let during_hold = reopened
        .evaluate_interruption(&InterruptionContext {
            project_id: project_id.clone(),
            bot_id: "bot-builder".into(),
            run_id: Some("run-10".into()),
            thread_id: None,
            replay_safety: ReplaySafetyClass::BeforeAccept,
            turn_acted: false,
            interruption_reason: Some(ProviderHoldReason::QuotaExhausted),
            hold_until: Some("2026-12-14T12:00:00Z".into()),
            required_capabilities: vec!["tools".into()],
            available_capabilities: vec![
                caps("claude", "claude-sonnet-4-6", &["tools"]),
                caps("codex", "gpt-5.4", &["tools"]),
            ],
            now: Some("2026-12-14T11:30:00Z".into()),
        })
        .unwrap();
    assert!(matches!(
        during_hold,
        ResumeDecision::UseAuthorizedFallback { ref target, .. }
            if target.provider == "codex" && target.model == "gpt-5.4"
    ));

    // After expiry: claude hold is automatically ignored and claude is eligible again.
    let active_after = reopened
        .crew_active_provider_holds(&project_id, Some("2026-12-14T12:05:00Z"))
        .unwrap();
    assert!(active_after.is_empty());

    let after_expiry = reopened
        .evaluate_interruption(&InterruptionContext {
            project_id: project_id.clone(),
            bot_id: "bot-builder".into(),
            run_id: Some("run-11".into()),
            thread_id: None,
            replay_safety: ReplaySafetyClass::BeforeAccept,
            turn_acted: false,
            interruption_reason: Some(ProviderHoldReason::TransientOutage),
            hold_until: None,
            required_capabilities: vec!["tools".into()],
            available_capabilities: vec![
                caps("claude", "claude-sonnet-4-6", &["tools"]),
                caps("codex", "gpt-5.4", &["tools"]),
            ],
            now: Some("2026-12-14T12:05:00Z".into()),
        })
        .unwrap();
    assert!(matches!(
        after_expiry,
        ResumeDecision::UseAuthorizedFallback { ref target, .. }
            if target.provider == "claude" && target.model == "claude-sonnet-4-6"
    ));
}

#[test]
fn interruption_after_action_or_unknown_always_pauses_for_owner() {
    let dir = TempDir::new();
    let (core, project_id) = open_core(&dir);

    core.crew_set_fallback_policy(
        &project_id,
        SetFallbackPolicyRequest {
            bot_id: "bot-builder".into(),
            mode: FallbackPolicyMode::AuthorizedFallback,
            ordered_targets: vec![FallbackTarget {
                provider: "codex".into(),
                model: "gpt-5.4".into(),
                effort: None,
            }],
            require_capability_parity: false,
        },
    )
    .unwrap();

    for (replay_safety, turn_acted, label) in [
        (ReplaySafetyClass::AfterAccept, false, "after_accept"),
        (ReplaySafetyClass::Unknown, false, "unknown"),
        (
            ReplaySafetyClass::BeforeAccept,
            true,
            "turn_acted_even_before_accept",
        ),
        (
            ReplaySafetyClass::AfterAccept,
            true,
            "after_accept_and_acted",
        ),
    ] {
        let decision = core
            .evaluate_interruption(&InterruptionContext {
                project_id: project_id.clone(),
                bot_id: "bot-builder".into(),
                run_id: Some(format!("run-{label}")),
                thread_id: None,
                replay_safety,
                turn_acted,
                interruption_reason: Some(ProviderHoldReason::RateLimit),
                hold_until: Some("2026-12-14T12:00:00Z".into()),
                required_capabilities: vec![],
                available_capabilities: vec![caps("codex", "gpt-5.4", &["tools"])],
                now: Some("2026-12-14T11:00:00Z".into()),
            })
            .unwrap();
        assert!(
            matches!(decision, ResumeDecision::PauseForOwner { .. }),
            "case {label} MUST pause for owner, got {decision:?}"
        );
    }

    // Zero fallback_authorized audit rows were written.
    let audit_count: i64 = core
        .store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM audit_events WHERE action = 'crew.continuity.fallback_authorized'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 0);
}

#[test]
fn checkpoints_reversible_policy_and_secret_screening() {
    let dir = TempDir::new();
    let (core, project_id) = open_core(&dir);

    // Secret in objective is refused before hitting SQLite.
    let secret_err = core
        .crew_save_worker_checkpoint(
            &project_id,
            SaveCheckpointRequest {
                run_id: "run-sec".into(),
                bot_id: "bot-builder".into(),
                thread_id: None,
                objective: "Use token ghp_1234567890abcdef1234567890abcdef1234".into(),
                completed_steps: vec![],
                changed_files: vec![],
                assumptions: vec![],
                remaining_tasks: vec![],
                verified_evidence: vec![],
                checkpoint_ref: None,
                replay_safety: ReplaySafetyClass::BeforeAccept,
                interruption_reason: None,
                status: None,
            },
        )
        .unwrap_err();
    assert!(matches!(secret_err, CoreError::Invalid(_)));

    // Valid checkpoint lifecycle: paused_for_owner -> resumed -> abandoned.
    let cp = core
        .crew_save_worker_checkpoint(
            &project_id,
            SaveCheckpointRequest {
                run_id: "run-ok".into(),
                bot_id: "bot-builder".into(),
                thread_id: Some("thread-1".into()),
                objective: "Implement continuity store".into(),
                completed_steps: vec!["Added SQL migration 128".into()],
                changed_files: vec!["crates/orbyn-core/src/store/crew_continuity.sql".into()],
                assumptions: vec!["Strict default preserved".into()],
                remaining_tasks: vec!["Wire HTTP routes".into()],
                verified_evidence: vec!["cargo test store::migrations pass".into()],
                checkpoint_ref: Some("abc1234".into()),
                replay_safety: ReplaySafetyClass::AfterAccept,
                interruption_reason: Some("rate_limit".into()),
                status: Some(CheckpointStatus::PausedForOwner),
            },
        )
        .unwrap();
    assert_eq!(cp.status, CheckpointStatus::PausedForOwner);

    let resumed = core
        .crew_resume_worker_checkpoint(&project_id, &cp.id)
        .unwrap();
    assert_eq!(resumed.status, CheckpointStatus::Resumed);

    let abandoned = core
        .crew_abandon_worker_checkpoint(&project_id, &cp.id)
        .unwrap();
    assert_eq!(abandoned.status, CheckpointStatus::Abandoned);

    // Reverting policy from AuthorizedFallback back to Strict restores NoSilentModelSwap.
    core.crew_set_fallback_policy(
        &project_id,
        SetFallbackPolicyRequest {
            bot_id: "bot-builder".into(),
            mode: FallbackPolicyMode::AuthorizedFallback,
            ordered_targets: vec![FallbackTarget {
                provider: "codex".into(),
                model: "gpt-5.4".into(),
                effort: None,
            }],
            require_capability_parity: true,
        },
    )
    .unwrap();
    let reverted = core
        .crew_set_fallback_policy(
            &project_id,
            SetFallbackPolicyRequest {
                bot_id: "bot-builder".into(),
                mode: FallbackPolicyMode::Strict,
                ordered_targets: vec![],
                require_capability_parity: true,
            },
        )
        .unwrap();
    assert_eq!(reverted.mode, FallbackPolicyMode::Strict);
}

#[test]
fn migration_127_to_128_upgrade_preserves_existing_tables_and_passes_integrity_check() {
    let dir = TempDir::new();
    let db_path = dir.path().join("upgrade-127-128.sqlite3");

    // Build a database stopped at migration 127 with pre-existing data.
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);",
        )
        .unwrap();
        for (version, sql) in MIGRATIONS.iter().filter(|(v, _)| *v <= 127) {
            conn.execute_batch(sql).unwrap();
            conn.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, '2026-12-14T00:00:00Z')",
                [version],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('pre_128_sentinel', 'preserved')",
            [],
        )
        .unwrap();
    }

    // Open Store -> applies migration 128 cleanly.
    let store = Store::open(&db_path, "epoch-upgrade").unwrap();
    let upgrade = store.upgrade().expect("expected upgrade from 127 to 128");
    assert_eq!(upgrade.from, 127);
    assert_eq!(upgrade.to, MIGRATIONS.last().unwrap().0);

    // Pre-existing row preserved.
    let sentinel: String = store
        .reader()
        .query_row(
            "SELECT value FROM settings WHERE key = 'pre_128_sentinel'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(sentinel, "preserved");

    // New tables exist and pass SQLite integrity quick_check(1).
    store.quick_health_check().unwrap();
    for table in [
        "crew_worker_checkpoints",
        "crew_provider_holds",
        "crew_fallback_policies",
    ] {
        let exists: i64 = store
            .reader()
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [table],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "missing table {table}");
    }
}

#[test]
fn a_failed_worker_with_a_reset_still_needs_reconciliation() {
    let dir = TempDir::new();
    let (core, project) = open_core(&dir);
    core.save_interrupted_bot(
        &project,
        "builder",
        "task-1",
        "thread-1",
        "run-1",
        Some("2099-01-01T00:00:00Z".into()),
    )
    .unwrap();
    let state = core.crew_continuity_state(&project).unwrap();
    assert_eq!(state.checkpoints.len(), 1);
    let saved = &state.checkpoints[0];
    assert_eq!(saved.status, CheckpointStatus::PausedForOwner);
    assert_eq!(saved.replay_safety, ReplaySafetyClass::Unknown);
    assert_eq!(saved.checkpoint_ref.as_deref(), Some("task-1"));
    assert!(saved.verified_evidence.is_empty());
}

#[test]
fn latest_paused_checkpoint_propagates_store_error() {
    let dir = TempDir::new();
    let (core, project) = open_core(&dir);
    let db_path = core.config.data_dir.join("orbyn.sqlite3");
    rusqlite::Connection::open(&db_path)
        .unwrap()
        .execute_batch("DROP TABLE crew_worker_checkpoints")
        .unwrap();
    assert!(core.latest_paused_checkpoint(&project, "builder").is_err());
}
