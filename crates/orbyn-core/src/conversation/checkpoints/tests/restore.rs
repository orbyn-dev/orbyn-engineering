use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::{
    EngineCapabilities, EngineTier, ForkThread, PermissionMode, RewindMode, RewindThread,
};
use serde_json::json;
use tokio::sync::mpsc;

use super::super::restore::Restoring;
use super::{head, open_core, project_and_thread, ran, seed, two_repositories};
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, RunHandle, RunSpec,
};
use crate::error::{CoreError, Result};
use crate::source_control::git;
use crate::testing::TempDir;

/// A safety snapshot is taken before the restore writes, and a file can be saved in between. That edit is in no
/// snapshot, so the folder is left as it is rather than overwritten.
#[tokio::test]
async fn a_restore_leaves_alone_a_folder_whose_files_moved_after_its_safety_snapshot() {
    let dir = TempDir::new();
    let core = open_core(&dir);
    let repo = dir.path().join("repo");
    seed(&repo);
    let target = git::snapshot(&repo, None, &core.scratch_index().unwrap())
        .await
        .unwrap();
    std::fs::write(repo.join("base.txt"), "edited before the restore\n").unwrap();
    let safety = git::snapshot(&repo, None, &core.scratch_index().unwrap())
        .await
        .unwrap();
    std::fs::write(repo.join("base.txt"), "saved while the restore prepared\n").unwrap();

    let restores = vec![Restoring {
        repo_id: None,
        worktree: repo.clone(),
        target,
        safety,
    }];
    core.apply_restores(&restores)
        .await
        .expect_err("the folder no longer holds what its safety snapshot recorded");
    assert_eq!(
        std::fs::read_to_string(repo.join("base.txt")).unwrap(),
        "saved while the restore prepared\n",
        "the edit that no snapshot records is still there"
    );
}

/// A folder that still holds what its safety snapshot recorded is moved back, so the refusal above is not a
/// blanket one.
#[tokio::test]
async fn a_restore_moves_a_folder_that_still_matches_its_safety_snapshot() {
    let dir = TempDir::new();
    let core = open_core(&dir);
    let repo = dir.path().join("repo");
    seed(&repo);
    let target = git::snapshot(&repo, None, &core.scratch_index().unwrap())
        .await
        .unwrap();
    std::fs::write(repo.join("base.txt"), "edited before the restore\n").unwrap();
    let safety = git::snapshot(&repo, None, &core.scratch_index().unwrap())
        .await
        .unwrap();

    let restores = vec![Restoring {
        repo_id: None,
        worktree: repo.clone(),
        target,
        safety,
    }];
    core.apply_restores(&restores).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(repo.join("base.txt")).unwrap(),
        "base\n",
        "the folder holds the checkpoint's files again"
    );
}

/// A restore that stopped part-way names the folder it could not write and the ones that already moved, so the
/// error alone cannot be read as "nothing changed". A failure before anything moved says so instead.
#[tokio::test]
async fn a_failed_restore_names_the_repository_and_what_already_moved() {
    let f = two_repositories().await;
    let missing = "0123456789012345678901234567890123456789";
    let moved = [Restoring {
        repo_id: Some(f.primary.clone()),
        worktree: f.primary_worktree.clone(),
        target: missing.to_owned(),
        safety: missing.to_owned(),
    }];
    let failed = Restoring {
        repo_id: Some(f.other.clone()),
        worktree: f.other_worktree.clone(),
        target: missing.to_owned(),
        safety: missing.to_owned(),
    };
    let error = CoreError::Git("fatal: bad object".into());

    let partial = f
        .core
        .restore_stopped(&f.thread.id, &moved, &failed, &error, false)
        .to_string();
    assert!(
        partial.contains("Your files may have changed"),
        "a moved folder is not reported as untouched: {partial}"
    );
    assert!(
        partial.contains("the repository \"second\" could not be restored"),
        "the folder that failed is named: {partial}"
    );
    assert!(
        partial.contains("the repository \"first\" already moved back"),
        "the folders that moved are named: {partial}"
    );
    assert!(
        partial.contains("fatal: bad object"),
        "Git's own error is kept: {partial}"
    );

    let nothing = f
        .core
        .restore_stopped(&f.thread.id, &[], &failed, &error, false)
        .to_string();
    assert!(
        nothing.contains("Your files were not changed"),
        "a restore that moved nothing says so: {nothing}"
    );
    assert!(
        !nothing.contains("already moved back"),
        "no folder is named as moved when none was: {nothing}"
    );
}

