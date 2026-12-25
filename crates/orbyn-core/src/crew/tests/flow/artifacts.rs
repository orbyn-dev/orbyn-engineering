//! The Flow task's artifacts read (Crew Preview): the evidence rows of the build under way, the artifacts those rows name,
//! the change the checks read and the commit the checkout is on now, which the checks bar marks a stale artifact against.
//! While the task can still be answered, rows carry no command or `proves` text; once closed, they carry scrubbed `label`
//! and `proves` lines, while never carrying output or an Evidence id, and a task with no checkout still answers.

use orbyn_contracts::{CheckKind, CheckOutcome};
use serde_json::{Value, json};

use crate::crew::tests::review::support::{arc, built, commit_all};
use crate::crew::tests::support::harness::{Turn, world};

/// The commit the checkout is on now, read the way the view reads it, so a test can say which way a checkout moved.
async fn head_of(root: &std::path::Path) -> String {
    let bytes = crate::source_control::git::git_byte_exact(root, &["rev-parse", "HEAD"])
        .await
        .unwrap();
    String::from_utf8_lossy(&bytes).trim().to_owned()
}

/// Stores one more result of `task` that published `branch`, as a worker's report with a branch would leave it. Returns
/// nothing: the reads under test find it by the task.
pub(in crate::crew::tests) fn publish_branch(
    w: &crate::crew::tests::support::harness::World,
    task: &str,
    branch: &str,
) {
    use orbyn_contracts::{CrewBranch, CrewObject};
    let mut result = w
        .core
        .store
        .crew_results(task)
        .unwrap()
        .pop()
        .expect("the finished task wrote a result");
    result.branch = Some(CrewBranch::new(branch).unwrap());
    result.id = CrewObject::Result(result.clone()).computed_id().unwrap();
    w.core
        .store
        .add_crew_object(task, &CrewObject::Result(result))
        .unwrap();
}

/// A key with one command check, and the command and `proves` text it must never give away.
fn artifact_key() -> (Value, String, String) {
    let command = format!("echo artifact-read-{}", std::process::id());
    let proves = "The artifact read names this check and nothing more.".to_owned();
    let key = json!({
        "checks": [{
            "id": "chk-artifact",
            "kind": "command",
            "params": { "run": command.clone() },
            "proves": proves.clone(),
        }],
        "protected_paths": []
    });
    (key, command, proves)
}

#[tokio::test]
async fn the_read_serves_the_checks_the_artifacts_and_the_change() {
    let w = world(true, arc(|_, root| built(root))).await;
    let subject = w.built_work().await;
    let run = w.core.store.crew_run(&subject).unwrap().unwrap();
    // The builder leaves its file untracked, so commit it: the diff reads the files git tracks.
    commit_all(&w.repo, "the work");

    let view = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    assert_eq!(view.task, subject);
    assert_eq!(view.crew, w.task(&subject).crew_id);
    assert!(!view.checks.is_empty(), "the build's checks are rows");
    assert!(!view.truncated);
    assert!(
        view.checks
            .iter()
            .any(|row| row.outcome == CheckOutcome::Pass),
        "a passed build has a check that passed"
    );
    for row in &view.checks {
        assert_eq!(row.task, subject);
        assert!(
            matches!(
                row.outcome,
                CheckOutcome::Pass | CheckOutcome::Skipped | CheckOutcome::Fail
            ),
            "a row is one of the outcomes"
        );
        if row.outcome == CheckOutcome::Pass && row.kind == Some(CheckKind::Command) {
            assert_eq!(
                row.exit_code,
                Some(0),
                "a command check that passed exited 0"
            );
        }
        assert_eq!(row.commit.as_str(), run.base_commit.as_deref().unwrap());
        assert!(
            row.kind.is_some(),
            "the task's own key names the kind of every check"
        );
        assert!(
            row.artifacts.is_empty(),
            "nothing stores an artifact yet, so no row names one"
        );
    }

    let diff = view.diff.expect("the change the checks read");
    assert_eq!(diff.base, run.base_commit.unwrap());
    assert_eq!(view.diff_absent, None);
    assert!(diff.files_total >= 1, "the builder added a file");
    assert!(diff.added >= 1);
    let added = diff
        .files
        .iter()
        .find(|file| file.path == "src/lib.txt")
        .expect("the file the builder wrote is in the diff");
    assert_eq!(added.status, "added");
    assert!(!diff.truncated);
}

