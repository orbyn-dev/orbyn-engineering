//! Watches (docs/crew.md, "Kiro Crew features" KC6, slice 2): the runner, the state machine and the watch tick, with fake
//! engines and real git. A check is a fixed command run in the project's checkout; the first check that runs is a baseline and
//! raises nothing, only a turn between passing and failing is a change, three checks in a row that could not run raise one
//! Needs you row, and a check that runs again resolves it. Nothing calls a model while the result stays the same.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts as wire;
use serde_json::json;

use super::harness::{Script, Turn, World, report, world};
use super::review_support::commit_all;
use crate::crew::background_daily::local_day_and_reset;
use crate::crew::background_listeners::WATCH_CHECKS_PER_PASS;
use crate::crew::checks::tail_lines_bytes;
use crate::crew::fixtures::audit_actions;
use crate::crew::watch::{CouldNotRun, WatchCheck, WatchFound, plan, refusal_sentence};
use crate::crew::{BackgroundEnd, Page};
use crate::store::{NewBackground, WatchStateRow};
use crate::testing::run_git;

const NOW: i64 = 1_800_000_000;
const HOURS: u32 = 6;
const BUCKET: i64 = HOURS as i64 * 3600;

fn project(w: &World) -> String {
    w.core.store.thread(&w.lead).unwrap().project_id
}

fn page() -> Page {
    Page::new(None, None).unwrap()
}

fn watch_body(
    w: &World,
    name: &str,
    command: &str,
    on_failing: &str,
) -> wire::BackgroundCrewCreate {
    serde_json::from_value(json!({
        "project_id": project(w), "name": name, "template": "fix_failing_ci",
        "trigger": { "kind": "watch", "command": command, "every_hours": HOURS, "on_failing": on_failing },
        "budget": { "turns": 10, "minutes": 30 },
        "daily": { "runs": 100, "turns": 1000 }, "utc_offset_minutes": 600
    }))
    .unwrap()
}

/// A watch created through the core (so its command is screened) and turned on.
async fn watch(w: &World, name: &str, command: &str, on_failing: &str) -> String {
    let crew = w
        .core
        .background_create(&watch_body(w, name, command, on_failing))
        .await
        .unwrap();
    w.core.background_set_enabled(&crew.id, true).unwrap();
    crew.id
}

/// A watch with the interval the test needs: the tick orders its rotation by the newest claimed bucket.
async fn watch_at(w: &World, name: &str, hours: u32) -> String {
    let mut body = watch_body(w, name, "git diff --exit-code", "needs_you");
    body.trigger.every_hours = Some(hours);
    let crew = w.core.background_create(&body).await.unwrap();
    w.core.background_set_enabled(&crew.id, true).unwrap();
    crew.id
}

fn status(w: &World, id: &str) -> wire::BackgroundWatchStatus {
    w.core.background_watch(id).unwrap()
}

fn changes(w: &World, id: &str) -> Vec<wire::BackgroundWatchChange> {
    w.core.background_watch_changes(id, page()).unwrap().changes
}

fn runs(w: &World, id: &str) -> Vec<wire::BackgroundRun> {
    w.core.background_runs(id, page()).unwrap().runs
}

/// The change row of that kind, found by the kind it records: a test names the change it caused, never its
/// place in the newest-first read or the order the fixture made it in.
fn change_of_kind(
    rows: &[wire::BackgroundWatchChange],
    kind: wire::BackgroundWatchChangeKind,
) -> &wire::BackgroundWatchChange {
    rows.iter()
        .find(|row| row.kind == kind)
        .expect("the watch change of that kind")
}

/// The change row whose refusal code is that code, found by the code it records: a start can be refused more than
/// once in one test, so the code, not the kind, names this row.
fn refused_change<'a>(
    rows: &'a [wire::BackgroundWatchChange],
    code: &str,
) -> &'a wire::BackgroundWatchChange {
    rows.iter()
        .find(|row| row.reason_code.as_deref() == Some(code))
        .expect("the refused start's change row")
}

/// The Needs you row of that kind, found by the kind it records: a test names the row it means, never its place in
/// the newest-first inbox.
fn needs_you_row(items: &[wire::NeedsYouItem], kind: wire::NeedsYouKind) -> &wire::NeedsYouItem {
    items
        .iter()
        .find(|item| item.kind == kind)
        .expect("the Needs you row of that kind")
}

/// The run in that state, found by the state it records: a test names the run it means, never its place in the
/// newest-first list.
fn run_in_state(
    runs: &[wire::BackgroundRun],
    state: wire::BackgroundRunState,
) -> &wire::BackgroundRun {
    runs.iter()
        .find(|run| run.state == state)
        .expect("the run in that state")
}

fn threads(w: &World) -> i64 {
    w.core
        .store
        .reader()
        .query_row("SELECT COUNT(*) FROM threads", [], |row| row.get(0))
        .unwrap()
}

fn claims(w: &World) -> Vec<String> {
    let reader = w.core.store.reader();
    let mut statement = reader
        .prepare("SELECT identity FROM crew_background_events ORDER BY identity")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<std::result::Result<Vec<String>, _>>()
        .unwrap()
}

/// The watches with a stored state row, by id: one state row for each check that ran.
fn checked(w: &World) -> Vec<String> {
    let reader = w.core.store.reader();
    let mut statement = reader
        .prepare("SELECT background_id FROM crew_watch_state ORDER BY background_id")
        .unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<std::result::Result<Vec<String>, _>>()
        .unwrap()
}

/// The checkout is clean after the harness's first commit; a changed tracked file makes `git diff --exit-code` fail, and
/// committing it makes it pass again. Every call writes different text, so making the checkout dirty again after a commit is a
/// real change.
fn make_dirty(w: &World) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WROTE: AtomicUsize = AtomicUsize::new(0);
    let n = WROTE.fetch_add(1, Ordering::SeqCst);
    std::fs::write(w.repo.join("src/base.txt"), format!("changed {n}\n")).unwrap();
}

fn make_clean(w: &World) {
    run_git(&w.repo, &["add", "."]);
    commit_all(&w.repo, "change");
}

/// A worker that never ends, so a run it started stays running.
fn hung() -> Script {
    Arc::new(|_, _| Turn::Hang)
}

/// A worker that changes a file it may change and reports, as a real engine does.
fn good() -> Script {
    Arc::new(|n, root| {
        std::fs::write(root.join(format!("src/fix-{n}.txt")), "fixed\n").unwrap();
        Turn::Say(report("done"))
    })
}

async fn tick(w: &World, now: i64) {
    w.core.crew_background_listeners_tick(now).await.unwrap();
}

fn blank(crew: &str) -> WatchStateRow {
    WatchStateRow {
        background_id: crew.to_owned(),
        last_result: None,
        baseline_done: false,
        error_streak: 0,
        last_checked_unix: None,
        last_exit_code: None,
        last_state: "not_checked".to_owned(),
        last_reason: None,
        tail: None,
    }
}

