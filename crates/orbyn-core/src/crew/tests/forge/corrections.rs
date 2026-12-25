//! Corrective forge tasks with owned Git repositories, fake engines and fake forge receipts.
use crate::crew::tests::forge::merge::{NOW, Setup, fake, setup, setup_world};
use crate::crew::tests::forge::merge_queue::{gitq, passed};
use crate::crew::tests::review::support::commit_all;
use crate::crew::tests::support::harness::{Turn, report};
use crate::crew::{MergeTarget, ReviewAnswer};
use crate::source_control::forge::with_crew_fixture;
use crate::store::{AutopilotEvent, ForgePhase};
use crate::testing::run_git;
use serde_json::json;
use std::sync::Arc;

/// The lane row called `lane` in a review answer, found by name: the answer lists its lanes in start order, so a
/// place in the list is not the lane the test asked for.
fn lane_row<'a>(answer: &'a serde_json::Value, lane: &str) -> &'a serde_json::Value {
    answer["lanes"]
        .as_array()
        .expect("the review answer lists its lanes")
        .iter()
        .find(|row| row["lane"].as_str() == Some(lane))
        .unwrap_or_else(|| panic!("the review answer has the {lane} lane"))
}

/// The one audit event of `kind` on a task, found by the kind it names: the store records it once, so the test
/// never reads its place in the task's list.
fn one_event<'a>(events: &'a [AutopilotEvent], kind: &str) -> &'a AutopilotEvent {
    let mut matching = events.iter().filter(|event| event.kind == kind);
    let event = matching
        .next()
        .unwrap_or_else(|| panic!("no {kind} audit event: {events:?}"));
    assert!(
        matching.next().is_none(),
        "more than one {kind} audit event: {events:?}"
    );
    event
}

#[tokio::test]
async fn a_person_can_prepare_a_distinct_core_correction_without_moving_their_checkout() {
    let s = setup().await;
    let (state, fixture) = fake(&s).await;
    with_crew_fixture(fixture, async {
        s.w.core
            .crew_queue_forge_merge(&s.task, &s.target, NOW)
            .await
            .unwrap();
        s.w.core
            .crew_process_forge_merges(&s.target, NOW)
            .await
            .unwrap();
        let original = s.w.core.store.crew_merge(&s.task).unwrap().unwrap();
        let checkout = gitq(&s.w.repo, &["rev-parse", "HEAD"]).await;
        let branch = gitq(&s.w.repo, &["rev-parse", &s.target.branch]).await;
        let before =
            s.w.core
                .store
                .crew_work_tasks(&s.w.lead, 100)
                .unwrap()
                .len();
        assert_eq!(state.lock().unwrap().creates, 1);

        s.w.core
            .crew_answer_review(&s.task, ReviewAnswer::Revert(None), &s.target, NOW + 1)
            .await
            .unwrap();

        let tasks = s.w.core.store.crew_work_tasks(&s.w.lead, 100).unwrap();
        assert_eq!(tasks.len(), before + 1);
        let correction = tasks.iter().find(|task| task.id != s.task).unwrap();
        assert_eq!(correction.state, "passed");
        assert!(
            s.w.core
                .store
                .crew_route_decisions(&correction.id)
                .unwrap()
                .is_empty()
        );
        assert!(
            s.w.core
                .store
                .crew_run(&correction.id)
                .unwrap()
                .unwrap()
                .worker_thread_id
                .is_none()
        );
        let current = s.w.core.store.crew_merge(&s.task).unwrap().unwrap();
        assert_eq!(current.merge_commit, original.merge_commit);
        assert_ne!(current.review_state, "reverted");
        assert_eq!(gitq(&s.w.repo, &["rev-parse", "HEAD"]).await, checkout);
        assert_eq!(
            gitq(&s.w.repo, &["rev-parse", &s.target.branch]).await,
            branch
        );
        s.w.core
            .crew_answer_review(&s.task, ReviewAnswer::Revert(None), &s.target, NOW + 2)
            .await
            .unwrap();
        assert_eq!(
            s.w.core
                .store
                .crew_work_tasks(&s.w.lead, 100)
                .unwrap()
                .len(),
            tasks.len()
        );
        // The request is audited once, by the person, naming exactly the commit that will be pushed.
        let stored =
            s.w.core
                .store
                .crew_forge_correction(&s.task)
                .unwrap()
                .unwrap();
        let events = s.w.core.store.crew_autopilot_events(&s.task).unwrap();
        let body = &one_event(&events, "correction_requested").body;
        assert_eq!(body["actor"], "person");
        assert_eq!(body["parent"], s.task.as_str());
        assert_eq!(body["parent_commit"], original.merge_commit.as_str());
        assert_eq!(body["base"], stored.base.as_str());
        assert_eq!(body["candidate"], stored.candidate.as_str());
        assert_eq!(body["tree"], stored.tree.as_str());
    })
    .await;
}