#[tokio::test]
async fn the_read_reports_the_commit_the_checkout_is_on_now_so_a_pinned_artifact_is_stale() {
    let w = world(true, arc(|_, root| built(root))).await;
    let subject = w.built_work().await;

    // The bar's rule: an artifact is pinned to the commit its check read, and it is stale once the commit moves on. The read
    // answers both sides of that: the commit the checks read is on every row, and the commit the checkout is on now.
    let checked = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    let now = head_of(&w.repo).await;
    assert_eq!(
        checked.head.as_deref(),
        Some(now.as_str()),
        "the read reports the commit the checkout is on"
    );
    assert_eq!(checked.head_absent, None);
    assert!(
        checked.checks.iter().all(|row| row.commit.as_str() == now),
        "every row is pinned to the commit the checks read, which the checkout is on, so none is stale"
    );

    // The builder's work is committed after the checks read it: the checkout is on a later commit, and every row is stale
    // against it. Nothing about the rows themselves changed, so the mark comes from the two commits and never a guess.
    commit_all(&w.repo, "the work");
    let moved = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    let later = head_of(&w.repo).await;
    assert_eq!(moved.head.as_deref(), Some(later.as_str()));
    assert_ne!(moved.head, checked.head, "the checkout moved on");
    assert!(
        moved.checks.iter().all(|row| row.commit.as_str() != later),
        "a row pinned to the commit it read is stale against the head that moved on"
    );
}

#[tokio::test]
async fn a_checkout_git_cannot_read_answers_why_there_is_no_head() {
    let w = world(true, arc(|_, root| built(root))).await;
    let subject = w.built_work().await;
    // A run whose checkout is a directory that is no repository: git can read neither the change nor the commit the checkout
    // is on, and the read says why instead of guessing one. The checks are stored, so the bar still answers without it.
    let empty = crate::testing::TempDir::new();
    {
        let conn = w.core.store.writer_for_test();
        conn.execute(
            "UPDATE crew_runs SET worktree=?2 WHERE task_id=?1",
            rusqlite::params![subject, empty.path().to_string_lossy()],
        )
        .unwrap();
    }

    let view = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    assert!(
        view.head.is_none(),
        "git could not say which commit it is on"
    );
    assert_eq!(view.head_absent.as_deref(), Some("unreadable"));
    assert_eq!(
        view.diff_absent.as_deref(),
        Some("unreadable"),
        "the change could not be read either"
    );
    assert!(
        !view.checks.is_empty(),
        "the checks are stored, so the bar still answers without a checkout"
    );
}

