//! Watches (docs/crew.md, "Kiro Crew features" KC6, slice 2): the runner, the state machine and the watch tick, with fake
//! engines and real git. A check is a fixed command run in the project's checkout; the first check that runs is a baseline and
//! raises nothing, only a turn between passing and failing is a change, three checks in a row that could not run raise one
//! Needs you row, and a check that runs again resolves it. Nothing calls a model while the result stays the same.

use std::sync::Arc;

use orbyn_contracts as wire;
use serde_json::json;

use crate::crew::Page;
use crate::crew::background_listeners::WATCH_CHECKS_PER_PASS;
use crate::crew::checks::tail_lines_bytes;
use crate::crew::fixtures::audit_actions;
use crate::crew::tests::review::support::commit_all;
use crate::crew::tests::support::harness::{Script, Turn, World, report, world};
use crate::crew::watch::{CouldNotRun, WatchCheck, WatchFound, plan};
use crate::store::{NewBackground, WatchStateRow};
use crate::testing::run_git;

pub(in crate::crew::tests) const NOW: i64 = 1_800_000_000;
pub(in crate::crew::tests) const HOURS: u32 = 6;
pub(in crate::crew::tests) const BUCKET: i64 = HOURS as i64 * 3600;

pub(in crate::crew::tests) fn project(w: &World) -> String {
    w.core.store.thread(&w.lead).unwrap().project_id
}

pub(in crate::crew::tests) fn page() -> Page {
    Page::new(None, None).unwrap()
}

pub(in crate::crew::tests) fn watch_body(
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
pub(in crate::crew::tests) async fn watch(
    w: &World,
    name: &str,
    command: &str,
    on_failing: &str,
) -> String {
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

pub(in crate::crew::tests) fn status(w: &World, id: &str) -> wire::BackgroundWatchStatus {
    w.core.background_watch(id).unwrap()
}

pub(in crate::crew::tests) fn changes(w: &World, id: &str) -> Vec<wire::BackgroundWatchChange> {
    w.core.background_watch_changes(id, page()).unwrap().changes
}

pub(in crate::crew::tests) fn runs(w: &World, id: &str) -> Vec<wire::BackgroundRun> {
    w.core.background_runs(id, page()).unwrap().runs
}
/// The change row of that kind, found by the kind it records: a test names the change it caused, never its
/// place in the newest-first read or the order the fixture made it in.
pub(in crate::crew::tests) fn change_of_kind(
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
pub(in crate::crew::tests) fn needs_you_row(
    items: &[wire::NeedsYouItem],
    kind: wire::NeedsYouKind,
) -> &wire::NeedsYouItem {
    items
        .iter()
        .find(|item| item.kind == kind)
        .expect("the Needs you row of that kind")
}

/// The run in that state, found by the state it records: a test names the run it means, never its place in the
/// newest-first list.
pub(in crate::crew::tests) fn run_in_state(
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
pub(in crate::crew::tests) fn make_dirty(w: &World) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WROTE: AtomicUsize = AtomicUsize::new(0);
    let n = WROTE.fetch_add(1, Ordering::SeqCst);
    std::fs::write(w.repo.join("src/base.txt"), format!("changed {n}\n")).unwrap();
}

pub(in crate::crew::tests) fn make_clean(w: &World) {
    run_git(&w.repo, &["add", "."]);
    commit_all(&w.repo, "change");
}

/// A worker that never ends, so a run it started stays running.
pub(in crate::crew::tests) fn hung() -> Script {
    Arc::new(|_, _| Turn::Hang)
}

/// A worker that changes a file it may change and reports, as a real engine does.
fn good() -> Script {
    Arc::new(|n, root| {
        std::fs::write(root.join(format!("src/fix-{n}.txt")), "fixed\n").unwrap();
        Turn::Say(report("done"))
    })
}

pub(in crate::crew::tests) async fn tick(w: &World, now: i64) {
    w.core.crew_background_listeners_tick(now).await.unwrap();
}

pub(in crate::crew::tests) fn blank(crew: &str) -> WatchStateRow {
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

pub(in crate::crew::tests) fn ran(
    pass: bool,
    exit_code: Option<u32>,
    tail: Option<&str>,
) -> WatchCheck {
    WatchCheck {
        found: WatchFound::Ran { pass, exit_code },
        tail: tail.map(str::to_owned),
    }
}

pub(in crate::crew::tests) fn missing(why: CouldNotRun) -> WatchCheck {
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

/// A core whose config is `window_secs`, the debug-only override `ORBYN_CREW_WATCH_WINDOW_SECS` sets in the service.
#[cfg(debug_assertions)]
fn core_with_window(window_secs: Option<i64>) -> (crate::testing::TempDir, crate::app::Core) {
    let dir = crate::testing::TempDir::new();
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.crew_watch_window_secs = window_secs;
    let core = crate::app::Core::open(config).unwrap();
    (dir, core)
}

#[cfg(debug_assertions)]
#[test]
fn a_test_window_override_shortens_the_watch_window_and_its_claim_start() {
    let (_dir, core) = core_with_window(Some(60));
    let start = core.watch_window_start(NOW + 17, HOURS);
    assert_eq!(start, NOW.div_euclid(60) * 60);
    assert_eq!(core.watch_window_start(NOW + 59, HOURS), start);
    assert_eq!(core.watch_window_start(NOW + 60, HOURS), start + 60);
}

#[cfg(debug_assertions)]
#[test]
fn without_the_override_a_watch_window_is_every_hours() {
    let (_dir, core) = core_with_window(None);
    assert_eq!(
        core.watch_window_start(NOW + 17, HOURS),
        NOW.div_euclid(BUCKET) * BUCKET
    );
    assert_eq!(core.watch_window_start(NOW, 1), NOW.div_euclid(3600) * 3600);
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
    assert_eq!(
        failing.task_id.as_deref(),
        Some(tasks[0].0.id.as_str()),
        "the watch change carries the started task id"
    );
    assert_eq!(
        started.task_id.as_deref(),
        Some(tasks[0].0.id.as_str()),
        "the background run carries the started task id"
    );
    let detail = w.core.background_run_detail(&started.id).unwrap();
    assert_eq!(
        detail.task_id.as_deref(),
        Some(tasks[0].0.id.as_str()),
        "the run detail carries the started task id"
    );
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
async fn an_oscillating_watch_is_marked_flaky_without_marking_a_single_recovery() {
    let w = world(true, hung()).await;
    let id = watch(&w, "Flaky", "git diff --exit-code", "needs_you").await;

    // Baseline pass, then fail, then pass: 1 transition, not flaky.
    tick(&w, NOW).await;
    make_dirty(&w);
    tick(&w, NOW + BUCKET).await;
    make_clean(&w);
    tick(&w, NOW + 2 * BUCKET).await;
    assert!(
        !status(&w, &id).flaky,
        "a single failure and recovery is not flaky"
    );

    // Failing again makes 2 transitions (failing -> passing -> failing): flaky.
    make_dirty(&w);
    tick(&w, NOW + 3 * BUCKET).await;
    assert!(
        status(&w, &id).flaky,
        "oscillating pass/fail checks mark the watch flaky"
    );
}