fn ran(pass: bool, exit_code: Option<u32>, tail: Option<&str>) -> WatchCheck {
    WatchCheck {
        found: WatchFound::Ran { pass, exit_code },
        tail: tail.map(str::to_owned),
    }
}

fn missing(why: CouldNotRun) -> WatchCheck {
    WatchCheck::could_not_run(why)
}

#[test]
fn the_kept_tail_is_the_last_twenty_lines_and_two_kib_and_never_splits_a_character() {
    let long: String = (1..=25).map(|n| format!("line {n}\n")).collect();
    let kept = tail_lines_bytes(&long, 20, 2 * 1024);
    assert_eq!(kept.lines().count(), 20);
    assert!(kept.starts_with("line 6"), "{kept}");
    assert!(kept.ends_with("line 25"), "{kept}");

    let wide: String = "é".repeat(2000);
    let kept = tail_lines_bytes(&wide, 20, 2 * 1024);
    assert!(kept.len() <= 2 * 1024, "{} bytes", kept.len());
    assert!(kept.chars().all(|c| c == 'é'), "a whole character is kept");
    assert_eq!(
        kept.chars().count(),
        1024,
        "2 KiB is 1024 two-byte characters"
    );

    // A cut inside a line drops that line; a last line longer than the cap keeps its own end.
    let mixed = format!("{}\n{}", "x".repeat(4000), "tail");
    assert_eq!(tail_lines_bytes(&mixed, 20, 2 * 1024), "tail");
    assert_eq!(tail_lines_bytes("short", 20, 2 * 1024), "short");
    assert_eq!(tail_lines_bytes("", 20, 2 * 1024), "");
}

#[test]
fn the_state_machine_raises_nothing_on_a_baseline_and_only_pass_fail_changes_are_rows() {
    // The first check that runs is the baseline, whichever way it ends: a failing baseline raises nothing.
    for pass in [true, false] {
        let step = plan(
            &blank("crew"),
            &ran(pass, Some(if pass { 0 } else { 1 }), None),
            true,
            false,
            10,
        );
        assert!(step.next.baseline_done);
        assert_eq!(
            step.next.last_result.as_deref(),
            Some(if pass { "pass" } else { "fail" })
        );
        assert_eq!(
            step.change.expect("a baseline is a row"),
            ("baseline", Some(if pass { 0 } else { 1 }), None)
        );
        assert_eq!(step.action, "none");
        assert!(!step.start_template);
        assert_eq!(step.next.last_checked_unix, Some(10));
    }

    let passing = plan(&blank("crew"), &ran(true, Some(0), None), false, false, 10).next;

    // The same result again: the latest exit code and tail replace the last ones, and no row is written.
    let same = plan(
        &passing,
        &ran(true, Some(0), Some("again")),
        false,
        false,
        20,
    );
    assert!(same.change.is_none());
    assert_eq!(same.next.last_state, "passing");
    assert_eq!(same.next.tail.as_deref(), Some("again"));
    let same_fail = plan(
        &plan(&passing, &ran(false, Some(2), None), false, false, 20).next,
        &ran(false, Some(3), Some("another failure")),
        false,
        true,
        30,
    );
    assert!(
        same_fail.change.is_none(),
        "a different failure while it stays failing is not a change"
    );
    assert_eq!(same_fail.next.last_exit_code, Some(3));
    assert_eq!(same_fail.next.tail.as_deref(), Some("another failure"));

    // Passing to failing is the one change that acts: needs_you by itself, or the template when the trigger says so.
    let failing = plan(
        &passing,
        &ran(false, Some(2), Some("boom")),
        false,
        false,
        20,
    );
    assert_eq!(
        failing.change,
        Some(("failing", Some(2), Some("boom".to_owned())))
    );
    assert_eq!(failing.action, "needs_you");
    assert!(!failing.start_template);
    assert_eq!(failing.next.last_state, "failing");
    let template = plan(&passing, &ran(false, Some(2), None), true, false, 20);
    assert_eq!(template.action, "started_template");
    assert!(template.start_template);

    // Failing to passing is the recovery, and its row is "Passing again" when a raised failing change put a row up.
    let failing = failing.next;
    let recovered = plan(&failing, &ran(true, Some(0), None), false, true, 30);
    assert_eq!(recovered.change, Some(("passing", Some(0), None)));
    assert_eq!(recovered.action, "resolved");
    assert_eq!(recovered.next.last_state, "passing");
    assert!(!recovered.start_template);

    // A failing baseline raised nothing, so the pass after it is a passing row with no action: the web must not draw
    // "Resolved the Needs you row" for a row that never existed.
    let failing_baseline = plan(&blank("crew"), &ran(false, Some(1), None), false, false, 5).next;
    let after_baseline = plan(
        &failing_baseline,
        &ran(true, Some(0), None),
        false,
        false,
        15,
    );
    assert_eq!(after_baseline.change, Some(("passing", Some(0), None)));
    assert_eq!(after_baseline.action, "none");

    // A failure whose template started raised nothing either, so its recovery has no action.
    let started = plan(&passing, &ran(false, Some(2), None), true, false, 20).next;
    let after_start = plan(&started, &ran(true, Some(0), None), true, false, 30);
    assert_eq!(after_start.change, Some(("passing", Some(0), None)));
    assert_eq!(after_start.action, "none");
}

#[test]
fn three_checks_that_could_not_run_count_a_streak_and_a_check_that_runs_again_resolves_it() {
    let passing = plan(&blank("crew"), &ran(true, Some(0), None), false, false, 10).next;
    let mut state = passing.clone();
    for (n, at) in (1..=3).zip([20, 30, 40]) {
        let step = plan(&state, &missing(CouldNotRun::TimedOut), false, false, at);
        assert!(
            step.change.is_none(),
            "a check that could not run is not a change"
        );
        assert_eq!(step.next.error_streak, n);
        assert_eq!(step.next.last_state, "could_not_run");
        assert_eq!(step.next.last_reason.as_deref(), Some("timed_out"));
        assert_eq!(
            step.next.last_result.as_deref(),
            Some("pass"),
            "the last result that ran is kept"
        );
        state = step.next;
    }
    assert_eq!(state.error_streak, 3);
    // A refusal now says so instead, and still counts.
    let refused = plan(&state, &missing(CouldNotRun::Refused), false, false, 50);
    assert_eq!(refused.next.error_streak, 4);
    assert_eq!(refused.next.last_reason.as_deref(), Some("refused"));

    // A check that runs again clears the streak; the same result it had is no change, so it only resolves.
    let recovered = plan(&refused.next, &ran(true, Some(0), None), false, false, 60);
    assert!(recovered.change.is_none());
    assert_eq!(recovered.next.error_streak, 0);
    assert_eq!(recovered.next.last_state, "passing");
    assert_eq!(recovered.next.last_reason, None);

    // Before the first check that ran, a check that runs is the baseline even after failures.
    let early = plan(
        &blank("crew"),
        &missing(CouldNotRun::CouldNotStart),
        false,
        false,
        70,
    )
    .next;
    let baseline = plan(&early, &ran(true, Some(0), None), false, false, 80);
    assert_eq!(
        baseline.change.map(|(kind, _, _)| kind),
        Some("baseline"),
        "the first check that runs is still the baseline"
    );
}