#[tokio::test]
async fn a_revert_reason_is_stored_only_once_its_correction_is_queued() {
    let s = setup().await;
    let (_, fixture) = fake(&s).await;
    with_crew_fixture(fixture, async {
        s.w.core
            .crew_queue_forge_merge(&s.task, &s.target, NOW)
            .await
            .unwrap();
        s.w.core
            .crew_process_forge_merges(&s.target, NOW)
            .await
            .unwrap();
        let reason = || {
            s.w.core
                .store
                .crew_merge(&s.task)
                .unwrap()
                .unwrap()
                .reverted_reason
        };
        // Preparation fails (the target moved): no correction exists and no reason is kept.
        let moved = MergeTarget {
            branch: "elsewhere".into(),
            ..s.target.clone()
        };
        s.w.core
            .crew_answer_review(
                &s.task,
                ReviewAnswer::Revert(Some("too risky".into())),
                &moved,
                NOW + 1,
            )
            .await
            .unwrap_err();
        assert_eq!(reason(), None);
        // A queued correction keeps the reason it was requested with.
        s.w.core
            .crew_answer_review(
                &s.task,
                ReviewAnswer::Revert(Some("login broke".into())),
                &s.target,
                NOW + 2,
            )
            .await
            .unwrap();
        assert_eq!(reason().as_deref(), Some("login broke"));
        // A later request reuses that correction; its own reason (or none) replaces the old one.
        s.w.core
            .crew_answer_review(&s.task, ReviewAnswer::Revert(None), &s.target, NOW + 3)
            .await
            .unwrap();
        assert_eq!(reason(), None);
    })
    .await;
}

