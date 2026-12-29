//! Watches, second half (see `background_watch`): the runner in the checkout, the read page and history, streaks of checks that
//! could not run, turning a watch off and on, and the refused starts a failing check records. Fake engines and real git.

use std::collections::BTreeMap;
use std::time::Duration;

use orbyn_contracts as wire;
use serde_json::json;

use crate::crew::BackgroundEnd;
use crate::crew::background_daily::local_day_and_reset;
use crate::crew::tests::background::watch::{
    BUCKET, HOURS, NOW, blank, change_of_kind, changes, hung, make_clean, make_dirty, missing,
    needs_you_row, page, project, ran, run_in_state, runs, status, tick, watch, watch_body,
};
use crate::crew::tests::support::harness::{World, world};
use crate::crew::watch::{CouldNotRun, WatchFound, plan, refusal_sentence};
use crate::store::NewBackground;
use crate::testing::run_git;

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

/// One refused start: its change row, its sentence and the Needs you rows it keeps raised. `live` names the rows the
/// world's own state adds beside the watch's own, in the order the inbox lists them after it: the live low-disk pause
/// raises one per scoped project below the floor before any start fails. The words are code-owned, so they never carry a
/// path, the crew's name or the command.
fn assert_refused_start(
    w: &World,
    id: &str,
    crew_name: &str,
    row: &wire::BackgroundWatchChange,
    code: &str,
    sentence: &str,
    live: &[String],
) -> Vec<wire::NeedsYouItem> {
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
    // Compare the exact row set regardless of wall-clock order between the fixed test timestamp
    // and the project's live created_at, so a third row or a missing row still fails after 2027.
    let mut actual: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
    actual.sort_unstable();
    let mut expected = vec![id];
    expected.extend(live.iter().map(String::as_str));
    expected.sort_unstable();
    assert_eq!(
        actual, expected,
        "the refused start keeps its Needs you row, and only the rows this world adds: {items:?}"
    );
    let item = needs_you_row(&items, wire::NeedsYouKind::WatchFailing);
    assert_eq!(item.crew_id.as_deref(), Some(id));
    assert!(
        item.code.is_none(),
        "the watch's own row names its kind, not a refusal code"
    );
    items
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
    // The live low-disk pause in `Core::crew_needs_you` (needs_you.rs) adds one row per scoped project whose volume is
    // under the floor, beside this start's own refused row, because it warns before any start fails; `set_free_for_test`
    // above fakes 3.5 GiB on the project's volume, so the project's row is here too. The one-row expectation this
    // replaced predated that pause.
    let live = format!("disk-low:{}", project(&w));
    let items = assert_refused_start(
        &w,
        &id,
        "Low disk",
        &row,
        "disk_low",
        "Not started: not enough free space. Free space and try again.",
        std::slice::from_ref(&live),
    );
    let paused = needs_you_row(&items, wire::NeedsYouKind::CouldNotStart);
    assert_eq!(paused.id, live, "the project's live row, not the watch's");
    assert_eq!(paused.code.as_deref(), Some("disk_low"));
    assert_eq!(
        paused.free_bytes,
        Some(7 * GIB / 2),
        "the test's own fake free space, not the host's"
    );
    assert_eq!(paused.floor_gb, Some(5));
    assert!(
        !paused.dismissible,
        "the live pause clears when space returns, not by dismissal"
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
        &[],
    );
}

#[tokio::test]
async fn a_refused_start_in_an_untrusted_folder_records_the_code_and_sentence() {
    let w = world(true, hung()).await;
    let id = prepared_template_watch(&w, "Untrusted").await;
    w.core
        .store
        .writer_for_test()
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
        &[],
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
        &[],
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
        &[],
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
        &[],
    );
}