#[tokio::test]
async fn a_watch_checks_once_per_bucket_and_keeps_the_watch_claim_key() {
    let w = world(true, hung()).await;
    let id = watch(&w, "Diff", "git diff --exit-code", "needs_you").await;
    let bucket = NOW.div_euclid(BUCKET) * BUCKET;

    tick(&w, NOW).await;
    assert_eq!(status(&w, &id).state, wire::BackgroundWatchState::Passing);
    assert_eq!(claims(&w), [format!("watch:{id}:{bucket}")]);
    let checked = status(&w, &id).last_checked_at;

    // The same bucket again: the claim the first check kept checks nothing new.
    tick(&w, NOW).await;
    assert_eq!(claims(&w).len(), 1);
    assert_eq!(status(&w, &id).last_checked_at, checked);

    // The next bucket is a new check.
    tick(&w, NOW + BUCKET).await;
    assert_eq!(claims(&w).len(), 2);
    assert_eq!(
        claims(&w),
        [
            format!("watch:{id}:{bucket}"),
            format!("watch:{id}:{}", bucket + BUCKET)
        ]
    );

    // A clock that moves back checks nothing again, and a crew that is off is never looked at or claimed.
    tick(&w, NOW).await;
    assert_eq!(claims(&w).len(), 2);
    w.core.background_set_enabled(&id, false).unwrap();
    tick(&w, NOW + 2 * BUCKET).await;
    assert_eq!(claims(&w).len(), 2, "a crew that is off spends no claim");
}

#[tokio::test]
async fn a_pass_runs_only_the_watch_check_cap_and_the_next_pass_reaches_the_rest() {
    let w = world(true, hung()).await;
    let mut all = Vec::new();
    for n in 0..WATCH_CHECKS_PER_PASS + 3 {
        all.push(
            watch(
                &w,
                &format!("Watch {n}"),
                "git diff --exit-code",
                "needs_you",
            )
            .await,
        );
    }
    all.sort();
    let bucket = NOW.div_euclid(BUCKET) * BUCKET;
    let claims_of = |ids: &[String]| {
        let mut identities: Vec<String> = ids
            .iter()
            .map(|id| format!("watch:{id}:{bucket}"))
            .collect();
        identities.sort();
        identities
    };

    // One pass runs exactly the cap and writes one state row for each check that ran.
    tick(&w, NOW).await;
    let first = checked(&w);
    assert_eq!(first.len(), WATCH_CHECKS_PER_PASS);
    assert_eq!(
        claims(&w),
        claims_of(&first),
        "only the checks that ran were claimed"
    );

    // The watches left over were never claimed, so the next pass reaches them all.
    tick(&w, NOW).await;
    assert_eq!(
        checked(&w),
        all,
        "the next pass reaches the watches left over"
    );
    assert_eq!(
        claims(&w),
        claims_of(&all),
        "one check per watch in this bucket"
    );
    let checked_at = Some(crate::util::format_unix(NOW));
    for id in &all {
        assert_eq!(
            status(&w, id).last_checked_at,
            checked_at,
            "{id} was not checked in this bucket"
        );
    }
}

#[tokio::test]
async fn a_watch_that_is_not_due_does_not_spend_a_check() {
    let w = world(true, hung()).await;
    // A six-hour watch and the cap's worth of one-hour watches. Checked an hour before NOW, the six-hour watch's newest
    // bucket is older than every one-hour watch's, so it comes first in the next pass's order and must not spend a check.
    let not_due = watch_at(&w, "Not due", HOURS).await;
    let mut due = Vec::new();
    for n in 0..WATCH_CHECKS_PER_PASS {
        due.push(watch_at(&w, &format!("Due {n}"), 1).await);
    }
    tick(&w, NOW - 3600).await;
    tick(&w, NOW - 3600).await;
    assert_eq!(claims(&w).len(), 1 + WATCH_CHECKS_PER_PASS);

    tick(&w, NOW).await;
    assert_eq!(
        checked(&w).len(),
        1 + WATCH_CHECKS_PER_PASS,
        "the not-due watch costs no check"
    );
    let checked_at = Some(crate::util::format_unix(NOW));
    for id in &due {
        assert_eq!(
            status(&w, id).last_checked_at,
            checked_at,
            "{id} did not run"
        );
    }
    assert_eq!(
        status(&w, &not_due).last_checked_at,
        Some(crate::util::format_unix(NOW - 3600)),
        "the not-due watch is not checked again in this bucket"
    );
    assert_eq!(claims(&w).len(), 1 + 2 * WATCH_CHECKS_PER_PASS);
}

#[tokio::test]
async fn a_failing_watch_raises_one_needs_you_row_and_a_pass_again_resolves_it() {
    let w = world(true, hung()).await;
    let id = watch(&w, "Diff", "git diff --exit-code", "needs_you").await;

    tick(&w, NOW).await;
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 1, "the baseline is the only change");
    assert_eq!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Baseline).action,
        wire::BackgroundWatchChangeAction::None
    );
    assert!(w.core.crew_needs_you().unwrap().items.is_empty());

    make_dirty(&w);
    tick(&w, NOW + BUCKET).await;
    let failing = status(&w, &id);
    assert_eq!(failing.state, wire::BackgroundWatchState::Failing);
    assert_eq!(failing.last_exit_code, Some(1));
    assert!(
        failing
            .tail
            .as_deref()
            .is_some_and(|tail| tail.contains("changed")),
        "{failing:?}"
    );
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 2);
    assert_eq!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Failing).action,
        wire::BackgroundWatchChangeAction::NeedsYou
    );
    let items = w.core.crew_needs_you().unwrap().items;
    assert_eq!(items.len(), 1, "{items:?}");
    let item = needs_you_row(&items, wire::NeedsYouKind::WatchFailing);
    assert_eq!(item.id, id);
    assert_eq!(item.crew_id.as_deref(), Some(id.as_str()));
    assert_eq!(
        item.reason.as_deref(),
        Some("The watch's command is failing.")
    );
    assert!(
        matches!(
            w.core
                .crew_needs_you_dismiss(wire::NeedsYouKind::WatchFailing, &id, "user")
                .unwrap_err(),
            crate::error::CoreError::Invalid(_)
        ),
        "a watch row resolves itself on a pass and cannot be dismissed"
    );

    // Still failing with a different exit code: the last code and tail update and no second row or row-repeat appears.
    std::fs::write(w.repo.join("src/base.txt"), "changed again\n").unwrap();
    tick(&w, NOW + 2 * BUCKET).await;
    assert_eq!(changes(&w, &id).len(), 2, "a repeat is not a row");
    assert_eq!(w.core.crew_needs_you().unwrap().items.len(), 1);

    make_clean(&w);
    tick(&w, NOW + 3 * BUCKET).await;
    let recovered = status(&w, &id);
    assert_eq!(recovered.state, wire::BackgroundWatchState::Passing);
    assert_eq!(recovered.error_streak, 0);
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 3);
    assert_eq!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Passing).action,
        wire::BackgroundWatchChangeAction::Resolved
    );
    assert!(
        w.core.crew_needs_you().unwrap().items.is_empty(),
        "Passing again resolves it"
    );
}