#[tokio::test]
async fn an_open_task_withholds_check_text_and_shows_it_once_closed() {
    let command = format!("echo artifact-open-{} && false", std::process::id());
    let proves =
        "The artifact read withholds check text while the task can still be answered.".to_owned();
    let key = json!({
        "checks": [{
            "id": "chk-artifact",
            "kind": "command",
            "params": { "run": command.clone() },
            "proves": proves.clone(),
        }],
        "protected_paths": []
    });
    let w = world(
        true,
        arc(|n, root| match n {
            0 => built(root),
            _ => Turn::Hang,
        }),
    )
    .await;
    let (answer, error) = w
        .start(
            crate::crew::tests::support::harness::brief(
                json!({ "engine": { "id": "alpha", "assigned_by": "person" } }),
            ),
            key,
        )
        .await;
    assert!(!error, "{answer}");
    let subject = answer["task"].as_str().unwrap().to_owned();
    w.until("the failed round and its retry", |w| {
        w.task(&subject).state == "running"
            && !w.core.store.crew_evidence(&subject).unwrap().is_empty()
    })
    .await;

    let open = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    assert!(!open.finished);
    assert_eq!(open.checks.len(), 1);
    assert_eq!(open.checks[0].kind, Some(CheckKind::Command));
    assert_eq!(open.checks[0].label, None);
    assert_eq!(open.checks[0].proves, None);
    let open_json = serde_json::to_string(&open).unwrap();
    assert!(
        !open_json.contains(&command),
        "the command is part of the key"
    );
    assert!(
        !open_json.contains(&proves),
        "what a check proves is the key's"
    );
    assert!(!open_json.contains("\"label\""));
    assert!(!open_json.contains("\"proves\""));
    assert!(!open_json.contains("excerpt"));
    assert!(!open_json.contains("\"command\":"));
    for row in w.core.store.crew_evidence(&subject).unwrap() {
        assert!(
            !open_json.contains(row.id.as_str()),
            "no Evidence id leaves the core"
        );
    }

    w.core
        .crew_cancel_task(&subject, None, "test")
        .await
        .unwrap();
    let closed = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    assert!(closed.finished);
    assert_eq!(closed.checks.len(), 1);
    assert_eq!(closed.checks[0].label.as_deref(), Some(command.as_str()));
    assert_eq!(closed.checks[0].proves.as_deref(), Some(proves.as_str()));
    let closed_json = serde_json::to_string(&closed).unwrap();
    assert!(!closed_json.contains("excerpt"));
    assert!(!closed_json.contains("\"command\":"));
    for row in w.core.store.crew_evidence(&subject).unwrap() {
        assert!(
            !closed_json.contains(row.id.as_str()),
            "no Evidence id leaves the core"
        );
    }
}

#[tokio::test]
async fn a_finished_task_carries_its_post_close_check_text_and_withholds_running_siblings_key() {
    let (key, command, proves) = artifact_key();
    let sibling_secret = format!("echo sibling-secret-{}", std::process::id());
    let mut sibling_key = key.clone();
    sibling_key["checks"][0]["params"]["run"] = json!(sibling_secret.clone());
    let mut leak_key = key.clone();
    leak_key["checks"][0]["proves"] =
        json!(format!("Never reveal {sibling_secret} while running."));

    let w = world(
        true,
        arc(|n, root| match n {
            0 => built(root),
            _ => Turn::Hang,
        }),
    )
    .await;
    let done = w.built_with(leak_key).await;
    let (answer, error) = w
        .start(
            crate::crew::tests::support::harness::brief(
                json!({ "outcome": "Still running.", "engine": { "id": "alpha", "assigned_by": "person" } }),
            ),
            sibling_key,
        )
        .await;
    assert!(!error, "{answer}");
    let running = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&running, "running").await;

    let view = w.core.crew_flow_task_artifacts(&done).await.unwrap();
    assert!(view.finished);
    assert_eq!(view.checks.len(), 1);
    assert_eq!(view.checks[0].kind, Some(CheckKind::Command));
    assert_eq!(view.checks[0].label.as_deref(), Some(command.as_str()));
    assert!(
        !view.checks[0]
            .proves
            .as_deref()
            .unwrap_or_default()
            .contains(&sibling_secret),
        "a closed task still withholds a live sibling's key"
    );
    let _ = proves;
    let text = serde_json::to_string(&view).unwrap();
    assert!(!text.contains(&sibling_secret));
    assert!(!text.contains("excerpt"));
    assert!(
        !text.contains("\"command\":"),
        "no row carries an unredacted command key; a kind may be named command"
    );
    for row in w.core.store.crew_evidence(&done).unwrap() {
        assert!(
            !text.contains(row.id.as_str()),
            "no Evidence id leaves the core"
        );
    }
}

