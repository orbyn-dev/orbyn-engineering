use orbyn_contracts::BotSessionState;

use super::super::{BotDrainScheduler, paths_overlap};
use super::item;

#[test]
fn goal_waits_track_the_actual_fifo_slot_and_approval_without_leaking_identifiers() {
    let sched = BotDrainScheduler::new();
    sched
        .enqueue(item(
            "active",
            "private",
            "project",
            "private-bot",
            true,
            vec!["hidden/**"],
            Some("/private"),
        ))
        .unwrap();
    sched.try_acquire("private", "private-bot", 1).unwrap();
    sched.grant_execution("private", "private-bot").unwrap();
    for (task, bot, files, path) in [
        ("blocked", "builder", "hidden/a", "/elsewhere"),
        ("later", "builder", "unrelated", "/elsewhere"),
        ("same", "other", "unrelated", "/private"),
        ("exclusive", "all", "**", "/elsewhere"),
        ("independent", "free", "unrelated", "/public"),
    ] {
        sched
            .enqueue(item(
                task,
                "screen",
                "project",
                bot,
                true,
                vec![files],
                Some(path),
            ))
            .unwrap();
    }
    let reason = |bot: &str, task: &str, limit: u32| {
        let sessions = sched.sessions.lock().unwrap();
        BotDrainScheduler::goal_wait(&sessions, &("screen".into(), bot.into()), task, Some(limit))
    };
    assert_eq!(
        reason("builder", "blocked", 1),
        Some("Waiting for a project worker slot.")
    );
    assert_eq!(
        reason("builder", "blocked", 2),
        Some("Another worker is writing to overlapping files.")
    );
    assert_eq!(
        reason("builder", "later", 2),
        Some("Waiting for earlier tasks on this worker.")
    );
    assert_eq!(
        reason("other", "same", 2),
        Some("Another worker is writing in this worktree.")
    );
    assert_eq!(
        reason("all", "exclusive", 2),
        Some("Waiting for exclusive project write access.")
    );
    assert_eq!(reason("free", "independent", 2), None);
    assert_eq!(reason("builder", "missing", 1), None);
    sched.complete_turn("private", "private-bot").unwrap();
    assert_eq!(reason("builder", "blocked", 1), None);
    sched.try_acquire("screen", "builder", 1).unwrap();
    sched.grant_execution("screen", "builder").unwrap();
    assert_eq!(
        reason("builder", "later", 1),
        Some("Waiting for this worker to finish its current task.")
    );
    sched.mark_waiting_approval("screen", "builder").unwrap();
    assert_eq!(
        reason("builder", "blocked", 1),
        Some("Waiting for approval.")
    );
    sched.approve_waiting_task("screen", "builder").unwrap();
    assert_eq!(reason("builder", "blocked", 1), None);
    sched.pause("screen", "builder").unwrap();
    assert_eq!(
        reason("builder", "later", 1),
        Some("This worker is paused.")
    );
}

#[test]
fn single_write_lease_blocks_overlapping_paths_and_shared_worktree_but_allows_readers() {
    let sched = BotDrainScheduler::new();
    sched
        .enqueue(item(
            "t-1",
            "th-1",
            "proj-1",
            "builder-a",
            true,
            vec!["crates/orbyn-core/src/crew"],
            Some("/wt/builder-a"),
        ))
        .unwrap();
    sched.try_acquire("th-1", "builder-a", 4).unwrap();
    sched.grant_execution("th-1", "builder-a").unwrap();

    // Overlapping subpath writer -> rejected
    sched
        .enqueue(item(
            "t-2",
            "th-1",
            "proj-1",
            "builder-b",
            true,
            vec!["crates/orbyn-core/src/crew/profile.rs"],
            Some("/wt/builder-b"),
        ))
        .unwrap();
    sched.try_acquire("th-1", "builder-b", 4).unwrap();
    let err = sched.grant_execution("th-1", "builder-b").unwrap_err();
    assert!(err.to_string().contains("SingleWriteLease"));

    // Shared worktree writer -> rejected
    sched
        .enqueue(item(
            "t-3",
            "th-1",
            "proj-1",
            "builder-c",
            true,
            vec!["web/src/app.tsx"],
            Some("/wt/builder-a"),
        ))
        .unwrap();
    sched.try_acquire("th-1", "builder-c", 4).unwrap();
    let err = sched.grant_execution("th-1", "builder-c").unwrap_err();
    assert!(err.to_string().contains("SingleWriteLease"));

    // Read-only reviewer bot -> allowed concurrently even on overlapping path!
    sched
        .enqueue(item(
            "t-4",
            "th-1",
            "proj-1",
            "reviewer",
            false,
            vec!["crates/orbyn-core/src/crew/profile.rs"],
            None,
        ))
        .unwrap();
    sched.try_acquire("th-1", "reviewer", 4).unwrap();
    let snap = sched.grant_execution("th-1", "reviewer").unwrap();
    assert_eq!(snap.state, BotSessionState::Executing);
}