#[tokio::test]
async fn a_recovery_from_a_failing_baseline_writes_passing_with_no_action() {
    let w = world(true, hung()).await;
    let id = watch(&w, "Diff", "git diff --exit-code", "needs_you").await;

    // The very first check fails: a baseline, so no Needs you row is ever raised.
    make_dirty(&w);
    tick(&w, NOW).await;
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Baseline).action,
        wire::BackgroundWatchChangeAction::None
    );
    assert!(w.core.crew_needs_you().unwrap().items.is_empty());

    // The next check passes: a passing row, but there was no raised row to resolve, so its action is none.
    make_clean(&w);
    tick(&w, NOW + BUCKET).await;
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 2);
    assert_eq!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Passing).action,
        wire::BackgroundWatchChangeAction::None
    );
    assert_eq!(status(&w, &id).state, wire::BackgroundWatchState::Passing);
    assert!(w.core.crew_needs_you().unwrap().items.is_empty());
}

#[tokio::test]
async fn a_template_watch_starts_one_run_and_nothing_while_nothing_changes() {
    let w = world(true, hung()).await;
    let id = watch(&w, "Template", "git diff --exit-code", "template").await;
    let before = threads(&w);

    // The baseline passes: no run, no thread and no prompt, because nothing changed.
    tick(&w, NOW).await;
    assert_eq!(threads(&w), before);
    assert!(runs(&w, &id).is_empty());
    assert!(
        w.prompts.lock().unwrap().is_empty(),
        "no model call while nothing changes"
    );

    // Turning failing starts the crew's template once, through the same start as Run now.
    make_dirty(&w);
    tick(&w, NOW + BUCKET).await;
    let started = runs(&w, &id);
    assert_eq!(started.len(), 1, "{started:?}");
    let started = run_in_state(&started, wire::BackgroundRunState::Running);
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 2);
    let failing = change_of_kind(&rows, wire::BackgroundWatchChangeKind::Failing);
    assert_eq!(
        failing.action,
        wire::BackgroundWatchChangeAction::StartedTemplate
    );
    assert_eq!(
        failing.reason_code, None,
        "a start that succeeds has no code"
    );
    assert_eq!(
        failing.reason, None,
        "a start that succeeds has no sentence"
    );
    assert_eq!(
        failing.run_id.as_deref(),
        Some(started.id.as_str()),
        "the change row names the run its start created"
    );
    assert!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Baseline)
            .run_id
            .is_none(),
        "a row that started nothing names no run"
    );
    assert!(w.core.crew_needs_you().unwrap().items.is_empty());
    let tasks = w.core.store.crew_tasks_in_crew(&started.id).unwrap();
    assert_eq!(tasks.len(), 1, "one task per started run");
    // The run makes one task, so its crew's task list has that single row.
    let brief = w.core.store.crew_brief(&tasks[0].0.id).unwrap().unwrap();
    assert!(
        brief.outcome.contains("Find why the latest CI run"),
        "the run is the crew's template, never event text: {}",
        brief.outcome
    );

    // Still failing: no second run and no second row.
    tick(&w, NOW + 2 * BUCKET).await;
    assert_eq!(runs(&w, &id).len(), 1);
    assert_eq!(changes(&w, &id).len(), 2);

    // A pass after a started template is a passing row with no action: the start put no Needs you row up to resolve. Failing
    // again while the first run still holds the crew is a refused start, and the Needs you row stays raised with one audit row
    // beside it.
    make_clean(&w);
    tick(&w, NOW + 3 * BUCKET).await;
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 3);
    assert_eq!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Passing).action,
        wire::BackgroundWatchChangeAction::None
    );
    make_dirty(&w);
    tick(&w, NOW + 4 * BUCKET).await;
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 4);
    let refused = refused_change(&rows, "run_in_progress");
    assert_eq!(refused.action, wire::BackgroundWatchChangeAction::NeedsYou);
    assert!(refused.run_id.is_none(), "a refused start names no run");
    assert_eq!(
        refused.reason.as_deref(),
        Some("A run of this crew is already running.")
    );
    assert_eq!(
        runs(&w, &id).len(),
        1,
        "the run in progress refuses a second start"
    );
    assert_eq!(
        audit_actions(&w.core, "crew.background.listener.refused").len(),
        1,
        "a refused template start is audited like the other listeners'"
    );
    let items = w.core.crew_needs_you().unwrap().items;
    assert_eq!(items.len(), 1, "{items:?}");
    let item = needs_you_row(&items, wire::NeedsYouKind::WatchFailing);
    assert_eq!(item.id, id, "the row names the watch");
}

#[tokio::test]
async fn a_finished_template_run_leaves_one_change_row_and_the_watch_reads_nothing_after_it() {
    let w = world(true, good()).await;
    let id = watch(&w, "Good template", "git diff --exit-code", "template").await;
    tick(&w, NOW).await;
    make_dirty(&w);
    tick(&w, NOW + BUCKET).await;
    // This test starts one run and the run makes one task, so each list read below has one row: the
    // read's order cannot pick the wrong one.
    let mut started = runs(&w, &id);
    assert_eq!(
        started.len(),
        1,
        "one run per started template: {started:?}"
    );
    let run = started.remove(0);
    let tasks = w.core.store.crew_tasks_in_crew(&run.id).unwrap();
    assert_eq!(tasks.len(), 1, "one task per started run");
    let task = tasks[0].0.id.clone();
    w.until_state(&task, "passed").await;
    let mut finished = w.core.background_runs(&id, page()).unwrap().runs;
    assert_eq!(finished.len(), 1, "still the one started run: {finished:?}");
    let run = finished.remove(0);
    assert_eq!(
        run.state,
        wire::BackgroundRunState::NeedsReview,
        "the started run is an ordinary background run, for the person to review"
    );
}

