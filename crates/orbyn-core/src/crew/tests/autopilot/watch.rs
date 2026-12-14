//! Watch on main and the bisect revert, on a fake history in a temporary repository: merge commits made with real git, the crew's
//! merge rows written beside them, and a check that fails once a merge rewrites `src/state.txt`. Nothing leaves the repository.

use std::path::Path;

use orbyn_contracts::{AutopilotLogRow, AutopilotReviewItem};
use serde_json::json;

use crate::crew::tests::autopilot::support::kinds;
use crate::crew::tests::forge::merge_queue::{gitq, main_branch};
use crate::crew::tests::review::support::commit_all;
use crate::crew::tests::support::harness::{Turn, World, brief, key, world};
use crate::crew::{MergeTarget, Mode, ModeScope, Page, WatchOutcome};
use crate::store::MergeRecord;
use crate::testing::run_git;

pub(in crate::crew::tests) const NOW: i64 = 1_800_000_000;
const IDENTITY: [&str; 4] = ["-c", "user.name=t", "-c", "user.email=t@example.test"];

fn git_id(repo: &Path, args: &[&str]) {
    let mut all = IDENTITY.to_vec();
    all.extend_from_slice(args);
    run_git(repo, &all);
}

/// One merge on `main`: a side branch with `files`, merged with a merge commit.
fn merge(repo: &Path, main: &str, name: &str, files: &[(&str, &str)]) {
    run_git(repo, &["checkout", "-q", "-b", name, main]);
    for (path, text) in files {
        std::fs::write(repo.join(path), text).unwrap();
    }
    commit_all(repo, name);
    run_git(repo, &["checkout", "-q", main]);
    git_id(
        repo,
        &[
            "merge",
            "--no-ff",
            "-q",
            "-m",
            &format!("merge {name}"),
            name,
        ],
    );
}

pub(in crate::crew::tests) struct Watched {
    pub(in crate::crew::tests) w: World,
    pub(in crate::crew::tests) main: String,
    pub(in crate::crew::tests) target: MergeTarget,
    pub(in crate::crew::tests) tasks: Vec<String>,
}

/// A history of four merges, `edits[i]` the files merge `i + 1` writes. The checks of `.orbyn/crew.json` pass while
/// `src/state.txt` says GOOD. Each merge has a task and a row, as the queue would have written them.
async fn history_with(rules: &str, edits: [&[(&'static str, &'static str)]; 4]) -> Watched {
    let w = world(true, std::sync::Arc::new(|_, _| Turn::Hang)).await;
    let main = main_branch(&w.repo).await;
    std::fs::create_dir_all(w.repo.join(".orbyn")).unwrap();
    std::fs::write(w.repo.join(".orbyn/crew.json"), rules).unwrap();
    std::fs::write(w.repo.join("src/state.txt"), "GOOD\n").unwrap();
    commit_all(&w.repo, "state");
    let base = gitq(&w.repo, &["rev-parse", "HEAD"]).await;
    for (i, files) in edits.iter().enumerate() {
        merge(&w.repo, &main, &format!("f{}", i + 1), files);
    }
    let merges: Vec<String> = gitq(
        &w.repo,
        &[
            "rev-list",
            "--first-parent",
            "--reverse",
            &format!("{base}..{main}"),
        ],
    )
    .await
    .lines()
    .map(str::to_owned)
    .collect();
    assert_eq!(merges.len(), 4);
    // The queue moves a branch no one has checked out.
    run_git(&w.repo, &["checkout", "-q", "-b", "parking"]);

    let mut tasks = Vec::new();
    for i in 1..=4 {
        let (answer, error) = w.start(brief(json!({ "files": [{ "path": format!("src/t{i}/**"), "mode": "write" }], "outcome": format!("Task {i}.") })), key()).await;
        assert!(!error, "{answer}");
        tasks.push(answer["task"].as_str().unwrap().to_owned());
    }
    for (i, (task, commit)) in tasks.iter().zip(&merges).enumerate() {
        let before = gitq(&w.repo, &["rev-parse", &format!("{commit}^1")]).await;
        let record = MergeRecord {
            id: 0,
            task_id: task.clone(),
            crew_id: w.task(task).crew_id,
            repo: w.repo.to_string_lossy().into_owned(),
            branch: main.clone(),
            before_commit: before,
            merge_commit: commit.clone(),
            candidate: commit.clone(),
            risk: "medium".into(),
            reasons: json!(["ordinary feature work"]),
            areas: vec!["src/x".into()],
            engine: "alpha".into(),
            mode: "full".into(),
            files: 1,
            lines: 1,
            proof: json!({}),
            not_verified: json!([]),
            merged_unix: NOW + i64::try_from(i).unwrap(),
            due_unix: None,
            review_state: "waiting".into(),
            comment: None,
            watch: "unknown".into(),
            reverted_commit: None,
            reverted_reason: None,
            needs_person: None,
        };
        w.core.store.add_crew_merge(&record).unwrap();
    }
    let target = MergeTarget {
        repo: w.repo.clone(),
        branch: main.clone(),
        owed: Some(Vec::new()),
    };
    Watched {
        w,
        main,
        target,
        tasks,
    }
}

