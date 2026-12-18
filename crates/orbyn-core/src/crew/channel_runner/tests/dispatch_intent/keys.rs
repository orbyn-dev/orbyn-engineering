use orbyn_contracts::{BotEffort, CrewBotConfig, CrewBotRole};

use super::{second_bot, test_bot};
use crate::crew::dispatch_intent::{
    CandidateWork, DispatchKeyInputs as KeyInputs, ExistingPhase, ExistingWork,
    dispatch_intent_key, overlap_warnings,
};

#[test]
fn dispatch_keys_distinguish_revision_work_scope_inputs_and_attempt_identity() {
    let builder = test_bot(BotEffort::Default);
    let reviewer = second_bot("reviewer", CrewBotRole::Reviewer);
    let isolated = CrewBotConfig {
        worktree_isolated: true,
        ..builder.clone()
    };
    let base = |bot: &CrewBotConfig,
                prompt: &str,
                paths: &[String],
                parallel: bool,
                target: Option<&str>,
                step: Option<&str>,
                revision: Option<&str>,
                run: &str,
                key: Option<&str>| {
        dispatch_intent_key(&KeyInputs {
            project_id: "proj-1",
            thread_id: "th-1",
            goal_id: step.map(|_| "goal-1"),
            goal_revision: revision,
            step_id: step,
            bot,
            prompt,
            owned_paths: paths,
            parallel,
            target_repo: target,
            history_run_ids: &[],
            run_id: run,
            dispatch_key: key,
        })
    };
    let paths = vec!["src/z.rs".to_owned(), "src/a.rs".to_owned()];
    let base_key = base(
        &builder, "work", &paths, false, None, None, None, "run-1", None,
    );
    assert_eq!(base_key.len(), 64);
    let mut reversed = paths.clone();
    reversed.reverse();
    assert_eq!(
        base_key,
        base(
            &builder, "work", &reversed, false, None, None, None, "run-1", None
        )
    );
    assert_ne!(
        base_key,
        base(
            &builder,
            "work",
            &paths,
            false,
            None,
            None,
            None,
            "run-1",
            Some("key-a")
        )
    );
    assert_ne!(
        base_key,
        base(
            &builder, "work", &paths, false, None, None, None, "run-2", None
        )
    );
    assert_ne!(
        base_key,
        base(
            &builder,
            "other work",
            &paths,
            false,
            None,
            None,
            None,
            "run-1",
            None
        )
    );
    assert_ne!(
        base_key,
        base(
            &builder,
            "work",
            &paths,
            false,
            None,
            None,
            Some("rev-a"),
            "run-1",
            None
        )
    );
    assert_ne!(
        base(
            &builder,
            "work",
            &paths,
            false,
            None,
            Some("work"),
            Some("rev-a"),
            "run-1",
            None
        ),
        base(
            &builder,
            "work",
            &paths,
            false,
            None,
            Some("review"),
            Some("rev-a"),
            "run-1",
            None
        )
    );
    assert_ne!(
        base(
            &builder, "work", &paths, false, None, None, None, "run-1", None
        ),
        base(
            &reviewer, "work", &paths, false, None, None, None, "run-1", None
        )
    );
    assert_ne!(
        base_key,
        base(
            &builder,
            "work",
            &paths,
            false,
            Some("repo-a"),
            None,
            None,
            "run-1",
            None
        )
    );
    assert_ne!(
        base(
            &builder, "work", &paths, false, None, None, None, "run-1", None
        ),
        base(
            &builder, "work", &paths, true, None, None, None, "run-1", None
        )
    );
    assert_ne!(
        base(
            &builder, "work", &paths, false, None, None, None, "run-1", None
        ),
        base(
            &isolated, "work", &paths, false, None, None, None, "run-1", None
        )
    );
    let a = base(
        &builder,
        "work",
        &paths,
        false,
        None,
        None,
        None,
        "run-1",
        Some("same"),
    );
    let b = base(
        &builder,
        "work",
        &paths,
        false,
        None,
        None,
        None,
        "run-2",
        Some("same"),
    );
    assert_eq!(a, b, "explicit key is the attempt identity");
}