#[tokio::test]
async fn three_checks_that_could_not_run_raise_one_row_and_a_check_that_runs_resolves_it() {
    let w = world(true, hung()).await;
    // Stored the way a watch is, but with a command the screen refuses now: the check must be screened again before it runs.
    let settings = json!({
        "command": "git push --force origin main", "every_hours": HOURS, "on_failing": "needs_you"
    });
    let crew = w
        .core
        .store
        .create_background_crew(
            &NewBackground {
                project_id: &project(&w),
                name: "Unrunnable",
                template: "fix_failing_ci",
                trigger_kind: "watch",
                trigger_settings: &settings,
                budget_turns: 10,
                budget_minutes: 30,
                daily_runs: 100,
                daily_turns: 1000,
                utc_offset_minutes: 600,
            },
            "test",
        )
        .unwrap();
    w.core.background_set_enabled(&crew.id, true).unwrap();

    for (n, tick_at) in [NOW, NOW + BUCKET, NOW + 2 * BUCKET]
        .into_iter()
        .enumerate()
    {
        tick(&w, tick_at).await;
        let state = status(&w, &crew.id);
        assert_eq!(state.state, wire::BackgroundWatchState::CouldNotRun);
        assert_eq!(state.reason.as_deref(), Some("refused"));
        assert_eq!(state.error_streak, n as u32 + 1);
        assert_eq!(changes(&w, &crew.id).len(), 0, "not a change, no row");
        let items = w.core.crew_needs_you().unwrap().items;
        if n < 2 {
            assert!(items.is_empty(), "two in a row raise nothing: {items:?}");
        } else {
            assert_eq!(items.len(), 1, "{items:?}");
            assert_eq!(
                needs_you_row(&items, wire::NeedsYouKind::WatchCouldNotRun)
                    .reason
                    .as_deref(),
                Some("3 checks in a row could not run: refused.")
            );
        }
    }

    // A fourth could not run updates the one row and does not repeat it.
    tick(&w, NOW + 3 * BUCKET).await;
    assert_eq!(status(&w, &crew.id).error_streak, 4);
    assert_eq!(w.core.crew_needs_you().unwrap().items.len(), 1);

    // A command that runs again is the baseline (no check ever ran), and it resolves the row.
    let safe = json!({
        "command": "git diff --exit-code", "every_hours": HOURS, "on_failing": "needs_you"
    });
    w.core
        .store
        .update_background_crew(&crew.id, None, Some(("watch", &safe)), "test")
        .unwrap();
    tick(&w, NOW + 4 * BUCKET).await;
    let state = status(&w, &crew.id);
    assert_eq!(state.state, wire::BackgroundWatchState::Passing);
    assert!(state.baseline_done);
    assert_eq!(state.error_streak, 0);
    assert_eq!(state.reason, None);
    assert_eq!(
        changes(&w, &crew.id).len(),
        1,
        "the first check that ran is the baseline"
    );
    assert!(w.core.crew_needs_you().unwrap().items.is_empty());
}

#[tokio::test]
async fn the_runner_runs_in_the_checkout_and_keeps_a_redacted_tail() {
    let w = world(true, hung()).await;
    let secret = format!("ghp_{}", "q".repeat(36));

    let clean = w
        .core
        .watch_check(&w.repo, "git diff --exit-code", Duration::from_secs(30))
        .await;
    assert_eq!(
        clean.found,
        WatchFound::Ran {
            pass: true,
            exit_code: Some(0)
        },
        "{clean:?}"
    );
    assert_eq!(
        clean.tail, None,
        "a command that printed nothing keeps no tail"
    );

    make_dirty(&w);
    let failed = w
        .core
        .watch_check(&w.repo, "git diff --exit-code", Duration::from_secs(30))
        .await;
    assert_eq!(
        failed.found,
        WatchFound::Ran {
            pass: false,
            exit_code: Some(1)
        },
        "{failed:?}"
    );
    assert!(
        failed
            .tail
            .as_deref()
            .is_some_and(|tail| tail.contains("changed")),
        "{failed:?}"
    );

    // The output is redacted through the locked redactor before it is kept: a diff that prints a token it found in the file
    // stores `[redacted]` instead.
    std::fs::write(w.repo.join("src/base.txt"), format!("token {secret}\n")).unwrap();
    let leaked = w
        .core
        .watch_check(&w.repo, "git diff --exit-code", Duration::from_secs(30))
        .await;
    let tail = leaked.tail.expect("the diff printed the changed line");
    assert!(!tail.contains(&secret), "{tail}");
    assert!(tail.contains("[redacted]"), "{tail}");

    // The screen runs again before every check: a command the rules refuse now never runs.
    let refused = w
        .core
        .watch_check(
            &w.repo,
            "git push --force origin main",
            Duration::from_secs(30),
        )
        .await;
    assert_eq!(
        refused.found,
        WatchFound::CouldNotRun(CouldNotRun::Refused),
        "{refused:?}"
    );
    assert_eq!(refused.tail, None);
}

/// A command that runs longer than the time limit: a watch stops it at five minutes, and a test shortens the limit. Windows
/// gets its own sleeper, so the branch that times out is tested on both platforms.
#[cfg(unix)]
const SLOW: &str = "sleep 5";
#[cfg(windows)]
const SLOW: &str = "powershell -NoProfile -Command \"Start-Sleep -Seconds 5\"";

#[tokio::test]
async fn a_command_that_runs_too_long_is_stopped_and_is_could_not_run_timed_out() {
    let w = world(true, hung()).await;
    let check = w
        .core
        .watch_check(&w.repo, SLOW, Duration::from_millis(100))
        .await;
    assert_eq!(
        check.found,
        WatchFound::CouldNotRun(CouldNotRun::TimedOut),
        "{check:?}"
    );
}

#[tokio::test]
async fn the_watch_reads_page_the_history_and_refuse_a_crew_that_is_not_a_watch() {
    let off = world(false, hung()).await;
    assert!(matches!(
        off.core.background_watch("x").unwrap_err(),
        crate::error::CoreError::NotFound(_)
    ));

    let w = world(true, hung()).await;
    let id = watch(&w, "Diff", "git diff --exit-code", "needs_you").await;
    make_dirty(&w);
    tick(&w, NOW).await;
    make_clean(&w);
    tick(&w, NOW + BUCKET).await;

    let first = w
        .core
        .background_watch_changes(&id, crate::crew::Page::new(Some(1), None).unwrap())
        .unwrap();
    assert_eq!(first.total, 2, "the baseline and the recovery");
    assert_eq!(first.changes.len(), 1);
    assert_eq!(first.next_offset, Some(1));
    // Order is the contract here: the changes read is newest first, so the recovery is the front row.
    assert_eq!(
        first.changes[0].kind,
        wire::BackgroundWatchChangeKind::Passing,
        "newest first"
    );
    let second = w
        .core
        .background_watch_changes(&id, crate::crew::Page::new(Some(1), Some(1)).unwrap())
        .unwrap();
    assert_eq!(second.changes.len(), 1);
    assert_eq!(second.next_offset, None);

    // A crew that is not a watch has no watch state and no history.
    let plain = w
        .core
        .background_create(
            &serde_json::from_value(json!({
                "project_id": project(&w), "name": "Plain", "template": "fix_failing_ci",
                "trigger": { "kind": "schedule", "every_hours": 6 },
                "budget": { "turns": 1, "minutes": 1 },
                "daily": { "runs": 1, "turns": 1 }, "utc_offset_minutes": 0
            }))
            .unwrap(),
        )
        .await
        .unwrap();
    assert!(matches!(
        w.core.background_watch(&plain.id).unwrap_err(),
        crate::error::CoreError::Invalid(_)
    ));
    assert!(matches!(
        w.core
            .background_watch_changes(&plain.id, page())
            .unwrap_err(),
        crate::error::CoreError::Invalid(_)
    ));
}