const RULES: &str = r#"{"checks":[{"run":"git grep --no-index -q GOOD -- src/state.txt"}]}"#;

pub(in crate::crew::tests) async fn history(
    edits: [&[(&'static str, &'static str)]; 4],
) -> Watched {
    history_with(RULES, edits).await
}

/// The repository rules that run one check command.
fn rules_with(run: &str) -> String {
    serde_json::to_string(&json!({ "checks": [{ "run": run }] })).unwrap()
}

/// Prints a marker, then exits 1 while `src/state.txt` no longer says GOOD.
#[cfg(not(windows))]
const MARKED_CHECK: &str = "echo check-marker; git grep --no-index -q GOOD -- src/state.txt";
#[cfg(windows)]
const MARKED_CHECK: &str = "echo check-marker && git grep --no-index -q GOOD -- src/state.txt";

/// Fails only the first time the checks run, then passes: a break that does not reproduce, so the watch is not certain.
#[cfg(not(windows))]
const ONCE_CHECK: &str = "if [ -f .crew-once ]; then exit 0; else touch .crew-once; exit 1; fi";
#[cfg(windows)]
const ONCE_CHECK: &str = "if exist .crew-once (exit /b 0) else (type nul > .crew-once & exit /b 1)";

const BROKEN_EDITS: [&[(&str, &str)]; 4] = [
    &[("src/a.txt", "a\n")],
    &[("src/b.txt", "b\n")],
    &[("src/state.txt", "BAD\n")],
    &[("src/c.txt", "c\n")],
];

/// A history that breaks at the third merge, watched with Autopilot off so the certain culprit is recorded rather than
/// reverted.
async fn broken_watch(run: &str) -> (Watched, String) {
    let h = history_with(&rules_with(run), BROKEN_EDITS).await;
    h.w.core
        .set_crew_autopilot_mode(&ModeScope::Default, Mode::Off)
        .unwrap();
    let culprit = h.task_saying("Task 3.");
    let outcome =
        h.w.core
            .crew_watch_main(&h.target, NOW + 100)
            .await
            .unwrap();
    assert!(
        matches!(&outcome, WatchOutcome::NeedsPerson { culprit: Some(task), .. } if task == &culprit),
        "{outcome:?}"
    );
    (h, culprit)
}

/// The one `main_broken` row a task's ledger read holds.
fn main_broken_row(h: &Watched, task: &str) -> AutopilotLogRow {
    let log =
        h.w.core
            .autopilot_log(
                Some(task),
                Some("main_broken"),
                Page::new(None, None).unwrap(),
            )
            .unwrap();
    let [row] = log.rows.as_slice() else {
        panic!("one main_broken row, got {:?}", log.rows)
    };
    row.clone()
}