#[test]
fn advisory_overlap_warnings_are_closed_and_never_block() {
    let builder = test_bot(BotEffort::Default);
    let existing = |task: &str,
                    bot: &str,
                    prompt: &str,
                    paths: &[&str],
                    phase: ExistingPhase,
                    worktree: Option<&str>,
                    target: Option<&str>| ExistingWork {
        task_id: task.into(),
        thread_id: "th-1".into(),
        bot_id: bot.into(),
        prompt: prompt.into(),
        owned_paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        worktree_path: worktree.map(str::to_owned),
        target_repo: target.map(str::to_owned),
        is_writer: true,
        parallel: false,
        phase,
    };
    let candidate = CandidateWork::new(
        "th-1",
        &builder,
        "Add keyboard check for settings dialog",
        &["src/a.rs".into()],
        None,
        false,
    );

    let overlap = overlap_warnings(
        &candidate,
        &[existing(
            "t1",
            "builder",
            "other",
            &["src/a.rs"],
            ExistingPhase::Active,
            None,
            None,
        )],
    );
    assert!(overlap.contains(&"overlapping_owned_paths"), "{overlap:?}");
    assert!(overlap.contains(&"same_bot_active"), "{overlap:?}");
    assert!(!overlap.contains(&"fuzzy_similar"));

    let paused = overlap_warnings(
        &candidate,
        &[existing(
            "t1",
            "builder",
            "other",
            &["src/a.rs"],
            ExistingPhase::Paused,
            None,
            None,
        )],
    );
    assert!(paused.contains(&"same_bot_paused"), "{paused:?}");
    assert!(!paused.contains(&"fuzzy_similar"));

    let worktree = overlap_warnings(
        &candidate,
        &[existing(
            "t1",
            "other-bot",
            "unrelated words",
            &["src/b.rs"],
            ExistingPhase::Active,
            None,
            None,
        )],
    );
    assert_eq!(worktree, vec!["same_worktree"]);

    let fuzzy_candidate = CandidateWork::new(
        "th-1",
        &test_bot(BotEffort::Default),
        "Add keyboard check for settings dialog now",
        &[],
        None,
        false,
    );
    let fuzzy = overlap_warnings(
        &fuzzy_candidate,
        &[existing(
            "t1",
            "other-bot",
            "Add keyboard check for settings dialog now",
            &[],
            ExistingPhase::Active,
            None,
            None,
        )],
    );
    assert_eq!(fuzzy, vec!["fuzzy_similar"]);

    let unscoped = CandidateWork::new("th-1", &builder, "whole tree", &["**".into()], None, false);
    let project = overlap_warnings(
        &unscoped,
        &[existing(
            "t1",
            "other-bot",
            "other",
            &["src/b.rs"],
            ExistingPhase::Active,
            None,
            None,
        )],
    );
    assert!(project.contains(&"project_write_lease"), "{project:?}");

    let nested = CandidateWork::new(
        "th-1",
        &builder,
        "work",
        &["src/a.rs".into()],
        Some("repo-b"),
        false,
    );
    let distinct = overlap_warnings(
        &nested,
        &[existing(
            "t1",
            "other-bot",
            "other",
            &["src/a.rs"],
            ExistingPhase::Active,
            None,
            Some("repo-a"),
        )],
    );
    assert!(
        distinct.is_empty(),
        "distinct target repos must not warn: {distinct:?}"
    );

    let parallel = CandidateWork::new(
        "th-1",
        &builder,
        "parallel",
        &["src/a.rs".into()],
        None,
        true,
    );
    let parallel_warnings = overlap_warnings(
        &parallel,
        &[existing(
            "t1",
            "other-bot",
            "unrelated",
            &["src/b.rs"],
            ExistingPhase::Active,
            None,
            None,
        )],
    );
    assert!(
        !parallel_warnings.contains(&"same_worktree"),
        "{parallel_warnings:?}"
    );

    let reader = CandidateWork::new(
        "th-1",
        &test_bot(BotEffort::Default),
        "read only",
        &[],
        None,
        false,
    );
    assert!(!reader.is_writer);
    assert!(
        overlap_warnings(
            &reader,
            &[existing(
                "t1",
                "other-bot",
                "unrelated",
                &["src/b.rs"],
                ExistingPhase::Active,
                None,
                None
            )]
        )
        .is_empty()
    );
}