#[tokio::test]
async fn a_failing_watch_stays_raised_through_short_could_not_run_streaks() {
    let w = world(true, hung()).await;
    let id = watch(&w, "Diff", "git diff --exit-code", "needs_you").await;
    tick(&w, NOW).await;
    make_dirty(&w);
    tick(&w, NOW + BUCKET).await;
    let items = w.core.crew_needs_you().unwrap().items;
    assert_eq!(items.len(), 1);
    let failing_since = needs_you_row(&items, wire::NeedsYouKind::WatchFailing)
        .since
        .clone();
    assert_eq!(failing_since, crate::util::format_unix(NOW + BUCKET));

    // The checkout goes away: every check now could not start. One and two in a row are not three, so the failing row stays —
    // its last result that ran is still a failure and its newest change asked for the person.
    let away = w.repo.with_extension("away");
    std::fs::rename(&w.repo, &away).unwrap();
    for (n, tick_at) in [NOW + 2 * BUCKET, NOW + 3 * BUCKET].into_iter().enumerate() {
        tick(&w, tick_at).await;
        let state = status(&w, &id);
        assert_eq!(state.state, wire::BackgroundWatchState::CouldNotRun);
        assert_eq!(state.error_streak, n as u32 + 1);
        let items = w.core.crew_needs_you().unwrap().items;
        assert_eq!(items.len(), 1, "the failing row stays: {items:?}");
        assert_eq!(
            needs_you_row(&items, wire::NeedsYouKind::WatchFailing).since,
            failing_since,
            "the failing row keeps the change it began at"
        );
    }

    // The third in a row takes over: one could-not-run row, and its since is the latest check, never the older change row.
    tick(&w, NOW + 4 * BUCKET).await;
    let items = w.core.crew_needs_you().unwrap().items;
    assert_eq!(items.len(), 1, "{items:?}");
    let item = needs_you_row(&items, wire::NeedsYouKind::WatchCouldNotRun);
    assert_eq!(
        item.reason.as_deref(),
        Some("3 checks in a row could not run: could not start.")
    );
    assert_eq!(item.since, crate::util::format_unix(NOW + 4 * BUCKET));
    assert!(
        matches!(
            w.core
                .crew_needs_you_dismiss(wire::NeedsYouKind::WatchCouldNotRun, &id, "user")
                .unwrap_err(),
            crate::error::CoreError::Invalid(_)
        ),
        "a watch row resolves itself on a check that runs and cannot be dismissed"
    );

    // The checkout comes back and the next check passes: "Passing again" resolves the row and writes the only row since the
    // failure (a check that could not run is never a change).
    std::fs::rename(&away, &w.repo).unwrap();
    make_clean(&w);
    tick(&w, NOW + 5 * BUCKET).await;
    let state = status(&w, &id);
    assert_eq!(state.state, wire::BackgroundWatchState::Passing);
    assert_eq!(state.error_streak, 0);
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 3);
    assert_eq!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Passing).action,
        wire::BackgroundWatchChangeAction::Resolved
    );
    assert!(w.core.crew_needs_you().unwrap().items.is_empty());
}

#[tokio::test]
async fn turning_a_watch_off_writes_one_turned_off_row_and_hides_its_row() {
    let w = world(true, hung()).await;
    let id = watch(&w, "Diff", "git diff --exit-code", "needs_you").await;
    tick(&w, NOW).await;
    make_dirty(&w);
    tick(&w, NOW + BUCKET).await;
    assert_eq!(w.core.crew_needs_you().unwrap().items.len(), 1);

    w.core.background_turn_off(&id).await.unwrap();
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 3);
    let turned_off = change_of_kind(&rows, wire::BackgroundWatchChangeKind::TurnedOff);
    assert_eq!(turned_off.action, wire::BackgroundWatchChangeAction::None);
    assert_eq!(turned_off.exit_code, None);
    assert_eq!(turned_off.tail, None);
    assert!(
        w.core.crew_needs_you().unwrap().items.is_empty(),
        "a crew that is off asks for nothing"
    );

    // A second off changes nothing and writes no second row.
    w.core.background_turn_off(&id).await.unwrap();
    assert_eq!(changes(&w, &id).len(), 3);
}

#[tokio::test]
async fn a_watch_on_an_untrusted_project_could_not_run_and_never_raises_by_itself() {
    let w = world(true, hung()).await;
    let project = w
        .core
        .new_project("untrusted-watch", false, None)
        .await
        .unwrap();
    assert!(!project.trusted, "a new project starts untrusted");
    let body: wire::BackgroundCrewCreate = serde_json::from_value(json!({
        "project_id": project.id, "name": "Untrusted", "template": "fix_failing_ci",
        "trigger": { "kind": "watch", "command": "git diff --exit-code", "every_hours": HOURS, "on_failing": "needs_you" },
        "budget": { "turns": 10, "minutes": 30 },
        "daily": { "runs": 100, "turns": 1000 }, "utc_offset_minutes": 600
    }))
    .unwrap();
    let crew = w.core.background_create(&body).await.unwrap();
    w.core.background_set_enabled(&crew.id, true).unwrap();

    // One check that could not run is visible in the state and raises nothing.
    tick(&w, NOW).await;
    let state = status(&w, &crew.id);
    assert_eq!(state.state, wire::BackgroundWatchState::CouldNotRun);
    assert_eq!(state.reason.as_deref(), Some("folder not trusted"));
    assert_eq!(state.error_streak, 1);
    assert_eq!(state.last_exit_code, None);
    assert!(
        changes(&w, &crew.id).is_empty(),
        "nothing ran, nothing changed"
    );
    assert!(w.core.crew_needs_you().unwrap().items.is_empty());

    // Three in a row raise one could-not-run row.
    tick(&w, NOW + BUCKET).await;
    tick(&w, NOW + 2 * BUCKET).await;
    let items = w.core.crew_needs_you().unwrap().items;
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(
        needs_you_row(&items, wire::NeedsYouKind::WatchCouldNotRun)
            .reason
            .as_deref(),
        Some("3 checks in a row could not run: folder not trusted.")
    );
}