/// The Review queue row of `task`, found by its id: the queue ranks its rows, so a test never relies on where one
/// landed.
fn review_item<'a>(items: &'a [AutopilotReviewItem], task: &str) -> &'a AutopilotReviewItem {
    items
        .iter()
        .find(|item| item.task_id == task)
        .unwrap_or_else(|| panic!("the Review queue row of {task}"))
}

/// The Review queue as the service reads it after a watch.
fn review_queue(h: &Watched) -> Vec<AutopilotReviewItem> {
    h.w.core
        .autopilot_review_queue(NOW + 200, Page::new(None, None).unwrap())
        .unwrap()
        .items
}

impl Watched {
    async fn tip(&self) -> String {
        gitq(&self.w.repo, &["rev-parse", &self.main]).await
    }

    async fn state(&self) -> String {
        gitq(
            &self.w.repo,
            &["show", &format!("{}:src/state.txt", self.main)],
        )
        .await
    }

    /// The task whose brief said `outcome`, found through that brief: `history` starts its tasks in fixture order,
    /// so a test names the merge it means by the outcome it was given, never by the place it was started in.
    fn task_saying(&self, outcome: &str) -> String {
        self.tasks
            .iter()
            .find(|task| {
                self.w
                    .core
                    .store
                    .crew_brief(task.as_str())
                    .unwrap()
                    .is_some_and(|brief| brief.outcome == outcome)
            })
            .unwrap_or_else(|| panic!("a history task whose brief said {outcome:?}"))
            .clone()
    }

    /// The merge row of `task`, found by the task it records: the store owns its order, so a test never reads a
    /// place in a read to name the row it means.
    fn row(&self, task: &str) -> MergeRecord {
        self.w
            .core
            .store
            .crew_merge(task)
            .unwrap()
            .unwrap_or_else(|| panic!("the merge row of {task}"))
    }

    /// Every merge row the fixture made, found by the task it records; an all-rows assertion reads none of the
    /// store's order.
    fn rows(&self) -> Vec<MergeRecord> {
        self.tasks.iter().map(|task| self.row(task)).collect()
    }
}

#[tokio::test]
async fn a_main_broken_row_names_the_check_that_failed() {
    let (h, culprit) = broken_watch(MARKED_CHECK).await;
    let row = main_broken_row(&h, &culprit);
    let check = row.failing_check.expect("the row names the failing check");
    assert_eq!(check.command, MARKED_CHECK);
    assert_eq!(check.exit_code, Some(1));
    assert!(check.output.contains("check-marker"), "{check:?}");
}

#[tokio::test]
async fn a_secret_in_the_failing_check_output_is_masked_in_the_read() {
    let secret = format!("ghp_{}", "a1".repeat(19));
    #[cfg(not(windows))]
    let run = format!("echo check-marker {secret}; git grep --no-index -q GOOD -- src/state.txt");
    #[cfg(windows)]
    let run = format!("echo check-marker {secret} && git grep --no-index -q GOOD -- src/state.txt");
    let (h, culprit) = broken_watch(&run).await;
    let row = main_broken_row(&h, &culprit);
    let check = row.failing_check.expect("the row names the failing check");
    assert!(check.output.contains("check-marker"), "{check:?}");
    assert!(!check.output.contains(&secret), "{check:?}");
    assert!(!check.output.contains("ghp_"), "{check:?}");
}