#[test]
fn path_normalization_globs_unscoped_paused_leases_rollback_and_resume_cap() {
    // 1. Path normalization edge cases & globs & repo-root
    assert!(paths_overlap("src//a.rs", "src/./sub/../a.rs"));
    assert!(paths_overlap(r"C:\wt\proj", "c:/wt/proj/src"));
    assert!(paths_overlap("crates/crew/**", "crates/crew/profile.rs"));
    assert!(paths_overlap("", "crates/crew/profile.rs"));
    assert!(paths_overlap("./", "crates/crew/profile.rs"));

    let sched = BotDrainScheduler::new();

    // 2. Unscoped writer holds a project-wide write lease
    sched
        .enqueue(item("t-u1", "th-1", "proj-u", "b1", true, vec![], None))
        .unwrap();
    sched.try_acquire("th-1", "b1", 4).unwrap();
    sched.grant_execution("th-1", "b1").unwrap();

    sched
        .enqueue(item("t-u2", "th-1", "proj-u", "b2", true, vec![], None))
        .unwrap();
    sched.try_acquire("th-1", "b2", 4).unwrap();
    let err = sched.grant_execution("th-1", "b2").unwrap_err();
    assert!(err.to_string().contains("SingleWriteLease"));

    // 3. Acquiring rollback: b2 must be rolled back to Queued with t-u2 back at front!
    let snap_b2 = sched.snapshot("th-1", "b2").unwrap();
    assert_eq!(snap_b2.state, BotSessionState::Queued);
    assert_eq!(snap_b2.queued_task_ids, vec!["t-u2"]);

    // 4. Paused writer still holds its write lease!
    sched.pause("th-1", "b1").unwrap();
    sched.try_acquire("th-1", "b2", 4).unwrap();
    assert!(sched.grant_execution("th-1", "b2").is_err());

    // 5. Resume enforces max_parallel_bots slot cap!
    // Enqueue & start a read-only bot taking the 1 slot when max_parallel_bots = 1.
    sched
        .enqueue(item("t-r1", "th-1", "proj-u", "rev", false, vec![], None))
        .unwrap();
    sched.try_acquire("th-1", "rev", 1).unwrap();
    sched.grant_execution("th-1", "rev").unwrap();
    let err = sched.resume("th-1", "b1", 1).unwrap_err();
    assert!(err.to_string().contains("max_parallel_bots"));
}

#[test]
fn single_write_lease_blocks_unscoped_worktree_writers_and_whole_repo_globs() {
    let sched = BotDrainScheduler::new();

    // 1. Writer A with empty owned_paths and its own worktree still holds a whole-repo lease.
    sched
        .enqueue(item(
            "t-1",
            "th-1",
            "proj-1",
            "build",
            true,
            vec![],
            Some("/repo-wt/crew-bot-build-t1"),
        ))
        .unwrap();
    sched.try_acquire("th-1", "build", 4).unwrap();
    sched.grant_execution("th-1", "build").unwrap();

    // Writer B with empty owned_paths in a DIFFERENT worktree must be blocked.
    sched
        .enqueue(item(
            "t-2",
            "th-2",
            "proj-1",
            "build",
            true,
            vec![],
            Some("/repo-wt/crew-bot-build-t2"),
        ))
        .unwrap();
    sched.try_acquire("th-2", "build", 4).unwrap();
    let err = sched.grant_execution("th-2", "build").unwrap_err();
    assert!(err.to_string().contains("SingleWriteLease"), "{err}");

    // Writer C with scoped owned_paths in a DIFFERENT worktree must also be blocked by A.
    sched
        .enqueue(item(
            "t-3",
            "th-3",
            "proj-1",
            "design",
            true,
            vec!["web/src/**"],
            Some("/repo-wt/crew-bot-design-t3"),
        ))
        .unwrap();
    sched.try_acquire("th-3", "design", 4).unwrap();
    let err = sched.grant_execution("th-3", "design").unwrap_err();
    assert!(err.to_string().contains("SingleWriteLease"), "{err}");

    // Complete Writer A -> Writer C (scoped) can now run.
    sched.complete_turn("th-1", "build").unwrap();
    sched.try_acquire("th-3", "design", 4).unwrap();
    sched.grant_execution("th-3", "design").unwrap();

    // 2. Writer D with `"**"` in a DIFFERENT worktree must be blocked by active scoped Writer C.
    sched
        .enqueue(item(
            "t-4",
            "th-4",
            "proj-1",
            "build",
            true,
            vec!["**"],
            Some("/repo-wt/crew-bot-build-t4"),
        ))
        .unwrap();
    sched.try_acquire("th-4", "build", 4).unwrap();
    let err = sched.grant_execution("th-4", "build").unwrap_err();
    assert!(err.to_string().contains("SingleWriteLease"), "{err}");

    // 3. Disjoint scoped Writer E in a DIFFERENT worktree IS allowed concurrently with C.
    sched
        .enqueue(item(
            "t-5",
            "th-5",
            "proj-1",
            "build",
            true,
            vec!["crates/orbyn-core/**"],
            Some("/repo-wt/crew-bot-build-t5"),
        ))
        .unwrap();
    sched.try_acquire("th-5", "build", 4).unwrap();
    let snap = sched.grant_execution("th-5", "build").unwrap();
    assert_eq!(snap.state, BotSessionState::Executing);
}