#[tokio::test]
async fn a_watch_whose_interval_grows_checks_again_when_its_new_interval_has_passed() {
    let w = world(true, hung()).await;
    let id = watch(&w, "Diff", "git diff --exit-code", "needs_you").await;
    tick(&w, NOW).await;
    let first = status(&w, &id).last_checked_at;
    assert!(first.is_some());

    // The person lengthens the interval from 6 hours to 24: the old claims must not hold the new schedule back.
    let update: wire::BackgroundCrewUpdate = serde_json::from_value(json!({
        "trigger": { "kind": "watch", "command": "git diff --exit-code", "every_hours": 24, "on_failing": "needs_you" }
    }))
    .unwrap();
    w.core.background_update(&id, &update).await.unwrap();
    tick(&w, NOW + 2 * 24 * 3600).await;
    assert_ne!(
        status(&w, &id).last_checked_at,
        first,
        "a day-long interval that has passed twice over checks again"
    );
}

#[tokio::test]
async fn a_failing_watch_asks_for_the_person_again_when_it_is_turned_back_on() {
    let w = world(true, hung()).await;
    let id = watch(&w, "Diff", "git diff --exit-code", "needs_you").await;
    tick(&w, NOW).await;
    make_dirty(&w);
    tick(&w, NOW + BUCKET).await;
    assert_eq!(w.core.crew_needs_you().unwrap().items.len(), 1);

    w.core.background_turn_off(&id).await.unwrap();
    assert!(w.core.crew_needs_you().unwrap().items.is_empty());

    // Still failing when it is turned back on: the unresolved failure is asked about again, before and after the next check.
    w.core.background_set_enabled(&id, true).unwrap();
    assert_eq!(w.core.crew_needs_you().unwrap().items.len(), 1);
    tick(&w, NOW + 2 * BUCKET).await;
    assert_eq!(w.core.crew_needs_you().unwrap().items.len(), 1);

    // A pass after that still resolves it.
    make_clean(&w);
    tick(&w, NOW + 3 * BUCKET).await;
    assert!(w.core.crew_needs_you().unwrap().items.is_empty());
    let rows = changes(&w, &id);
    assert_eq!(
        rows.len(),
        4,
        "the baseline, the failure, the off and the pass"
    );
    assert_eq!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Passing).action,
        wire::BackgroundWatchChangeAction::Resolved
    );
}

#[tokio::test]
async fn a_command_that_prints_far_more_than_the_cap_is_stopped_and_could_not_run() {
    let w = world(true, hung()).await;
    // A 3 MiB change makes `git diff` print about 3 MiB, more than a check may buffer.
    let line = "x".repeat(99);
    let big: String = (0..32_000).map(|_| format!("{line}\n")).collect();
    std::fs::write(w.repo.join("src/base.txt"), big).unwrap();
    let check = w
        .core
        .watch_check(&w.repo, "git diff --exit-code", Duration::from_secs(60))
        .await;
    assert_eq!(
        check.found,
        WatchFound::CouldNotRun(CouldNotRun::TooMuchOutput),
        "{check:?}"
    );
    assert_eq!(check.tail, None, "{check:?}");
}

#[test]
fn a_check_that_could_not_run_keeps_the_exit_code_of_the_last_check_that_ran() {
    let ran_once = plan(&blank("crew"), &ran(true, Some(0), None), false, false, 10).next;
    let failed = plan(
        &ran_once,
        &ran(false, Some(3), Some("boom")),
        false,
        false,
        20,
    )
    .next;
    assert_eq!(failed.last_exit_code, Some(3));
    let timed_out = plan(&failed, &missing(CouldNotRun::TimedOut), false, false, 30).next;
    assert_eq!(timed_out.last_state, "could_not_run");
    assert_eq!(timed_out.last_exit_code, Some(3));
}

#[tokio::test]
async fn a_watch_changed_to_needs_you_during_a_check_does_not_start_its_template() {
    let w = world(true, hung()).await;
    let id = watch(&w, "Template", "git diff --exit-code", "template").await;
    tick(&w, NOW).await;
    // The tick read this row before the command ran.
    let stale = w
        .core
        .store
        .background_crews_of_kind("watch")
        .unwrap()
        .into_iter()
        .find(|crew| crew.id == id)
        .expect("the watch's stored row");
    // The person changes what a failure does while the check is running.
    let update: wire::BackgroundCrewUpdate = serde_json::from_value(json!({
        "trigger": { "kind": "watch", "command": "git diff --exit-code", "every_hours": HOURS, "on_failing": "needs_you" }
    }))
    .unwrap();
    w.core.background_update(&id, &update).await.unwrap();

    w.core
        .record_watch_check(
            &stale,
            "watch:1",
            ran(false, Some(1), Some("x")),
            NOW + BUCKET,
        )
        .await
        .unwrap();
    assert!(
        runs(&w, &id).is_empty(),
        "no run after the person chose needs_you"
    );
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 2, "the baseline and the failing change");
    assert_eq!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Failing).action,
        wire::BackgroundWatchChangeAction::NeedsYou
    );
    assert_eq!(w.core.crew_needs_you().unwrap().items.len(), 1);
}

/// A template watch whose baseline check has run and passed, so its next failing check is a change that tries a start.
async fn prepared_template_watch(w: &World, name: &str) -> String {
    let id = watch(w, name, "git diff --exit-code", "template").await;
    tick(w, NOW).await;
    assert_eq!(status(w, &id).state, wire::BackgroundWatchState::Passing);
    id
}

/// The crew row as it stands, for a direct check the tick would otherwise not let us stage.
fn crew_row(w: &World, id: &str) -> crate::store::BackgroundRow {
    w.core.store.background_crew(id).unwrap().unwrap()
}

/// Records one failing check on a prepared watch and returns the row it wrote.
async fn refused_failing_check(w: &World, id: &str, at: i64) -> wire::BackgroundWatchChange {
    w.core
        .record_watch_check(
            &crew_row(w, id),
            "watch:1",
            ran(false, Some(1), Some("boom")),
            at,
        )
        .await
        .unwrap();
    let rows = changes(w, id);
    assert_eq!(rows.len(), 2, "a baseline and the failing change: {rows:?}");
    change_of_kind(&rows, wire::BackgroundWatchChangeKind::Failing).clone()
}

/// One refused start: its change row, its sentence and the Needs you row it keeps raised. The words are code-owned,
/// so they never carry a path, the crew's name or the command.
fn assert_refused_start(
    w: &World,
    id: &str,
    crew_name: &str,
    row: &wire::BackgroundWatchChange,
    code: &str,
    sentence: &str,
) {
    assert_eq!(row.kind, wire::BackgroundWatchChangeKind::Failing);
    assert_eq!(row.action, wire::BackgroundWatchChangeAction::NeedsYou);
    assert_eq!(row.reason_code.as_deref(), Some(code));
    assert_eq!(row.reason.as_deref(), Some(sentence));
    let why = row.reason.as_deref().unwrap();
    assert!(!why.contains(crew_name), "{why}");
    assert!(
        !why.contains(&w.repo.to_string_lossy().to_string()),
        "{why}"
    );
    assert!(!why.contains("git"), "{why}");
    let items = w.core.crew_needs_you().unwrap().items;
    assert_eq!(
        items.len(),
        1,
        "the refused start keeps the Needs you row: {items:?}"
    );
    let item = needs_you_row(&items, wire::NeedsYouKind::WatchFailing);
    assert_eq!(item.crew_id.as_deref(), Some(id));
}