/// The output is cut to its last 600 characters. One line of 30 repeated secrets is far longer than that, so the cut
/// lands inside a secret and drops its `ghp_` label. Redacting only after the cut would then store the bare payload.
/// The payload is not hex and the cut leaves 20 payload characters, so no hex or long-token rule masks the remainder.
/// A secret and its "x" take 43 characters; a 19-character tail puts the last-600 start (690 + 19 + newline) at offset
/// 22 into a secret (21 without the newline, 23 with CRLF), so the remainder is 8 to 31 characters with no label.
#[tokio::test]
async fn a_secret_cut_by_the_output_tail_is_never_stored() {
    let secret = format!("ghp_{}", "Zq".repeat(19));
    let line = format!("{}{}", format!("{secret}x").repeat(30), "y".repeat(19));
    #[cfg(not(windows))]
    let run = format!("echo {line}; git grep --no-index -q GOOD -- src/state.txt");
    #[cfg(windows)]
    let run = format!("echo {line} && git grep --no-index -q GOOD -- src/state.txt");
    let (h, culprit) = broken_watch(&run).await;
    let (events, total) =
        h.w.core
            .store
            .crew_autopilot_events_page(Some(&culprit), &["main_broken"], 10, 0)
            .unwrap();
    assert_eq!(total, 1, "{events:?}");
    let [event] = events.as_slice() else {
        panic!("one main_broken event, got {events:?}")
    };
    assert!(!event.body.to_string().contains("ZqZqZqZq"), "{event:?}");
    let check = main_broken_row(&h, &culprit)
        .failing_check
        .expect("the row names the failing check");
    assert!(!check.output.contains("ZqZqZqZq"), "{check:?}");
}

#[tokio::test]
async fn a_certain_break_row_carries_the_run_that_made_it_certain() {
    let (h, culprit) = broken_watch(MARKED_CHECK).await;
    let review = review_queue(&h);
    let item = review_item(&review, &culprit);
    let certain = item
        .certain_run
        .as_ref()
        .expect("the certain break names its run");
    // Tip, boundary, two bisect steps, then the culprit's first and second confirmation runs: the second made it
    // certain.
    assert_eq!(certain.run, 6);
    assert_eq!(
        certain.reason,
        "Bisect found this change as the first failing commit."
    );
    let watch =
        h.w.core
            .autopilot_watch(Page::new(None, None).unwrap())
            .unwrap();
    let watch_row = watch
        .rows
        .iter()
        .find(|row| row.task_id == culprit)
        .unwrap();
    assert!(!watch_row.flaky, "a certain break is not flaky");
}

/// A certain break whose revert cannot be applied still names the run that made it certain.
#[tokio::test]
async fn a_certain_break_that_cannot_be_reverted_still_carries_the_run() {
    let h = history([
        &[("src/a.txt", "a\n")],
        &[("src/b.txt", "b\n")],
        &[("src/state.txt", "BAD\n")],
        &[("src/state.txt", "STILL BAD\n")],
    ])
    .await;
    let broke = h.task_saying("Task 3.");
    let outcome =
        h.w.core
            .crew_watch_main(&h.target, NOW + 100)
            .await
            .unwrap();
    assert!(
        matches!(&outcome, WatchOutcome::NeedsPerson { culprit: Some(task), .. } if task == &broke),
        "{outcome:?}"
    );
    let review = review_queue(&h);
    let item = review_item(&review, &broke);
    let certain = item
        .certain_run
        .as_ref()
        .expect("the certain break names its run");
    assert_eq!(
        certain.run, 6,
        "the same second confirmation made it certain"
    );
}

/// A break that does not reproduce twice is not certain, so its Review row records the failing check but no run.
#[tokio::test]
async fn a_break_that_is_not_certain_carries_no_run() {
    let h = history_with(
        &rules_with(ONCE_CHECK),
        [
            &[("src/a.txt", "a\n")],
            &[("src/b.txt", "b\n")],
            &[("src/c.txt", "c\n")],
            &[("src/d.txt", "d\n")],
        ],
    )
    .await;
    let culprit = h.task_saying("Task 4.");
    let outcome =
        h.w.core
            .crew_watch_main(&h.target, NOW + 100)
            .await
            .unwrap();
    assert!(
        matches!(&outcome, WatchOutcome::NeedsPerson { culprit: Some(task), .. } if task == &culprit),
        "{outcome:?}"
    );
    // The break is in the ledger, with the check that failed, but the watch is not certain.
    assert!(main_broken_row(&h, &culprit).failing_check.is_some());
    let review = review_queue(&h);
    let item = review_item(&review, &culprit);
    assert!(item.certain_run.is_none(), "{item:?}");
    let watch =
        h.w.core
            .autopilot_watch(Page::new(None, None).unwrap())
            .unwrap();
    let watch_row = watch
        .rows
        .iter()
        .find(|row| row.task_id == culprit)
        .unwrap();
    assert!(
        watch_row.flaky,
        "a non-reproducing bisect marks the watch row flaky"
    );
}