#[tokio::test]
async fn a_task_with_no_run_answers_no_checks_and_no_checkout() {
    // A task stored with its brief and key and no run at all: nothing has been checked, so there is no checkout to read.
    let w = world(true, arc(|_, _| Turn::Silent)).await;
    let stamper = crate::crew::Stamper {
        crew_id: orbyn_contracts::CrewId::new("crew-1").unwrap(),
        engine: orbyn_contracts::CrewToken::new("claude").unwrap(),
        member: orbyn_contracts::CrewMember::new("lead-01").unwrap(),
        now: orbyn_contracts::CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
    };
    let brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": "Nothing has run.",
            "inputs": [],
            "files": [{ "path": "src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .unwrap();
    let key = stamper
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-run", "kind": "command", "params": { "run": "true" }, "proves": "It runs." }],
                "protected_paths": ["tests/**"]
            }),
            &brief.id,
        )
        .unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&brief, &key, "run-none")
        .unwrap();

    let view = w.core.crew_flow_task_artifacts(&task.id).await.unwrap();
    assert!(view.checks.is_empty(), "no check ran");
    assert!(view.diff.is_none());
    assert_eq!(view.diff_absent.as_deref(), Some("no_checkout"));
    assert!(view.head.is_none(), "there is no checkout to ask");
    assert_eq!(view.head_absent.as_deref(), Some("no_checkout"));
}

#[tokio::test]
async fn the_diff_lists_the_cap_of_a_larger_change_and_leaves_untracked_files_out() {
    let w = world(true, arc(|_, root| built(root))).await;
    let subject = w.built_work().await;
    // 205 tracked files, more than the 200 the list holds, and one more file left untracked.
    let bulk = w.repo.join("src").join("bulk");
    std::fs::create_dir_all(&bulk).unwrap();
    for n in 0..205u32 {
        std::fs::write(bulk.join(format!("{n:03}.txt")), "bulk\n").unwrap();
    }
    commit_all(&w.repo, "the bulk of the change");
    std::fs::write(w.repo.join("src").join("untracked.txt"), "not added\n").unwrap();

    let view = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    let diff = view.diff.expect("the change the checks read");
    assert_eq!(diff.files.len(), 200, "the list is cut at its cap");
    assert!(diff.truncated, "the cut is said");
    assert!(diff.files_total > 200, "the total counts every file");
    assert_eq!(
        diff.files_total as usize, 206,
        "205 files and the builder's"
    );
    assert!(
        !diff
            .files
            .iter()
            .any(|file| file.path.ends_with("untracked.txt")),
        "a file the task left untracked is not one git tracks, so it is not listed"
    );
}

#[tokio::test]
async fn a_build_with_as_many_checks_as_a_gate_holds_shows_them_all() {
    // 64 checks: the most a checks gate holds as evidence, so the most one verification can store. The read's own cap is the same
    // number and is only a guard, so a real build is never cut.
    let checks: Vec<Value> = (0..64u32)
        .map(|n| {
            json!({
                "id": format!("chk-{n:02}"),
                "kind": "command",
                "params": { "run": format!("echo check-{n}") },
                "proves": format!("Check {n} runs.")
            })
        })
        .collect();
    let (mut key, _, _) = artifact_key();
    key["checks"] = Value::Array(checks);
    let w = world(true, arc(|_, root| built(root))).await;
    let subject = w.built_with(key).await;

    let view = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    assert_eq!(view.checks.len(), 64, "every row is shown");
    assert!(!view.truncated, "nothing was cut");
}