#[tokio::test]
async fn a_core_correction_earns_its_review_gate_and_reconciles_one_published_pr() {
    let w = crate::crew::tests::support::harness::world_forge_review(Arc::new(|turn, repo| {
        if turn == 0 {
            std::fs::write(repo.join("src/feature.txt"), "feature to revert\n").unwrap();
            commit_all(repo, "feature");
            Turn::Report(report("done"))
        } else {
            crate::crew::tests::review::support::reviewed(vec![])
        }
    }))
    .await;
    let s = setup_world(r#"{"checks":[{"run":"echo repository-check"}]}"#, w).await;
    let (state, fixture) = fake(&s).await;
    with_crew_fixture(fixture, async {
        s.w.core
            .crew_queue_forge_merge(&s.task, &s.target, NOW)
            .await
            .unwrap();
        s.w.core
            .crew_process_forge_merges(&s.target, NOW)
            .await
            .unwrap();
        let original = s.w.core.store.crew_merge(&s.task).unwrap().unwrap();
        let checkout = gitq(&s.w.repo, &["rev-parse", "HEAD"]).await;
        let target = MergeTarget {
            repo: s.target.repo.clone(),
            branch: s.target.branch.clone(),
            owed: None,
        };
        let pending =
            s.w.core
                .autopilot_answer(
                    &s.task,
                    &orbyn_contracts::AutopilotAnswerBody {
                        merge_commit: original.merge_commit.clone(),
                        text: None,
                        reason: None,
                        scope: None,
                    },
                    crate::crew::Answering::Revert,
                    NOW + 1,
                )
                .await
                .unwrap();
        assert_ne!(pending.review_state, "reverted");
        assert!(pending.revert_commit.is_none());
        let correction =
            s.w.core
                .store
                .crew_forge_correction(&s.task)
                .unwrap()
                .unwrap();
        assert_eq!(pending.candidate.as_deref(), Some(correction.candidate.as_str()));
        assert_eq!(pending.base.as_deref(), Some(correction.base.as_str()));
        let gate_before =
            s.w.core
                .store
                .merge_entry(&correction.task_id)
                .unwrap()
                .unwrap();
        assert!(
            s.w.core
                .forge_review_precondition(&gate_before, &target)
                .await
                .unwrap()
                .unwrap()
                .contains("correctness")
        );
        let (review, error) =
            s.w.lead(
                "crew_review",
                json!({"task":correction.task_id,"lanes":["correctness"]}),
            )
            .await;
        assert!(!error, "{review}");
        let reviewer = lane_row(&review, "correctness")["task"]
            .as_str()
            .expect("the normal reviewer starts");
        s.w.until_state(reviewer, "passed").await;
        let worker = s.w.core.store.crew_run(reviewer).unwrap().unwrap();
        assert_eq!(
            std::fs::canonicalize(worker.worktree.unwrap()).unwrap(),
            std::fs::canonicalize(&correction.checkout).unwrap()
        );
        assert_eq!(
            s.w.core.store.thread(&s.w.lead).unwrap().cwd,
            s.w.repo.to_string_lossy()
        );
        assert_eq!(gitq(&s.w.repo, &["rev-parse", "HEAD"]).await, checkout);
        s.w.until("the corrective lane Gate passes", |w| {
            w.core
                .review_lane_gate(&correction.task_id, "correctness", &correction.candidate)
                .unwrap()
                .is_some_and(|gate| gate.decision == orbyn_contracts::GateDecision::Pass)
        })
        .await;
        let intent =
            s.w.core
                .store
                .crew_forge_merge(&correction.task_id)
                .unwrap()
                .unwrap();
        {
            let mut remote = state.lock().unwrap();
            remote.base = correction.base.clone();
            remote.head = correction.candidate.clone();
            remote.source = intent.source.clone();
            remote.merged = None;
            remote.published = false;
            remote.pending = true;
            remote.unknown_create = true;
        }
        assert!(
            s.w.core
                .crew_process_forge_merges(&target, NOW + 2)
                .await
                .is_err()
        );
        assert_eq!(
            state.lock().unwrap().creates,
            2,
            "one original PR and one corrective PR"
        );
        // The forge text is fixed by code and names the original PR; no agent text and no mention.
        let create = state.lock().unwrap().create_args.clone();
        // A flag's value is the next argument: the pair read is the command line's own order, not a fixture's.
        let title = create
            .windows(2)
            .find(|pair| pair[0] == "--title")
            .map(|pair| pair[1].clone())
            .unwrap();
        assert_eq!(title, format!("Revert crew merge {}", &original.merge_commit[..12]));
        let text = create
            .windows(2)
            .find(|pair| pair[0] == "--body")
            .map(|pair| pair[1].clone())
            .unwrap();
        assert!(text.contains("#7"), "{text}");
        assert!(!title.contains('@') && !text.contains('@'), "{text}");
        s.w.core
            .crew_process_forge_merges(&target, NOW + 3)
            .await
            .unwrap();
        assert_eq!(
            state.lock().unwrap().creates,
            2,
            "unknown publication reconciles instead of creating twice"
        );
        assert_ne!(
            s.w.core
                .store
                .crew_merge(&s.task)
                .unwrap()
                .unwrap()
                .review_state,
            "reverted"
        );
        {
            let mut remote = state.lock().unwrap();
            remote.pending = false;
            remote.unknown_merge = true;
        }
        // The person's route sends the merge request; startup afterwards only reads the unknown reply.
        // The fixture's reply to the merge request is lost, so this pass errors after the request was sent.
        let _ = s.w.core.crew_process_forge_merges(&target, NOW + 4).await;
        s.w.core
            .run_crew_merge_watch(tokio_util::sync::CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(
            state.lock().unwrap().merges,
            2,
            "one merge request per original/corrective PR despite an unknown reply"
        );
        let reverted = s.w.core.store.crew_merge(&s.task).unwrap().unwrap();
        assert_eq!(reverted.review_state, "reverted");
        assert_eq!(reverted.reverted_commit, state.lock().unwrap().merged);
        // Crash after the corrective merge record, before projecting the original parent.
        {
            let conn = s.w.core.store.writer_for_test();
            conn.execute(
                "UPDATE crew_forge_corrections SET completed_commit=NULL WHERE task_id=?1",
                [&correction.task_id],
            )
            .unwrap();
            conn.execute(
                "UPDATE crew_merges SET review_state='waiting',reverted_commit=NULL WHERE task_id=?1",
                [&s.task],
            )
            .unwrap();
            conn.execute(
                "DELETE FROM crew_autopilot_events WHERE task_id=?1 AND kind='reverted'",
                [&s.task],
            )
            .unwrap();

        }
        let merge_owner=s.w.core.crew.merges.lock().await;
        let mut recovery=Box::pin(s.w.core.resume_forge_corrections(NOW+5));
        tokio::select! {
            biased;
            result=&mut recovery=>panic!("startup projection must wait for the area/merge owner: {result:?}"),
            _=tokio::task::yield_now()=>{}
        }
        assert_eq!(s.w.core.store.crew_merge(&s.task).unwrap().unwrap().review_state,"waiting");
        drop(merge_owner);
        recovery.await.unwrap();
        assert_eq!(
            s.w.core
                .store
                .crew_merge(&s.task)
                .unwrap()
                .unwrap()
                .review_state,
            "reverted"
        );
        assert!(
            s.w.core
                .store
                .crew_pending_corrections()
                .unwrap()
                .is_empty()
        );

        // Crash after parent projection, with area projection unavailable. Completion must remain pending.
        {
            let conn = s.w.core.store.writer_for_test();
            conn.execute(
                "UPDATE crew_forge_corrections SET completed_commit=NULL WHERE task_id=?1",
                [&correction.task_id],
            )
            .unwrap();
            conn.execute(
                "DELETE FROM crew_autopilot_events WHERE task_id=?1 AND kind='reverted'",
                [&s.task],
            )
            .unwrap();
            conn.execute_batch("ALTER TABLE crew_area_modes RENAME TO correction_held_area_modes")
                .unwrap();

        }
        s.w.core
            .run_crew_merge_watch(tokio_util::sync::CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(s.w.core.store.crew_pending_corrections().unwrap().len(), 1);
        s.w.core
            .store
            .writer_for_test()
            .execute_batch("ALTER TABLE correction_held_area_modes RENAME TO crew_area_modes")
            .unwrap();
        s.w.core
            .run_crew_merge_watch(tokio_util::sync::CancellationToken::new())
            .await
            .unwrap();
        s.w.core
            .run_crew_merge_watch(tokio_util::sync::CancellationToken::new())
            .await
            .unwrap();
        assert!(
            s.w.core
                .store
                .crew_pending_corrections()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            s.w.core
                .store
                .crew_autopilot_events(&s.task)
                .unwrap()
                .iter()
                .filter(|event| event.kind == "reverted")
                .count(),
            1
        );

        assert_eq!(state.lock().unwrap().creates, 2);
        assert!(
            s.w.core
                .store
                .crew_route_decisions(&correction.task_id)
                .unwrap()
                .is_empty()
        );
        // Complete and unread: the checkout and the object reference are gone, the person's checkout is untouched.
        assert!(!std::path::Path::new(&correction.checkout).exists());
        let kept = crate::source_control::git::git(
            &s.w.repo,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/orbyn/corrections/{}", &correction.task_id[7..]),
            ],
        )
        .await;
        assert!(kept.is_err(), "the correction reference is removed");
        assert_eq!(gitq(&s.w.repo, &["rev-parse", "HEAD"]).await, checkout);
    })
    .await;
}

#[tokio::test]
async fn a_core_correction_refuses_a_dirty_or_retargeted_review_checkout() {
    let s = setup().await;
    let (_, fixture) = fake(&s).await;
    with_crew_fixture(fixture, async {
        s.w.core
            .crew_queue_forge_merge(&s.task, &s.target, NOW)
            .await
            .unwrap();
        s.w.core
            .crew_process_forge_merges(&s.target, NOW)
            .await
            .unwrap();
        s.w.core
            .crew_answer_review(&s.task, ReviewAnswer::Revert(None), &s.target, NOW + 1)
            .await
            .unwrap();
        let correction =
            s.w.core
                .store
                .crew_forge_correction(&s.task)
                .unwrap()
                .unwrap();
        let owner = s.w.core.store.thread(&s.w.lead).unwrap();
        std::fs::write(
            std::path::Path::new(&correction.checkout).join("src/foreign.txt"),
            "new work",
        )
        .unwrap();
        assert!(
            s.w.core
                .correction_review_thread(&owner, &correction.task_id)
                .await
                .is_err()
        );
        std::fs::remove_file(std::path::Path::new(&correction.checkout).join("src/foreign.txt"))
            .unwrap();
        run_git(
            std::path::Path::new(&correction.checkout),
            &["checkout", "--detach", "-q", &correction.base],
        );
        assert!(
            s.w.core
                .correction_review_thread(&owner, &correction.task_id)
                .await
                .is_err()
        );
        assert_eq!(s.w.core.store.thread(&s.w.lead).unwrap().cwd, owner.cwd);
    })
    .await;
}

#[tokio::test]
async fn a_core_correction_resumes_the_same_binding_after_interrupted_task_admission() {
    let s = setup().await;
    let (state, fixture) = fake(&s).await;
    with_crew_fixture(fixture, async {
        s.w.core
            .crew_queue_forge_merge(&s.task, &s.target, NOW)
            .await
            .unwrap();
        s.w.core
            .crew_process_forge_merges(&s.target, NOW)
            .await
            .unwrap();
        s.w.core
            .crew_answer_review(&s.task, ReviewAnswer::Revert(None), &s.target, NOW + 1)
            .await
            .unwrap();
        let correction =
            s.w.core
                .store
                .crew_forge_correction(&s.task)
                .unwrap()
                .unwrap();
        // Model the interruption after immutable binding and checkout but before task admission.
        s.w.core
            .store
            .writer_for_test()
            .execute("DELETE FROM crew_tasks WHERE id=?1", [&correction.task_id])
            .unwrap();
        s.w.core
            .crew_answer_review(&s.task, ReviewAnswer::Revert(None), &s.target, NOW + 2)
            .await
            .unwrap();
        let recovered =
            s.w.core
                .store
                .crew_forge_correction(&s.task)
                .unwrap()
                .unwrap();
        assert_eq!(recovered, correction);
        assert_eq!(
            s.w.core
                .store
                .crew_task(&correction.task_id)
                .unwrap()
                .unwrap()
                .state,
            "passed"
        );
        assert_eq!(
            state.lock().unwrap().creates,
            1,
            "task recovery itself publishes nothing"
        );
        s.w.core
            .store
            .writer_for_test()
            .execute(
                "DELETE FROM crew_merge_queue WHERE task_id=?1",
                [&correction.task_id],
            )
            .unwrap();
        assert!(
            s.w.core
                .store
                .crew_forge_merge(&correction.task_id)
                .unwrap()
                .is_some()
        );
        assert!(
            s.w.core
                .store
                .crew_task(&correction.task_id)
                .unwrap()
                .is_some()
        );
        s.w.core
            .crew_answer_review(&s.task, ReviewAnswer::Revert(None), &s.target, NOW + 3)
            .await
            .unwrap();
        assert_eq!(
            s.w.core
                .store
                .merge_entry(&correction.task_id)
                .unwrap()
                .unwrap()
                .candidate,
            correction.candidate
        );
        assert_eq!(state.lock().unwrap().creates, 1);
    })
    .await;
}

/// A previously accepted forge merge whose trusted check now reproduces a regression on the forge's main.
/// The watch is tested independently of the merge admission that normally rejects it.
async fn seed_broken_forge_merge(
    s: &Setup,
    state: &Arc<std::sync::Mutex<crate::crew::tests::forge::merge::RemoteState>>,
) {
    // Seed a previously accepted forge merge whose trusted check now reproduces a regression.
    // The watch is being tested independently of the merge admission that normally rejects it.
    let entry =
        s.w.core
            .crew_queue_forge_merge(&s.task, &s.target, NOW)
            .await
            .unwrap();
    let mut intent = s.w.core.store.crew_forge_merge(&s.task).unwrap().unwrap();
    // The candidate's tree with the rules the repository holds at the merge's base: a merge keeps the repository's own
    // checks, and a rollback to the base then touches only what the merge changed.
    let rules = gitq(
        &s.w.repo,
        &["rev-parse", &format!("{}:.orbyn/crew.json", intent.base)],
    )
    .await;
    let tree = tree_with_rules(s, &entry.candidate, &rules);
    let merge = gitq(
        &s.w.repo,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit-tree",
            &tree,
            "-p",
            &intent.base,
            "-p",
            &entry.candidate,
            "-m",
            "accepted merge fixture",
        ],
    )
    .await;
    run_git(
        s.remote.path(),
        &["fetch", "-q", &s.w.repo.to_string_lossy(), &merge],
    );
    run_git(
        s.remote.path(),
        &[
            "update-ref",
            &format!("refs/heads/{}", s.target.branch),
            &merge,
        ],
    );
    intent.combined = Some(merge.clone());
    intent.pull = Some(7);
    intent.merge_commit = Some(merge.clone());
    intent.evidence =
        s.w.core
            .store
            .crew_evidence(&s.task)
            .unwrap()
            .iter()
            .map(|e| e.id.as_str().to_owned())
            .collect();
    // Observe the normal forward-only store transition sequence.
    for phase in [
        ForgePhase::Publishing,
        ForgePhase::AwaitingCi,
        ForgePhase::MergeRequested,
        ForgePhase::Merged,
    ] {
        intent.phase = phase;
        if phase == ForgePhase::MergeRequested {
            intent.merge_sent = true;
        }
        s.w.core.store.save_crew_forge_merge(&mut intent).unwrap();
    }
    s.w.core
        .store
        .add_crew_merge(&crate::store::MergeRecord {
            id: 0,
            task_id: s.task.clone(),
            crew_id: entry.crew_id.clone(),
            repo: entry.repo.clone(),
            branch: entry.branch.clone(),
            before_commit: intent.base.clone(),
            merge_commit: merge.clone(),
            candidate: entry.candidate.clone(),
            risk: entry.risk.clone(),
            reasons: entry.reasons.clone(),
            areas: entry.areas.clone(),
            engine: entry.engine.clone(),
            mode: entry.mode.clone(),
            files: entry.files,
            lines: entry.lines,
            proof: json!({"fixture":"previously accepted merge"}),
            not_verified: json!([]),
            merged_unix: NOW,
            due_unix: None,
            review_state: "waiting".into(),
            comment: None,
            watch: "unknown".into(),
            reverted_commit: None,
            reverted_reason: None,
            needs_person: None,
        })
        .unwrap();
    state.lock().unwrap().merged = Some(merge);
}

async fn broken_world() -> Setup {
    let w = crate::crew::tests::support::harness::world_forge_review(Arc::new(|turn, repo| {
        if turn == 0 {
            std::fs::write(repo.join("src/feature.txt"), "regression\n").unwrap();
            commit_all(repo, "regression");
            Turn::Report(report("done"))
        } else {
            crate::crew::tests::review::support::reviewed(vec![])
        }
    }))
    .await;
    let good = gitq(&w.repo, &["rev-parse", "HEAD"]).await;
    // The task starts under a check it passes: a task that writes inherits the repository's checks (issue #795), so a
    // check that rejected the regression would fail the task itself. The stricter rules arrive on the forge's branch
    // after the task passed, as a commit on the commit the task started from, which is the base the merge is watched
    // from. The accepted merge is the fixture of a regression the repository's check can now see.
    let s = setup_world(r#"{"checks":[{"run":"echo repository-check"}]}"#, w).await;
    // No quote characters: the check runs under `cmd /C` on Windows, where `'` is a literal and a `"` is re-escaped.
    let rules =
        json!({"checks":[{"run":format!("git diff --exit-code {good} HEAD -- . :!.orbyn")}]});
    let started_from = gitq(
        s.remote.path(),
        &["rev-parse", &format!("refs/heads/{}", s.target.branch)],
    )
    .await;
    let file = s.remote.path().join("strict.json");
    std::fs::write(&file, rules.to_string()).unwrap();
    let blob = git_plumbing(&s, &["hash-object", "-w", &file.to_string_lossy()], None);
    let tree = tree_with_rules(&s, &started_from, &blob);
    let strict = git_plumbing(
        &s,
        &[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit-tree",
            &tree,
            "-p",
            &started_from,
            "-m",
            "stricter repository checks",
        ],
        None,
    );
    run_git(
        &s.w.repo,
        &[
            "push",
            "-q",
            "origin",
            &format!("{strict}:refs/heads/{}", s.target.branch),
        ],
    );
    s
}

/// Runs plumbing in the repository, on a throwaway index when one is given so the checkout's own index is untouched.
fn git_plumbing(s: &Setup, args: &[&str], index: Option<&std::path::Path>) -> String {
    let mut command = std::process::Command::new("git");
    command.args(args).current_dir(&s.w.repo);
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let out = command.output().unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// The tree of `from` with `.orbyn/crew.json` replaced by `blob`.
fn tree_with_rules(s: &Setup, from: &str, blob: &str) -> String {
    let index = s.remote.path().join("scratch.index");
    git_plumbing(s, &["read-tree", from], Some(&index));
    git_plumbing(
        s,
        &[
            "update-index",
            "--cacheinfo",
            &format!("100644,{blob},.orbyn/crew.json"),
        ],
        Some(&index),
    );
    git_plumbing(s, &["write-tree"], Some(&index))
}

const READY: &str = "A verified corrective PR is ready. Choose Revert to publish it.";

#[tokio::test]
async fn a_certain_forge_watch_prepares_but_only_a_persons_revert_publishes() {
    let s = broken_world().await;
    let (state, fixture) = fake(&s).await;
    with_crew_fixture(fixture, async {
        seed_broken_forge_merge(&s, &state).await;
        let local = gitq(&s.w.repo, &["rev-parse", "HEAD"]).await;
        let target = MergeTarget {
            repo: s.target.repo.clone(),
            branch: s.target.branch.clone(),
            owed: None,
        };
        // The lead's own tools verify a corrective task but write nothing to the forge.
        let (answer, error) =
            s.w.call(
                &s.w.lead_token,
                "crew_watch_main",
                json!({"task": s.task, "branch": s.target.branch}),
            )
            .await;
        assert!(!error, "{answer}");
        let correction =
            s.w.core
                .store
                .crew_forge_correction(&s.task)
                .unwrap()
                .expect("a certain Crew culprit prepares a correction");
        assert_eq!(
            s.w.core
                .store
                .crew_task(&correction.task_id)
                .unwrap()
                .unwrap()
                .state,
            "passed"
        );
        let nothing_sent = |when: &str| {
            let remote = state.lock().unwrap();
            assert_eq!((remote.creates, remote.merges), (0, 0), "{when}");
            assert!(
                s.w.core
                    .store
                    .merge_entry(&correction.task_id)
                    .unwrap()
                    .is_none(),
                "{when}"
            );
            assert!(
                s.w.core
                    .store
                    .crew_forge_merge(&correction.task_id)
                    .unwrap()
                    .is_none(),
                "{when}"
            );
        };
        nothing_sent("after the lead's watch");
        assert_eq!(
            s.w.core
                .store
                .crew_merge(&s.task)
                .unwrap()
                .unwrap()
                .needs_person
                .as_deref(),
            Some(READY)
        );
        // The forge watch writes the same `main_broken` row the local watch does, with the run that made the
        // cause certain, so the review read can show it on a real service.
        let (events, total) =
            s.w.core
                .store
                .crew_autopilot_events_page(Some(&s.task), &["main_broken"], 10, 0)
                .unwrap();
        assert_eq!(total, 1, "{events:?}");
        assert_eq!(events[0].body["certain"], json!(true), "{events:?}");
        assert!(
            events[0].body["certain_run"]["run"].is_number(),
            "{events:?}"
        );
        let (answer, error) =
            s.w.call(
                &s.w.lead_token,
                "crew_process_merges",
                json!({"task": s.task, "branch": s.target.branch}),
            )
            .await;
        assert!(!error, "{answer}");
        nothing_sent("after the lead processed the lane");
        s.w.core
            .crew_watch_forge_main(&target, None, NOW + 1)
            .await
            .unwrap();
        nothing_sent("after the local watch");
        // Startup and the periodic tick only read effects that were already requested.
        s.w.core
            .run_crew_merge_watch(tokio_util::sync::CancellationToken::new())
            .await
            .unwrap();
        nothing_sent("after startup");
        assert_ne!(
            s.w.core
                .store
                .crew_merge(&s.task)
                .unwrap()
                .unwrap()
                .review_state,
            "reverted"
        );
        assert_eq!(gitq(&s.w.repo, &["rev-parse", "HEAD"]).await, local);
        let events = s.w.core.store.crew_autopilot_events(&s.task).unwrap();
        assert_eq!(
            one_event(&events, "correction_prepared").body["actor"],
            "watch"
        );
        assert!(
            events
                .iter()
                .all(|event| event.kind != "correction_requested"),
            "{events:?}"
        );

        // Nothing but a person's Revert can queue it: not the lead's tool, not the plain Queue route.
        let (answer, error) =
            s.w.call(
                &s.w.lead_token,
                "crew_queue_merge",
                json!({"task": correction.task_id, "branch": s.target.branch}),
            )
            .await;
        assert!(error, "a lead queued a correction: {answer}");
        let refused =
            s.w.core
                .crew_queue_forge_merge(&correction.task_id, &target, NOW + 1)
                .await
                .unwrap_err();
        assert!(refused.public_message().contains("Revert"), "{refused:?}");
        assert!(
            s.w.core
                .crew_merge_request(
                    &correction.task_id,
                    &crate::crew::MergeRequest {
                        operation: crate::crew::MergeOperation::Queue,
                        branch: s.target.branch.clone(),
                    },
                )
                .await
                .is_err(),
            "the plain Queue route skipped the Revert answer"
        );
        let (answer, error) =
            s.w.call(
                &s.w.lead_token,
                "crew_process_merges",
                json!({"task": s.task, "branch": s.target.branch}),
            )
            .await;
        assert!(!error, "{answer}");
        nothing_sent("after the refused queue attempts");

        // Only the person's Revert queues it, audited first with the exact candidate and base.
        s.w.core
            .crew_answer_review(&s.task, ReviewAnswer::Revert(None), &target, NOW + 2)
            .await
            .unwrap();
        let events = s.w.core.store.crew_autopilot_events(&s.task).unwrap();
        let requested = one_event(&events, "correction_requested");
        assert_eq!(requested.body["actor"], "person");
        assert_eq!(requested.body["candidate"], correction.candidate.as_str());
        assert_eq!(requested.body["base"], correction.base.as_str());
        assert!(
            s.w.core
                .store
                .merge_entry(&correction.task_id)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            state.lock().unwrap().creates,
            0,
            "queueing publishes nothing"
        );
        let (review, error) =
            s.w.lead(
                "crew_review",
                json!({"task":correction.task_id,"lanes":["correctness"]}),
            )
            .await;
        assert!(!error, "{review}");
        let lane_task = lane_row(&review, "correctness")["task"]
            .as_str()
            .expect("the correctness lane's review task");
        s.w.until_state(lane_task, "passed").await;
        s.w.until("a watched correction earns normal review", |w| {
            w.core
                .review_lane_gate(&correction.task_id, "correctness", &correction.candidate)
                .unwrap()
                .is_some_and(|g| g.decision == orbyn_contracts::GateDecision::Pass)
        })
        .await;
        let correction_intent =
            s.w.core
                .store
                .crew_forge_merge(&correction.task_id)
                .unwrap()
                .unwrap();
        {
            let mut remote = state.lock().unwrap();
            remote.base = correction.base;
            remote.head = correction.candidate;
            remote.source = correction_intent.source;
            remote.merged = None;
            remote.pending = true;
        }
        let outcomes =
            s.w.core
                .crew_process_forge_merges(&target, NOW + 3)
                .await
                .unwrap();
        assert_eq!(
            state.lock().unwrap().creates,
            1,
            "the person's route publishes the corrective PR: {outcomes:?}"
        );
        assert_ne!(
            s.w.core
                .store
                .crew_merge(&s.task)
                .unwrap()
                .unwrap()
                .review_state,
            "reverted"
        );
    })
    .await;
}

#[tokio::test]
async fn a_lead_in_another_crew_cannot_prepare_or_flag_a_break_it_does_not_own() {
    let s = broken_world().await;
    let (state, fixture) = fake(&s).await;
    with_crew_fixture(fixture, async {
        seed_broken_forge_merge(&s, &state).await;
        let target = MergeTarget {
            repo: s.target.repo.clone(),
            branch: s.target.branch.clone(),
            owed: None,
        };
        let watch_before = s.w.core.store.crew_merge(&s.task).unwrap().unwrap().watch;
        s.w.core
            .crew_watch_forge_main(&target, Some("another-crew"), NOW + 1)
            .await
            .unwrap();
        assert_eq!(
            s.w.core.store.crew_merge(&s.task).unwrap().unwrap().watch,
            watch_before,
            "another crew's watch recorded nothing about this merge"
        );
        assert!(
            s.w.core
                .store
                .crew_forge_correction(&s.task)
                .unwrap()
                .is_none()
        );
        assert!(
            s.w.core
                .store
                .crew_merge(&s.task)
                .unwrap()
                .unwrap()
                .needs_person
                .is_none(),
            "another crew's lead cannot flag this merge"
        );
        s.w.core
            .crew_watch_forge_main(&target, Some(&s.w.lead), NOW + 2)
            .await
            .unwrap();
        assert!(
            s.w.core
                .store
                .crew_forge_correction(&s.task)
                .unwrap()
                .is_some()
        );
        assert_eq!(state.lock().unwrap().creates, 0);
    })
    .await;
}

#[tokio::test]
async fn corrective_startup_never_publishes_an_ordinary_prepared_task() {
    let s = setup().await;
    let (state, fixture) = fake(&s).await;
    with_crew_fixture(fixture, async {
        s.w.core
            .crew_queue_forge_merge(&s.task, &s.target, NOW)
            .await
            .unwrap();
        s.w.core
            .crew_process_forge_merges(&s.target, NOW)
            .await
            .unwrap();
        let later = passed(&s.w, &["src/**"], "Later ordinary queued task.").await;
        s.w.core
            .set_crew_autopilot_mode(&crate::crew::ModeScope::Default, crate::crew::Mode::Off)
            .unwrap();
        s.w.core
            .crew_queue_forge_merge(&later, &s.target, NOW + 1)
            .await
            .unwrap();
        s.w.core.crew_release_merge(&later).unwrap();
        s.w.core
            .set_crew_autopilot_mode(&crate::crew::ModeScope::Default, crate::crew::Mode::Full)
            .unwrap();
        assert_eq!(
            s.w.core
                .store
                .crew_forge_merge(&later)
                .unwrap()
                .unwrap()
                .phase,
            ForgePhase::Prepared
        );
        s.w.core
            .run_crew_merge_watch(tokio_util::sync::CancellationToken::new())
            .await
            .unwrap();
        assert_eq!(state.lock().unwrap().creates, 1);
        assert_eq!(state.lock().unwrap().merges, 1);
        assert_eq!(
            s.w.core
                .store
                .crew_forge_merge(&later)
                .unwrap()
                .unwrap()
                .phase,
            ForgePhase::Prepared
        );
    })
    .await;
}

#[tokio::test]
async fn cleanup_waits_for_an_unfinished_review_of_the_checkout() {
    let s = setup().await;
    let (_, fixture) = fake(&s).await;
    with_crew_fixture(fixture, async {
        s.w.core
            .crew_queue_forge_merge(&s.task, &s.target, NOW)
            .await
            .unwrap();
        s.w.core
            .crew_process_forge_merges(&s.target, NOW)
            .await
            .unwrap();
        s.w.core
            .crew_answer_review(&s.task, ReviewAnswer::Revert(None), &s.target, NOW + 1)
            .await
            .unwrap();
        let correction =
            s.w.core
                .store
                .crew_forge_correction(&s.task)
                .unwrap()
                .unwrap();
        let reference = format!("refs/orbyn/corrections/{}", &correction.task_id[7..]);
        let kept = || async {
            crate::source_control::git::git(
                &s.w.repo,
                &["rev-parse", "--verify", "--quiet", &reference],
            )
            .await
            .is_ok()
        };
        // The correction is complete, and a review run is still working in its checkout.
        let reviewer = passed(&s.w, &["src/**"], "A review still reading the checkout.").await;
        {
            let conn = s.w.core.store.writer_for_test();
            conn.execute(
                "UPDATE crew_forge_corrections SET completed_commit=?2 WHERE task_id=?1",
                rusqlite::params![correction.task_id, correction.candidate],
            )
            .unwrap();
            conn.execute(
                "UPDATE crew_runs SET worktree=?2 WHERE task_id=?1",
                rusqlite::params![reviewer, correction.checkout],
            )
            .unwrap();
            conn.execute(
                "UPDATE crew_tasks SET state='running' WHERE id=?1",
                [&reviewer],
            )
            .unwrap();
        }
        s.w.core.resume_forge_corrections(NOW + 2).await.unwrap();
        let path = std::path::Path::new(&correction.checkout);
        assert!(path.exists(), "the checkout is still in use");
        assert!(kept().await);
        s.w.core
            .store
            .writer_for_test()
            .execute(
                "UPDATE crew_tasks SET state='passed' WHERE id=?1",
                [&reviewer],
            )
            .unwrap();
        // A review start holds the start lock: cleanup waits for it instead of removing the checkout under it.
        let starting = s.w.core.crew.starts.lock().await;
        let mut cleanup = Box::pin(s.w.core.resume_forge_corrections(NOW + 3));
        for _ in 0..8 {
            assert!(
                futures_util::poll!(&mut cleanup).is_pending(),
                "cleanup ran while locked"
            );
            tokio::task::yield_now().await;
        }
        assert!(path.exists());
        drop(starting);
        cleanup.await.unwrap();
        assert!(!path.exists());
        assert!(!kept().await);
    })
    .await;
}