/// Slice 4f's last "done when": main breaks at the third merge, and the watch bisects to that merge and reverts it.
#[tokio::test]
async fn a_broken_main_bisects_to_the_right_merge_and_reverts_it() {
    let h = history([
        &[("src/a.txt", "a\n")],
        &[("src/b.txt", "b\n")],
        &[("src/state.txt", "BAD\n")],
        &[("src/c.txt", "c\n")],
    ])
    .await;
    // The third fixture merge rewrote `src/state.txt`, so it is the one the watch must name and revert.
    let culprit = h.task_saying("Task 3.");
    let after = h.task_saying("Task 4.");
    assert_eq!(h.state().await, "BAD");
    let before = h.tip().await;
    let outcome =
        h.w.core
            .crew_watch_main(&h.target, NOW + 100)
            .await
            .unwrap();
    let WatchOutcome::Reverted {
        task_id,
        revert_commit,
    } = outcome
    else {
        panic!("{outcome:?}")
    };
    assert_eq!(
        task_id, culprit,
        "the merge whose state change broke the checks"
    );
    assert_eq!(h.tip().await, revert_commit);
    assert_eq!(h.state().await, "GOOD");
    // One new commit on the first-parent line, the revert; the other merges stay.
    assert_eq!(
        gitq(
            &h.w.repo,
            &[
                "rev-list",
                "--first-parent",
                "--count",
                &format!("{before}..{}", h.main)
            ]
        )
        .await,
        "1"
    );
    assert_eq!(
        gitq(&h.w.repo, &["show", &format!("{}:src/c.txt", h.main)]).await,
        "c"
    );
    assert_eq!(
        gitq(&h.w.repo, &["show", &format!("{}:src/a.txt", h.main)]).await,
        "a"
    );
    // The rows: the cause is reverted, the merges before it are green, the one after waits for the next watch.
    let row = h.row(&culprit);
    assert_eq!(
        (row.review_state.as_str(), row.reverted_commit.as_deref()),
        ("reverted", Some(revert_commit.as_str()))
    );
    let before: Vec<MergeRecord> = ["Task 1.", "Task 2."]
        .iter()
        .map(|outcome| h.row(&h.task_saying(outcome)))
        .collect();
    assert!(
        before.iter().all(|row| row.watch == "green"),
        "the merges before the cause are green: {before:?}"
    );
    assert_eq!(
        h.row(&after).watch,
        "unknown",
        "the merge after the cause waits for the next watch"
    );
    // The person is told, and it is in the ledger.
    let told = kinds(&h.w, &culprit);
    assert!(
        told.contains(&"reverted".to_owned()) && told.contains(&"person_told".to_owned()),
        "{told:?}"
    );
    // And the next watch finds main healthy.
    let next =
        h.w.core
            .crew_watch_main(&h.target, NOW + 200)
            .await
            .unwrap();
    assert_eq!(next, WatchOutcome::Healthy { cleared: 1 });
    assert_eq!(
        h.row(&after).watch,
        "green",
        "the next watch cleared the merge after the cause"
    );
}