#[test]
fn every_refusal_code_has_a_fixed_sentence_that_names_no_path_crew_or_command() {
    for code in [
        "disk_low",
        "no_engine",
        "folder_untrusted",
        "run_in_progress",
        "not_allowed",
        "crew_gone",
        "refused",
    ] {
        let sentence = refusal_sentence(code);
        assert!(!sentence.is_empty(), "{code}");
        assert!(!sentence.contains('/'), "{code}: {sentence}");
        assert!(!sentence.contains("git"), "{code}: {sentence}");
        assert!(!sentence.contains("Crew"), "{code}: {sentence}");
    }
    assert_eq!(
        refusal_sentence("refused"),
        "The start was refused. Open the run list for details."
    );
}

#[tokio::test]
async fn a_refused_start_for_low_disk_records_the_code_and_sentence() {
    const GIB: u64 = 1024 * 1024 * 1024;
    let w = world(true, hung()).await;
    let id = prepared_template_watch(&w, "Low disk").await;
    crate::host::disk::set_free_for_test(&w.repo, Some(7 * GIB / 2));

    let row = refused_failing_check(&w, &id, NOW + BUCKET).await;
    assert_refused_start(
        &w,
        &id,
        "Low disk",
        &row,
        "disk_low",
        "Not started: not enough free space. Free space and try again.",
    );
    // The disk refusal keeps its stopped not-started run beside the change row, with no stop reason.
    let runs = runs(&w, &id);
    assert_eq!(runs.len(), 1, "{runs:?}");
    let refused = run_in_state(&runs, wire::BackgroundRunState::Stopped);
    assert_eq!(refused.stop_reason, None);
    assert_eq!(refused.reason_code.as_deref(), Some("disk_low"));
    let rows = changes(&w, &id);
    assert_eq!(rows.len(), 2, "the baseline and the failing change");
    assert_eq!(
        change_of_kind(&rows, wire::BackgroundWatchChangeKind::Failing).action,
        wire::BackgroundWatchChangeAction::NeedsYou
    );
    crate::host::disk::set_free_for_test(&w.repo, None);
}

#[tokio::test]
async fn a_refused_start_with_no_engine_records_the_code_and_sentence() {
    let w = world(true, hung()).await;
    let id = prepared_template_watch(&w, "Engine check").await;
    w.core
        .set_preferences(
            Some(&project(&w)),
            &BTreeMap::from([("disabled_engines".to_owned(), json!(["alpha"]))]),
        )
        .unwrap();

    let row = refused_failing_check(&w, &id, NOW + BUCKET).await;
    assert_refused_start(
        &w,
        &id,
        "Engine check",
        &row,
        "no_engine",
        "No engine is set up for this template. Choose one in Settings.",
    );
}

#[tokio::test]
async fn a_refused_start_in_an_untrusted_folder_records_the_code_and_sentence() {
    let w = world(true, hung()).await;
    let id = prepared_template_watch(&w, "Untrusted").await;
    w.core
        .store
        .reader()
        .execute_batch("UPDATE projects SET trusted = 0")
        .unwrap();

    let row = refused_failing_check(&w, &id, NOW + BUCKET).await;
    assert_refused_start(
        &w,
        &id,
        "Untrusted",
        &row,
        "folder_untrusted",
        "This folder is not trusted yet. Trust it in Settings.",
    );
}

#[tokio::test]
async fn a_refused_start_when_the_project_is_gone_records_crew_gone() {
    let w = world(true, hung()).await;
    // A stored watch whose project row is gone: the crew table has no foreign key to the project, as the product says
    // removing a project leaves its crews, so the start finds no project and is refused with `crew_gone`.
    let crew = w
        .core
        .store
        .create_background_crew(
            &NewBackground {
                project_id: "project-gone",
                name: "Gone",
                template: "fix_failing_ci",
                trigger_kind: "watch",
                trigger_settings: &json!({
                    "command": "git diff --exit-code", "every_hours": HOURS, "on_failing": "template"
                }),
                budget_turns: 10,
                budget_minutes: 30,
                daily_runs: 100,
                daily_turns: 1000,
                utc_offset_minutes: 600,
            },
            "user",
        )
        .unwrap();
    w.core.background_set_enabled(&crew.id, true).unwrap();
    // A passing baseline needs no project; the failing check after it tries the start.
    w.core
        .record_watch_check(&crew, "watch:0", ran(true, Some(0), None), NOW)
        .await
        .unwrap();

    let row = refused_failing_check(&w, &crew.id, NOW + BUCKET).await;
    assert_refused_start(
        &w,
        &crew.id,
        "Gone",
        &row,
        "crew_gone",
        "This watch no longer exists.",
    );
}

#[tokio::test]
async fn a_refused_start_that_settings_do_not_allow_records_not_allowed() {
    let w = world(true, hung()).await;
    let mut body = watch_body(&w, "Daily cap", "git diff --exit-code", "template");
    body.daily.runs = 1;
    let crew = w.core.background_create(&body).await.unwrap();
    w.core.background_set_enabled(&crew.id, true).unwrap();
    tick(&w, NOW).await;

    // One run of this crew is on the ledger for its one allowed run today, so the next start is refused.
    let run = w.core.crew_background_start_run(&crew.id).unwrap();
    let (day, _) = local_day_and_reset(600, crate::util::unix_now()).unwrap();
    w.core
        .store
        .add_background_daily_turn(&crew.id, &run.id, &day, "alpha")
        .unwrap();
    w.core
        .crew_background_end_run(
            &run.id,
            BackgroundEnd::Stopped(wire::BackgroundStopReason::Disabled),
        )
        .unwrap();

    let row = refused_failing_check(&w, &crew.id, NOW + BUCKET).await;
    assert_refused_start(
        &w,
        &crew.id,
        "Daily cap",
        &row,
        "not_allowed",
        "Your settings do not allow this start.",
    );
}

#[tokio::test]
async fn a_refused_start_for_any_other_reason_records_the_catch_all_code() {
    let w = world(true, hung()).await;
    let id = prepared_template_watch(&w, "No files").await;
    // The project has no committed HEAD, so the start is refused before anything is stored.
    run_git(&w.repo, &["checkout", "-q", "--orphan", "nothing"]);

    let row = refused_failing_check(&w, &id, NOW + BUCKET).await;
    assert_refused_start(
        &w,
        &id,
        "No files",
        &row,
        "refused",
        "The start was refused. Open the run list for details.",
    );
}
