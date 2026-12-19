use std::{path::Path, sync::Arc};

use orbyn_contracts::{
    FuturesFixture, FuturesOperation, FuturesPreview, FuturesStart, FuturesStatus,
};

use crate::{Core, CoreConfig, crew::fixtures, error::CoreError, testing::TempDir};

fn open(data: &Path) -> Arc<Core> {
    let mut config = CoreConfig::new(data.to_owned(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    Arc::new(Core::open(config).unwrap())
}

fn body() -> FuturesPreview {
    FuturesPreview {
        operation: FuturesOperation::Paradox {
            fixture: FuturesFixture::Notifications,
        },
        thread_id: None,
        model: None,
    }
}

#[tokio::test]
async fn futures_preserve_history_and_ignore_legacy_project_settings_after_restart() {
    let dir = TempDir::new();
    let core = open(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Local", false);
    let id = &project.id;
    core.store.trust_project(id, "test").unwrap();
    let preview = core.crew_futures_preview(id, body()).await.unwrap();
    let cancelled = core.crew_futures_cancel(id, &preview.id).unwrap();
    core.store
        .writer_for_test()
        .execute(
            "INSERT INTO crew_futures_settings(project_id, enabled) VALUES (?1, 0)",
            [id],
        )
        .unwrap();
    drop(core);

    let core = open(dir.path());
    let history = core.crew_futures_project(id).unwrap();
    assert!(history.enabled);
    assert_eq!(history.experiments, vec![cancelled]);
    let pending = core.crew_futures_preview(id, body()).await.unwrap();
    assert!(matches!(
        core.crew_futures_configure(id, false),
        Err(CoreError::Invalid(_))
    ));
    assert_eq!(core.crew_futures_inspect(id, &pending.id).unwrap(), pending);
    core.store.untrust_project_for_test(id);
    assert!(matches!(
        core.crew_futures_configure(id, true),
        Err(CoreError::FolderUntrusted)
    ));
    assert!(matches!(
        core.crew_futures_project(id),
        Err(CoreError::FolderUntrusted)
    ));
}

#[tokio::test]
async fn futures_recovery_and_cancellation_never_turn_interrupted_work_green() {
    let dir = TempDir::new();
    let core = open(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Local", false);
    let id = &project.id;
    core.store.trust_project(id, "test").unwrap();
    let lost = core.crew_futures_preview(id, body()).await.unwrap();
    core.store
        .futures_transition(id, &lost.id, "start", |row| {
            row.status = FuturesStatus::Running;
            Ok(())
        })
        .unwrap();
    drop(core);
    let core = open(dir.path());
    let after = core.crew_futures_inspect(id, &lost.id).unwrap();
    assert_eq!(after.status, FuturesStatus::Inconclusive);
    assert_eq!(after.report.unwrap()["outcome"], "inconclusive");
    let pending = core.crew_futures_preview(id, body()).await.unwrap();
    core.crew_futures_cancel(id, &pending.id).unwrap();
    let prior = core
        .crew_futures_start(
            id,
            &pending.id,
            FuturesStart {
                digest: pending.digest,
            },
        )
        .await
        .unwrap();
    assert_eq!(prior.status, FuturesStatus::Cancelled);
    assert!(prior.report.is_none());
}

#[tokio::test]
async fn futures_reject_cross_project_thread_and_stale_checkout() {
    let dir = TempDir::new();
    let repo = TempDir::new();
    fixtures::git(repo.path(), &["init", "-q"]);
    fixtures::git(repo.path(), &["commit", "--allow-empty", "-m", "start"]);
    let core = open(dir.path());
    let project = fixtures::project(&core, &repo.path().to_string_lossy(), "Git", true);
    let other = fixtures::project(&core, &dir.path().to_string_lossy(), "Other", false);
    for id in [&project.id, &other.id] {
        core.store.trust_project(id, "test").unwrap();
    }
    let thread = fixtures::thread(
        &core,
        fixtures::ThreadSeed::new(&other.id, "Other", "codex", &other.path),
    );
    let cross = FuturesPreview {
        thread_id: Some(thread.id),
        ..body()
    };
    assert!(matches!(
        core.crew_futures_preview(&project.id, cross).await,
        Err(CoreError::NotFound(_))
    ));
    let record = core
        .crew_futures_preview(&project.id, body())
        .await
        .unwrap();
    assert!(matches!(
        core.crew_futures_inspect(&other.id, &record.id),
        Err(CoreError::NotFound(_))
    ));
    std::fs::write(repo.path().join("user.txt"), "keep").unwrap();
    let result = core
        .crew_futures_start(
            &project.id,
            &record.id,
            FuturesStart {
                digest: record.digest,
            },
        )
        .await;
    assert!(matches!(result, Err(CoreError::Stale(_))));
    assert_eq!(
        core.crew_futures_inspect(&project.id, &record.id)
            .unwrap()
            .status,
        FuturesStatus::Stale
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("user.txt")).unwrap(),
        "keep"
    );
}

#[tokio::test]
async fn futures_decisions_recheck_revision_after_successful_replay() {
    use orbyn_contracts::{FuturesChoice, FuturesDecision};
    let dir = TempDir::new();
    let repo = TempDir::new();
    fixtures::git(repo.path(), &["init", "-q"]);
    fixtures::git(repo.path(), &["commit", "--allow-empty", "-m", "start"]);
    let core = open(dir.path());
    let project = fixtures::project(&core, &repo.path().to_string_lossy(), "Git", true);
    let id = &project.id;
    core.store.trust_project(id, "test").unwrap();
    let record = core.crew_futures_preview(id, body()).await.unwrap();
    let start = FuturesStart {
        digest: record.digest.clone(),
    };
    let (first, second) = tokio::join!(
        core.crew_futures_start(id, &record.id, start.clone()),
        core.crew_futures_start(id, &record.id, start),
    );
    for result in [first.unwrap(), second.unwrap()] {
        assert!(matches!(
            result.status,
            FuturesStatus::Running | FuturesStatus::AwaitingDecision
        ));
    }
    let audit = fixtures::audit_actions(&core, "crew.futures.start");
    assert_eq!(audit.len(), 1);
    let mut decision = FuturesDecision {
        digest: record.digest,
        choice: FuturesChoice::Defer,
        rule: None,
        save_kind: None,
    };
    let deferred = core
        .crew_futures_decide(id, &record.id, decision.clone())
        .await
        .unwrap();
    assert_eq!(deferred.status, FuturesStatus::Deferred);
    fixtures::git(
        repo.path(),
        &["commit", "--allow-empty", "-m", "new revision"],
    );
    decision.choice = FuturesChoice::Policy;
    let stale = core.crew_futures_decide(id, &record.id, decision).await;
    assert!(matches!(stale, Err(CoreError::Stale(_))));
    let after = core.crew_futures_inspect(id, &record.id).unwrap();
    assert_eq!(after.status, FuturesStatus::Stale);
    assert_eq!(after.decision, deferred.decision);
}

#[tokio::test]
async fn futures_custom_decision_masks_person_patterns_and_retries_the_masked_choice() {
    use orbyn_contracts::{
        FuturesBehavior, FuturesChoice, FuturesDecision, PatternKind, PatternScope,
        RedactionPatternInput,
    };
    let dir = TempDir::new();
    let core = open(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Local", false);
    let id = &project.id;
    core.store.trust_project(id, "test").unwrap();
    core.save_redaction_pattern(
        "local",
        None,
        &RedactionPatternInput {
            name: "Internal marker".into(),
            pattern: "private-marker".into(),
            kind: PatternKind::Text,
            applies_to: PatternScope::Anywhere,
            accept_broad: None,
        },
    )
    .unwrap();
    let input = FuturesPreview {
        operation: FuturesOperation::Combine {
            fixture: FuturesFixture::Theme,
            behaviors: vec![
                FuturesBehavior::OfflineAccess,
                FuturesBehavior::ImmediatePolicy,
            ],
        },
        ..body()
    };
    let record = core.crew_futures_preview(id, input).await.unwrap();
    let replayed = core
        .crew_futures_start(
            id,
            &record.id,
            FuturesStart {
                digest: record.digest.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(replayed.status, FuturesStatus::AwaitingDecision);
    let choice = |choice, rule| FuturesDecision {
        digest: record.digest.clone(),
        choice,
        rule,
        save_kind: None,
    };
    for rejected in [
        choice(FuturesChoice::Preserve, None),
        choice(FuturesChoice::Policy, None),
        choice(
            FuturesChoice::Custom,
            Some(format!("Bearer {}", "x".repeat(25))),
        ),
        choice(FuturesChoice::Custom, Some("two\nlines".into())),
    ] {
        let result = core.crew_futures_decide(id, &record.id, rejected).await;
        assert!(matches!(result, Err(CoreError::Invalid(_))));
        assert_eq!(core.crew_futures_inspect(id, &record.id).unwrap(), replayed);
    }
    let custom = choice(
        FuturesChoice::Custom,
        Some("  Hide private-marker offline  ".into()),
    );
    let saved = core
        .crew_futures_decide(id, &record.id, custom.clone())
        .await
        .unwrap();
    let from_disk = core.crew_futures_inspect(id, &record.id).unwrap();
    assert_eq!(from_disk, saved);
    assert_eq!(
        from_disk.decision.as_ref().unwrap().rule.as_deref(),
        Some("Hide •••••••••••••• offline"),
    );
    let retry = core
        .crew_futures_decide(id, &record.id, custom)
        .await
        .unwrap();
    assert_eq!(retry, saved);
    assert_eq!(
        fixtures::audit_actions(&core, "crew.futures.decide").len(),
        1
    );
}

#[tokio::test]
async fn futures_deadline_bounds_both_admission_and_finish_and_cancellation_wins() {
    use tokio::time::Instant;
    let dir = TempDir::new();
    let core = open(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Local", false);
    let id = &project.id;
    core.store.trust_project(id, "test").unwrap();
    let expired = Instant::now();
    let preview = core.crew_futures_preview(id, body()).await.unwrap();
    let result = core
        .futures_start_until(
            id,
            &preview.id,
            FuturesStart {
                digest: preview.digest,
            },
            expired,
        )
        .await
        .unwrap();
    assert_eq!(result.status, FuturesStatus::Inconclusive);
    assert_eq!(result.report.unwrap()["outcome"], "inconclusive");

    for cancel in [false, true] {
        let preview = core.crew_futures_preview(id, body()).await.unwrap();
        let running = core
            .store
            .futures_transition(id, &preview.id, "start", |row| {
                row.status = FuturesStatus::Running;
                Ok(())
            })
            .unwrap();
        if cancel {
            core.crew_futures_cancel(id, &preview.id).unwrap();
        }
        let result = core.clone().futures_finish(running, expired).await.unwrap();
        if cancel {
            assert_eq!(result.status, FuturesStatus::Cancelled);
            assert!(result.report.is_none());
        } else {
            assert_eq!(result.status, FuturesStatus::Inconclusive);
            let report = result.report.unwrap();
            assert_eq!(report["outcome"], "inconclusive");
            assert!(report.get("pair").is_none());
        }
    }
}

#[tokio::test]
async fn futures_revoked_trust_refuses_finish_and_leaves_no_running_record() {
    use tokio::time::{Duration, Instant};
    let dir = TempDir::new();
    let core = open(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Local", false);
    let id = &project.id;
    core.store.trust_project(id, "test").unwrap();
    let preview = core.crew_futures_preview(id, body()).await.unwrap();
    let running = core
        .store
        .futures_transition(id, &preview.id, "start", |row| {
            row.status = FuturesStatus::Running;
            Ok(())
        })
        .unwrap();
    core.store.untrust_project_for_test(id);
    let result = core
        .clone()
        .futures_finish(running, Instant::now() + Duration::from_secs(60))
        .await;
    assert!(matches!(result, Err(CoreError::FolderUntrusted)));
    assert!(matches!(
        core.crew_futures_inspect(id, &preview.id),
        Err(CoreError::FolderUntrusted)
    ));
    core.store.trust_project(id, "test").unwrap();
    let interrupted = core.crew_futures_inspect(id, &preview.id).unwrap();
    assert_eq!(interrupted.status, FuturesStatus::Inconclusive);
    let report = interrupted.report.unwrap();
    assert_eq!(report["outcome"], "inconclusive");
    assert!(report.get("pair").is_none());
    assert_eq!(
        fixtures::audit_actions(&core, "crew.futures.interrupt").len(),
        1
    );
}

#[tokio::test]
async fn futures_audits_before_mutations_and_removes_derived_decisions_on_delete() {
    let dir = TempDir::new();
    let core = open(dir.path());
    let project = fixtures::project(&core, &dir.path().to_string_lossy(), "Local", false);
    let id = &project.id;
    core.store.trust_project(id, "test").unwrap();

    core.store
        .writer_for_test()
        .execute(
            "CREATE TRIGGER refuse_preview_audit BEFORE INSERT ON audit_events
             WHEN NEW.action = 'crew.futures.preview'
             BEGIN SELECT RAISE(ABORT, 'no audit'); END;",
            [],
        )
        .unwrap();
    assert!(core.crew_futures_preview(id, body()).await.is_err());
    assert!(
        core.crew_futures_project(id)
            .unwrap()
            .experiments
            .is_empty()
    );
    core.store
        .writer_for_test()
        .execute("DROP TRIGGER refuse_preview_audit", [])
        .unwrap();

    let preview = core.crew_futures_preview(id, body()).await.unwrap();
    let req = |key: &str, source_ref: Option<String>| orbyn_contracts::RecordDecisionRequest {
        domain: "settings".into(),
        setting_key: Some(key.into()),
        title: format!("Rule {key}"),
        rule_summary: format!("Keep {key} choice"),
        choice_kind: "preserve".into(),
        rationale: None,
        assumptions: None,
        invalidation_conditions: None,
        source_kind: Some(if source_ref.is_some() {
            orbyn_contracts::DecisionSourceKind::FuturesExperiment
        } else {
            orbyn_contracts::DecisionSourceKind::PersonDirect
        }),
        source_ref_id: source_ref,
        origin_revision: Some("rev".into()),
        scopes: None,
    };
    let derived = core
        .crew_record_decision(id, req("theme", Some(preview.id.clone())))
        .unwrap();
    let manual = core
        .crew_record_decision(id, req("notifications", None))
        .unwrap();

    core.store
        .writer_for_test()
        .execute(
            "CREATE TRIGGER refuse_delete_audit BEFORE INSERT ON audit_events
             WHEN NEW.action = 'crew.futures.delete'
             BEGIN SELECT RAISE(ABORT, 'no audit'); END;",
            [],
        )
        .unwrap();
    assert!(core.crew_futures_delete(id, &preview.id).is_err());
    assert_eq!(core.crew_futures_inspect(id, &preview.id).unwrap(), preview);
    assert!(
        core.crew_decisions_project(id)
            .unwrap()
            .decisions
            .iter()
            .any(|decision| decision.id == derived.id)
    );
    core.store
        .writer_for_test()
        .execute("DROP TRIGGER refuse_delete_audit", [])
        .unwrap();

    core.crew_futures_delete(id, &preview.id).unwrap();
    assert!(matches!(
        core.crew_futures_inspect(id, &preview.id),
        Err(CoreError::NotFound(_))
    ));
    let decisions = core.crew_decisions_project(id).unwrap().decisions;
    assert!(decisions.iter().all(|decision| decision.id != derived.id));
    assert!(decisions.iter().any(|decision| decision.id == manual.id));
    let actions = fixtures::audit_actions(&core, "crew.");
    assert!(actions.iter().any(|action| action == "crew.futures.delete"));
    assert!(
        actions
            .iter()
            .any(|action| action == "crew.decisions.delete")
    );
}