/// A rewind that restores one repository and then fails on another has already moved the first, so that move is
/// on the record together with the repository that could not be restored.
#[tokio::test]
async fn a_rewind_that_restores_one_repository_and_fails_another_records_both() {
    let f = two_repositories().await;
    let run = "run-partial";
    let start = head(&f.primary_worktree);
    f.core
        .store
        .add_repository_checkpoint(&f.thread.id, run, &f.primary, &start)
        .unwrap();
    // A commit Git does not have: its restore fails after the first repository has moved.
    let missing = "0123456789012345678901234567890123456789";
    f.core
        .store
        .add_repository_checkpoint(&f.thread.id, run, &f.other, missing)
        .unwrap();
    std::fs::write(f.primary_worktree.join("written.txt"), "written\n").unwrap();
    std::fs::write(f.other_worktree.join("kept.txt"), "kept\n").unwrap();

    let error = f
        .core
        .restore_for_rewind(&f.thread, run, "tester")
        .await
        .expect_err("the second repository has no commit to restore");

    assert!(
        !f.primary_worktree.join("written.txt").exists(),
        "the first repository was restored before the second failed"
    );
    let audit = f
        .core
        .store
        .list_audit(Some(f.thread.id.as_str()), 10)
        .unwrap();
    let row = audit
        .iter()
        .find(|row| row.action == "workspace.restore.failed")
        .expect("the partial restore is on the record");
    assert_eq!(
        row.detail["repositories"][0]["repo_id"],
        json!(f.primary),
        "the repository that moved is named"
    );
    assert_eq!(
        row.detail["failed"]["repo_id"],
        json!(f.other),
        "the repository that could not move is named"
    );
    assert!(
        row.detail["failed"]["safety"].is_string(),
        "the safety snapshot of the folder that did not move is kept"
    );
    assert!(
        !audit.iter().any(|row| row.action == "workspace.restore"),
        "a partial restore is never written as a whole one"
    );
    let message = error.to_string();
    assert!(
        message.contains("the repository \"second\""),
        "the person is told which repository failed: {message}"
    );
    assert!(
        message.contains("fatal:") || message.contains("unknown revision"),
        "the underlying error is kept: {message}"
    );
    assert_eq!(
        std::fs::read_to_string(f.other_worktree.join("kept.txt")).unwrap(),
        "kept\n",
        "the repository that could not be restored was left as it was"
    );
}

struct MovingSessionDriver {
    fail_fork: bool,
}

#[async_trait]
impl EngineDriver for MovingSessionDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "moving".into(),
            name: "Moving".into(),
            tier: EngineTier::Terminal,
            capabilities: EngineCapabilities {
                streaming: false,
                approvals: false,
                resume: true,
                mcp: false,
                sandbox: false,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe::default()
    }

    async fn start_run(
        &self,
        _spec: RunSpec,
        _events: mpsc::Sender<EngineEvent>,
    ) -> Result<RunHandle> {
        Err(CoreError::Unsupported("no run".into()))
    }

    async fn revert_session(
        &self,
        _cwd: &Path,
        session: &str,
        before_turn: &str,
    ) -> Result<Option<String>> {
        Ok(Some(format!("{session}->before-{before_turn}")))
    }

    async fn fork_session(
        &self,
        _cwd: &Path,
        session: &str,
        at_turn: Option<&str>,
    ) -> Result<Option<String>> {
        if self.fail_fork {
            return Err(CoreError::EngineUnavailable("fork refused".into()));
        }
        Ok(Some(match at_turn {
            Some(turn) => format!("{session}:fork@{turn}"),
            None => format!("{session}:fork"),
        }))
    }
}