#[tokio::test]
async fn with_the_flag_off_the_read_is_not_found() {
    let w = world(false, arc(|_, _| Turn::Silent)).await;
    assert!(matches!(
        w.core.crew_flow_task_artifacts("sha256:abc").await,
        Err(crate::error::CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_task_id_that_is_not_one_is_refused_and_an_unknown_task_is_not_found() {
    let w = world(true, arc(|_, root| built(root))).await;
    let subject = w.built_work().await;
    assert!(matches!(
        w.core.crew_flow_task_artifacts("../etc").await,
        Err(crate::error::CoreError::Invalid(_))
    ));
    assert!(matches!(
        w.core.crew_flow_task_artifacts("sha256:abc").await,
        Err(crate::error::CoreError::NotFound(_))
    ));
    assert!(w.core.crew_flow_task_artifacts(&subject).await.is_ok());
}

#[tokio::test]
async fn the_diff_names_its_author_and_branch_and_still_carries_no_patch() {
    let w = world(true, arc(|_, root| built(root))).await;
    let subject = w.built_work().await;
    commit_all(&w.repo, "the work");
    let run = w.core.store.crew_run(&subject).unwrap().unwrap();

    // Before the run published anything there is no branch to name; the author is the worker that ran it.
    let before = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    assert_eq!(before.author.as_deref(), Some(run.member.as_str()));
    assert_eq!(before.branch, None, "nothing was published yet");

    publish_branch(&w, &subject, "crew/the-work");
    let view = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    assert_eq!(view.author.as_deref(), Some(run.member.as_str()));
    assert_eq!(view.branch.as_deref(), Some("crew/the-work"));

    // Files and counts only: no patch, hunk or line text anywhere in the read.
    let diff = view.diff.as_ref().expect("the change the checks read");
    assert!(diff.files_total >= 1 && diff.added >= 1);
    let json = serde_json::to_value(&view).unwrap();
    let mut diff_keys: Vec<&String> = json["diff"].as_object().unwrap().keys().collect();
    diff_keys.sort();
    assert_eq!(
        diff_keys,
        [
            "added",
            "base",
            "files",
            "files_total",
            "removed",
            "truncated"
        ]
    );
    let mut file_keys: Vec<&String> = json["diff"]["files"][0]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    file_keys.sort();
    assert_eq!(file_keys, ["added", "path", "removed", "status"]);
}

#[tokio::test]
async fn artifact_diff_pins_base_to_checked_commit_populates_lease_and_withholds_secrets() {
    let (key, command, proves) = artifact_key();
    let w = world(true, arc(|_, root| built(root))).await;
    let subject = w.built_with(key.clone()).await;
    commit_all(&w.repo, "checked commit");
    let checked_commit = head_of(&w.repo).await;

    // Record a new Evidence row on `checked_commit`, then advance HEAD to a later commit so `head != checked_commit`.
    let mut ev = w.core.store.crew_evidence(&subject).unwrap().pop().unwrap();
    ev.commit = orbyn_contracts::CrewCommit::new(&checked_commit).unwrap();
    ev.id = orbyn_contracts::CrewObject::Evidence(ev.clone())
        .computed_id()
        .unwrap();
    w.core
        .store
        .add_crew_object(&subject, &orbyn_contracts::CrewObject::Evidence(ev))
        .unwrap();

    std::fs::write(w.repo.join("src").join("after_check.txt"), "after check\n").unwrap();
    commit_all(&w.repo, "after check commit");
    let later_head = head_of(&w.repo).await;
    assert_ne!(later_head, checked_commit);

    publish_branch(&w, &subject, "crew/pinned-diff");
    let run = w.core.store.crew_run(&subject).unwrap().unwrap();
    let worktree = run.worktree.clone().unwrap();
    let worker_thread = run.worker_thread_id.clone().unwrap();

    let diff = w
        .core
        .crew_flow_task_artifacts_diff(&subject)
        .await
        .unwrap();
    assert_eq!(diff.task, subject);
    assert_eq!(diff.base.as_deref(), run.base_commit.as_deref());
    assert_eq!(
        diff.checked_commit.as_deref(),
        Some(checked_commit.as_str())
    );
    assert_eq!(diff.head.as_deref(), Some(later_head.as_str()));
    assert_eq!(diff.head_absent, None);
    assert_eq!(diff.diff_absent, None);
    assert_eq!(diff.author.as_deref(), Some(run.member.as_str()));
    assert_eq!(diff.branch.as_deref(), Some("crew/pinned-diff"));
    assert!(
        !diff.lease.is_empty(),
        "granted lease paths are populated on the diff view"
    );
    assert!(!diff.truncated);
    assert!(
        diff.files.iter().any(|f| f.path == "src/lib.txt"),
        "checked_commit includes src/lib.txt"
    );
    assert!(
        !diff.files.iter().any(|f| f.path == "src/after_check.txt"),
        "pinned diff excludes commits after checked_commit"
    );
    let lib_file = diff.files.iter().find(|f| f.path == "src/lib.txt").unwrap();
    assert!(
        lib_file
            .patch
            .contains("diff --git a/src/lib.txt b/src/lib.txt"),
        "pinned unified patch is present"
    );
    assert!(!lib_file.binary);

    // Zero worktree, thread_id, or answer key leak anywhere in the serialized diff view.
    let json = serde_json::to_string(&diff).unwrap();
    assert!(!json.contains(&worktree), "worktree path leaked");
    assert!(!json.contains(&worker_thread), "worker thread_id leaked");
    if run.lead_thread_id != diff.crew {
        assert!(!json.contains(&run.lead_thread_id), "lead thread_id leaked");
    }
    assert!(!json.contains("thread_id"), "thread_id field leaked");
    assert!(!json.contains(&command), "answer key command leaked");
    assert!(!json.contains(&proves), "answer key proves leaked");
    let key_id = w.core.store.crew_answer_key(&subject).unwrap().unwrap().id;
    assert!(!json.contains(key_id.as_str()), "answer key id leaked");

    // The summary endpoint `crew_flow_task_artifacts` must remain patch-free.
    let summary = w.core.crew_flow_task_artifacts(&subject).await.unwrap();
    let summary_json = serde_json::to_value(&summary).unwrap();
    assert!(summary_json["diff"]["files"][0].get("patch").is_none());
}

#[tokio::test]
async fn artifact_diff_reports_absent_cases_and_truncates_large_diffs() {
    let w = world(true, arc(|_, root| built(root))).await;
    // 1. Task with no run -> no_checkout
    let stamper = crate::crew::Stamper {
        crew_id: orbyn_contracts::CrewId::new("crew-1").unwrap(),
        engine: orbyn_contracts::CrewToken::new("claude").unwrap(),
        member: orbyn_contracts::CrewMember::new("lead-01").unwrap(),
        now: orbyn_contracts::CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
    };
    let brief = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": "No run.",
            "inputs": [],
            "files": [{ "path": "src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 20, "minutes": 30 }
        }))
        .unwrap();
    let key = stamper
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-run", "kind": "command", "params": { "run": "true" }, "proves": "It runs." }],
                "protected_paths": []
            }),
            &brief.id,
        )
        .unwrap();
    let no_run = w
        .core
        .store
        .create_crew_task(&brief, &key, "run-none-diff")
        .unwrap();
    let absent = w
        .core
        .crew_flow_task_artifacts_diff(&no_run.id)
        .await
        .unwrap();
    assert_eq!(absent.diff_absent.as_deref(), Some("no_checkout"));
    assert_eq!(absent.head_absent.as_deref(), Some("no_checkout"));
    assert!(absent.files.is_empty());

    // 2. Task with checkout and >200 files -> truncated=true
    let subject = w.built_work().await;
    let bulk = w.repo.join("src").join("bulk_diff");
    std::fs::create_dir_all(&bulk).unwrap();
    for n in 0..205u32 {
        std::fs::write(bulk.join(format!("{n:03}.txt")), "line\n").unwrap();
    }
    commit_all(&w.repo, "bulk checked");
    let checked_commit = head_of(&w.repo).await;
    let mut ev = w.core.store.crew_evidence(&subject).unwrap().pop().unwrap();
    ev.commit = orbyn_contracts::CrewCommit::new(&checked_commit).unwrap();
    ev.id = orbyn_contracts::CrewObject::Evidence(ev.clone())
        .computed_id()
        .unwrap();
    w.core
        .store
        .add_crew_object(&subject, &orbyn_contracts::CrewObject::Evidence(ev))
        .unwrap();

    let capped = w
        .core
        .crew_flow_task_artifacts_diff(&subject)
        .await
        .unwrap();
    assert_eq!(capped.files.len(), 200);
    assert!(capped.truncated);
    assert_eq!(capped.files_total, 206);

    // 3. Clearing base_commit reports no_base
    {
        let conn = w.core.store.writer_for_test();
        conn.execute(
            "UPDATE crew_runs SET base_commit = NULL WHERE task_id = ?1",
            rusqlite::params![subject],
        )
        .unwrap();
    }
    let no_base = w
        .core
        .crew_flow_task_artifacts_diff(&subject)
        .await
        .unwrap();
    assert_eq!(no_base.diff_absent.as_deref(), Some("no_base"));
    assert!(no_base.files.is_empty());
}