#[tokio::test]
async fn a_later_merge_that_depends_on_the_cause_is_listed_and_nothing_is_reverted() {
    // The fourth merge edits the same file, so the third cannot be taken out cleanly.
    let h = history([
        &[("src/a.txt", "a\n")],
        &[("src/b.txt", "b\n")],
        &[("src/state.txt", "BAD\n")],
        &[("src/state.txt", "STILL BAD\n")],
    ])
    .await;
    let broke = h.task_saying("Task 3.");
    let before = h.tip().await;
    let outcome =
        h.w.core
            .crew_watch_main(&h.target, NOW + 100)
            .await
            .unwrap();
    let WatchOutcome::NeedsPerson { culprit, .. } = &outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(culprit.as_deref(), Some(broke.as_str()));
    assert_eq!(h.tip().await, before, "the branch moved without certainty");
    let row = h.row(&broke);
    assert_eq!(row.watch, "broken");
    assert!(
        row.needs_person
            .as_deref()
            .is_some_and(|why| why.contains("same lines")),
        "{:?}",
        row.needs_person
    );
    // It tops the Review queue, even under Full: the queue ranks a break that needs a decision first, so the broken
    // merge's place at the top is the read's order, not the fixture's.
    assert_eq!(
        h.w.core.crew_review_queue(NOW + 200).unwrap().merges[0].task_id,
        broke
    );
    assert!(kinds(&h.w, &broke).contains(&"main_broken".to_owned()));
}

#[tokio::test]
async fn a_break_that_is_not_a_crew_merge_is_never_reverted() {
    let h = history([
        &[("src/a.txt", "a\n")],
        &[("src/b.txt", "b\n")],
        &[("src/c.txt", "c\n")],
        &[("src/d.txt", "d\n")],
    ])
    .await;
    // Someone commits to the branch directly, with a break, on top of the crew's merges.
    run_git(&h.w.repo, &["checkout", "-q", &h.main]);
    std::fs::write(h.w.repo.join("src/state.txt"), "BAD\n").unwrap();
    commit_all(&h.w.repo, "a direct commit");
    run_git(&h.w.repo, &["checkout", "-q", "parking"]);
    let before = h.tip().await;
    let outcome =
        h.w.core
            .crew_watch_main(&h.target, NOW + 100)
            .await
            .unwrap();
    assert!(
        matches!(&outcome, WatchOutcome::NeedsPerson { why, culprit: None, .. } if why.contains("not a merge the crew made")),
        "{outcome:?}"
    );
    assert_eq!(h.tip().await, before);
}

#[tokio::test]
async fn a_healthy_main_clears_the_merges_and_a_repository_with_no_checks_is_not_called_healthy() {
    let h = history([
        &[("src/a.txt", "a\n")],
        &[("src/b.txt", "b\n")],
        &[("src/c.txt", "c\n")],
        &[("src/d.txt", "d\n")],
    ])
    .await;
    let outcome =
        h.w.core
            .crew_watch_main(&h.target, NOW + 100)
            .await
            .unwrap();
    assert_eq!(outcome, WatchOutcome::Healthy { cleared: 4 });
    let rows = h.rows();
    assert_eq!(rows.len(), 4, "a row for every merge the fixture made");
    assert!(rows.iter().all(|row| row.watch == "green"), "{rows:?}");
    let broken =
        h.w.core
            .autopilot_log(None, Some("main_broken"), Page::new(None, None).unwrap())
            .unwrap();
    assert_eq!(
        broken.total, 0,
        "a healthy main writes no break: {broken:?}"
    );
    assert!(broken.rows.is_empty());
    assert_eq!(
        h.w.core
            .crew_watch_main(&h.target, NOW + 200)
            .await
            .unwrap(),
        WatchOutcome::NothingToWatch
    );
}

#[tokio::test]
async fn a_repository_with_no_checks_is_not_called_healthy() {
    let h = history_with(
        "{}",
        [
            &[("src/a.txt", "a\n")],
            &[("src/b.txt", "b\n")],
            &[("src/c.txt", "c\n")],
            &[("src/d.txt", "d\n")],
        ],
    )
    .await;
    assert_eq!(
        h.w.core
            .crew_watch_main(&h.target, NOW + 100)
            .await
            .unwrap(),
        WatchOutcome::NoChecks
    );
    let rows = h.rows();
    assert_eq!(rows.len(), 4, "a row for every merge the fixture made");
    assert!(rows.iter().all(|row| row.watch == "unknown"), "{rows:?}");
}