#[tokio::test]
async fn failed_restore_with_session_moving_revert_leaves_stored_sessions_untouched() {
    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    seed(&repo);
    let core = open_core(&dir);
    core.engines
        .register(Arc::new(MovingSessionDriver { fail_fork: false }));
    let thread = project_and_thread(&core, &repo, "moving");
    let first = ran(&core.store, &thread, "first", "s1", Some("t1"));
    let second = ran(&core.store, &thread, "second", "s1", Some("t2"));
    let start = head(&repo);
    core.store.add_checkpoint(&thread, &second, &start).unwrap();
    core.store.finish_checkpoint(&second, &start).unwrap();
    std::fs::remove_dir_all(repo.join(".git")).unwrap();

    core.rewind_thread(
        &thread,
        &RewindThread {
            run_id: second.clone(),
            restore_files: true,
        },
        "tester",
    )
    .await
    .expect_err("restore fails without .git");

    assert_eq!(
        core.store.engine_session(&thread).unwrap().as_deref(),
        Some("s1")
    );
    let first_session: Option<String> = core
        .store
        .reader()
        .query_row(
            "SELECT engine_session FROM runs WHERE id = ?1",
            [&first],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(first_session.as_deref(), Some("s1"));
}

#[tokio::test]
async fn moving_revert_updates_kept_runs_for_second_rewind_and_native_fork_resolves_turns() {
    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    seed(&repo);
    let core = open_core(&dir);
    core.engines
        .register(Arc::new(MovingSessionDriver { fail_fork: false }));
    let thread = project_and_thread(&core, &repo, "moving");
    let r1 = ran(&core.store, &thread, "one", "s0", Some("t1"));
    let r2 = ran(&core.store, &thread, "two", "s0", Some("t2"));
    let r3 = ran(&core.store, &thread, "three", "s0", Some("t3"));

    // Fork whole, after r1, and before r2.
    let whole = core
        .fork_thread(
            &thread,
            &ForkThread {
                run_id: None,
                title: None,
                side: false,
                before: false,
            },
            "tester",
        )
        .await
        .unwrap();
    assert_eq!(
        core.store.engine_session(&whole.id).unwrap().as_deref(),
        Some("s0:fork")
    );
    assert!(core.store.pending_handoff(&whole.id).unwrap().is_none());

    let after_r1 = core
        .fork_thread(
            &thread,
            &ForkThread {
                run_id: Some(r1.clone()),
                title: None,
                side: false,
                before: false,
            },
            "tester",
        )
        .await
        .unwrap();
    assert_eq!(
        core.store.engine_session(&after_r1.id).unwrap().as_deref(),
        Some("s0:fork@t1")
    );

    let before_r2 = core
        .fork_thread(
            &thread,
            &ForkThread {
                run_id: Some(r2.clone()),
                title: None,
                side: false,
                before: true,
            },
            "tester",
        )
        .await
        .unwrap();
    assert_eq!(
        core.store.engine_session(&before_r2.id).unwrap().as_deref(),
        Some("s0:fork@t1")
    );

    // Fork before the very first run cannot use a native turn cut -> handoff fallback.
    let before_r1 = core
        .fork_thread(
            &thread,
            &ForkThread {
                run_id: Some(r1.clone()),
                title: None,
                side: false,
                before: true,
            },
            "tester",
        )
        .await
        .unwrap();
    assert!(core.store.engine_session(&before_r1.id).unwrap().is_none());
    assert!(core.store.pending_handoff(&before_r1.id).unwrap().is_some());

    // Double native rewind: s0 -> s0->before-t3 -> s0->before-t3->before-t2.
    let first = core
        .rewind_thread(
            &thread,
            &RewindThread {
                run_id: r3,
                restore_files: false,
            },
            "tester",
        )
        .await
        .unwrap();
    assert_eq!(first.mode, RewindMode::Native);
    let second = core
        .rewind_thread(
            &thread,
            &RewindThread {
                run_id: r2,
                restore_files: false,
            },
            "tester",
        )
        .await
        .unwrap();
    assert_eq!(second.mode, RewindMode::Native);
    assert_eq!(
        core.store.engine_session(&thread).unwrap().as_deref(),
        Some("s0->before-t3->before-t2")
    );
}

#[tokio::test]
async fn fork_fallback_bring_back_and_side_chat_context_record_structured_handoffs() {
    use crate::store::{NewThread, Store};
    use orbyn_contracts::{ContextHandoffStrategy, ForkThread};

    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    seed(&repo);
    let core = open_core(&dir);
    core.engines
        .register(Arc::new(MovingSessionDriver { fail_fork: true }));
    let parent = project_and_thread(&core, &repo, "moving");

    let _r1 = ran(
        &core.store,
        &parent,
        "parent-only-history",
        "s0",
        Some("t1"),
    );

    // Fallback fork (native fork refused) writes both legacy threads.handoff and structured ledger.
    let fork = core
        .fork_thread(
            &parent,
            &ForkThread {
                run_id: None,
                title: None,
                side: false,
                before: false,
            },
            "tester",
        )
        .await
        .unwrap();
    assert!(core.store.pending_handoff(&fork.id).unwrap().is_some());
    let fork_handoff = core
        .store
        .latest_ready_context_handoff(&fork.id)
        .unwrap()
        .expect("structured fork handoff");
    assert_eq!(
        fork_handoff.strategy,
        ContextHandoffStrategy::FullThreadSummary
    );
    assert!(fork_handoff.summary_text.contains("parent-only-history"));

    // Empty fork returns accurate wording before any fork delta runs are added.
    let empty_err = core.bring_back(&fork.id, "tester").unwrap_err();
    assert!(
        empty_err.to_string().contains("forked thread"),
        "unexpected empty fork error: {empty_err}"
    );

    // Run delta work on fork and bring it back into parent without repeating parent history.
    ran(&core.store, &fork.id, "fork-only-delta", "s1", None);
    core.bring_back(&fork.id, "tester").unwrap();
    let parent_delta = core
        .store
        .latest_ready_context_handoff(&parent)
        .unwrap()
        .expect("fork delta summary on parent");
    assert_eq!(
        parent_delta.strategy,
        ContextHandoffStrategy::ForkDeltaSummary
    );
    assert!(parent_delta.summary_text.contains("fork-only-delta"));
    assert!(!parent_delta.summary_text.contains("parent-only-history"));
    let legacy_parent_handoff = core.store.pending_handoff(&parent).unwrap().unwrap();
    assert!(legacy_parent_handoff.contains("From a forked thread:"));
    assert!(legacy_parent_handoff.contains("fork-only-delta"));

    // Side chat initialization and bring-back compatibility.
    let parent_thread = core.store.thread(&parent).unwrap();
    let side = core
        .store
        .create_thread(NewThread {
            project_id: parent_thread.project_id,
            title: "Side".into(),
            engine: parent_thread.engine,
            model: None,
            cwd: parent_thread.cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(parent.clone()),
            relation: Some("side".into()),
            scratch: false,
        })
        .unwrap();
    let side_ctx = core
        .initialize_side_chat_context(&parent, &side.id)
        .unwrap();
    assert_eq!(side_ctx.strategy, ContextHandoffStrategy::SideChatContext);
    assert!(side_ctx.summary_text.chars().count() <= Store::SIDE_CHAT_FRAMING_MAX_CHARS);
    assert!(side_ctx.summary_text.contains("orbyn_thread_read"));
    assert_eq!(
        core.store
            .latest_ready_context_handoff(&side.id)
            .unwrap()
            .as_ref(),
        Some(&side_ctx)
    );
    assert_eq!(
        core.store.pending_handoff(&side.id).unwrap().as_deref(),
        Some(side_ctx.summary_text.as_str())
    );

    ran(&core.store, &side.id, "side-only-note", "s2", None);
    core.bring_back(&side.id, "tester").unwrap();
    let after_side = core.store.pending_handoff(&parent).unwrap().unwrap();
    assert!(after_side.contains("From a side chat:"));
    assert!(after_side.contains("side-only-note"));
}
