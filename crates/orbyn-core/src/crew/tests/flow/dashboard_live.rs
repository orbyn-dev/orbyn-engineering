//! The Crew dashboard read, continued (W12, row G18): the window, project and flag refusals, the "Right now" row and the project
//! menu's per-repository counts. The rig, its fixtures and the figures' own tests are in `dashboard`.

use std::sync::Arc;

use serde_json::json;

use crate::crew::tests::autopilot::watch::NOW;
use crate::crew::tests::flow::dashboard::{DAY, Rig, dump, rig, with_usage};
use crate::crew::tests::support::harness::{Turn, brief, key, world};
use crate::error::CoreError;
use crate::store::MergeRecord;
use orbyn_contracts as wire;

#[tokio::test]
async fn a_window_that_is_not_thirty_sixty_or_ninety_is_refused() {
    let r = rig().await;
    let now = crate::util::unix_now();
    for days in [Some(0), Some(45), Some(120)] {
        let refused = r.w.core.crew_dashboard(&r.project, days, 0, now);
        assert!(
            matches!(refused, Err(CoreError::Invalid(_))),
            "days {days:?} was accepted"
        );
    }
    // A UTC offset wider than any zone is refused too.
    assert!(matches!(
        r.w.core.crew_dashboard(&r.project, None, 900, now),
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn an_unknown_project_is_not_found() {
    let r = rig().await;
    let refused =
        r.w.core
            .crew_dashboard("project-that-is-not-here", None, 0, crate::util::unix_now());
    assert!(
        matches!(refused, Err(CoreError::NotFound(_))),
        "{refused:?}"
    );
}

#[tokio::test]
async fn the_read_is_not_found_while_crew_preview_is_off() {
    let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    let refused = w
        .core
        .crew_dashboard(&project, None, 0, crate::util::unix_now());
    assert!(
        matches!(refused, Err(CoreError::NotFound(_))),
        "{refused:?}"
    );
}

/// KC3: the "Right now" row is not a figure over the window. Its waits are the one needs-you field (a dismissed stop
/// leaves it and the window's merges stay put), and its Working count comes from the one working function.
#[tokio::test]
async fn the_live_row_reads_the_one_needs_you_field_and_the_one_working_function() {
    use orbyn_contracts::NeedsYouKind;

    let mut r = rig().await;
    // One merge in the window, whose task is still running (the rig hangs every worker).
    let merged = r
        .merge("src/live", NOW, "alpha", with_usage(None, None, None))
        .await;
    r.w.core
        .store
        .set_merge_needs_person(&merged, Some("The break needs a person."))
        .unwrap();
    // A worker that never ran waits too, and this one can be dismissed.
    let (answer, error) =
        r.w.start(
            brief(json!({
                "engine": { "id": "ghost", "assigned_by": "lead" },
                "files": [{ "path": "src/ghost/**", "mode": "write" }]
            })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");
    let ghost = answer["task"].as_str().unwrap().to_owned();

    let read = |days: Option<u32>| r.read(days, 0, NOW);
    let live = read(Some(30)).live;
    assert_eq!(
        live.needs_you
            .iter()
            .map(|w| (w.kind, w.count))
            .collect::<Vec<_>>(),
        [
            (NeedsYouKind::CouldNotStart, 1),
            (NeedsYouKind::MergeWaiting, 1)
        ],
        "both waits are the field's own items"
    );
    assert_eq!(
        live.working
            .iter()
            .map(|w| (w.why, w.count))
            .collect::<Vec<_>>(),
        [(wire::FlowWorking::Running, 1)],
        "the running worker is Working"
    );
    assert!(!live.truncated);

    // The live row ignores the 30, 60 and 90 day range at the same instant.
    assert_eq!(read(Some(30)).live, read(Some(60)).live);
    assert_eq!(read(Some(60)).live, read(Some(90)).live);

    // A dismissal hides the stop from the live row and moves no window figure.
    let window_merges = read(Some(30)).merges;
    r.w.core
        .crew_needs_you_dismiss(NeedsYouKind::CouldNotStart, &ghost, "user")
        .unwrap();
    let after = read(Some(30));
    assert_eq!(
        after.live.needs_you,
        vec![wire::CrewDashboardWaiting {
            kind: NeedsYouKind::MergeWaiting,
            count: 1
        }]
    );
    assert_eq!(
        after.merges, window_merges,
        "the window is not the live row"
    );
}
/// KC3 F5: the live row is one repository's. Another project's working task is not in this answer's Working count, and this
/// project's waits are not in the other project's.
#[tokio::test]
async fn the_live_row_counts_only_this_projects_workers_and_waits() {
    use orbyn_contracts::NeedsYouKind;

    let mut r = rig().await;
    // This project: one running worker (the rig hangs every worker) and one could-not-start wait.
    r.merge("src/live", NOW, "alpha", with_usage(None, None, None))
        .await;
    let (answer, error) =
        r.w.start(
            brief(json!({
                "engine": { "id": "ghost", "assigned_by": "lead" },
                "files": [{ "path": "src/ghost/**", "mode": "write" }]
            })),
            key(),
        )
        .await;
    assert!(!error, "{answer}");

    // Another project with a crew task of its own, running.
    let folder = r.w.repo.parent().unwrap().join("live-elsewhere");
    std::fs::create_dir_all(&folder).unwrap();
    let other =
        r.w.core
            .store
            .add_project(crate::store::NewProject {
                path: folder.to_str().unwrap(),
                name: "live-elsewhere",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
    let thread =
        r.w.core
            .store
            .create_thread(crate::store::NewThread {
                project_id: other.id.clone(),
                title: "Elsewhere".into(),
                engine: "alpha".into(),
                model: None,
                cwd: folder.to_str().unwrap().to_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
    let mut stamper = crate::crew::tests::support::fake::stamper();
    stamper.crew_id = orbyn_contracts::CrewId::new(thread.id.clone()).unwrap();
    let other_brief = stamper
        .brief(&crate::crew::tests::support::fake::draft(
            json!({ "outcome": "Elsewhere." }),
        ))
        .unwrap();
    let other_key = stamper.answer_key(&key(), &other_brief.id).unwrap();
    let other_task =
        r.w.core
            .store
            .create_crew_task(&other_brief, &other_key, "run-elsewhere")
            .unwrap();
    r.w.core
        .store
        .add_crew_run(other_task.id.as_str(), &thread.id, "worker-elsewhere")
        .unwrap();
    r.w.core
        .store
        .move_crew_task(other_task.id.as_str(), "routed", None)
        .unwrap();
    r.w.core
        .store
        .move_crew_task(other_task.id.as_str(), "running", None)
        .unwrap();

    let live = r.read(Some(30), 0, NOW).live;
    assert_eq!(
        live.working,
        vec![wire::CrewDashboardWorking {
            why: wire::FlowWorking::Running,
            count: 1
        }],
        "only this project's running worker"
    );
    assert_eq!(
        live.needs_you,
        vec![wire::CrewDashboardWaiting {
            kind: NeedsYouKind::CouldNotStart,
            count: 1
        }]
    );
    // The other project sees its own worker and none of this project's waits.
    let other_live =
        r.w.core
            .crew_dashboard(&other.id, Some(30), 0, NOW)
            .unwrap()
            .live;
    assert_eq!(
        other_live.working,
        vec![wire::CrewDashboardWorking {
            why: wire::FlowWorking::Running,
            count: 1
        }]
    );
    assert!(other_live.needs_you.is_empty(), "{other_live:?}");
}
/// KC3 F5: a passed task whose latest fix has not finished is Working (Fix) in the live row, from the one function, and stops
/// reading Working when the fix ends. The truth table answers for the surface too, not only for the pure function.
#[tokio::test]
async fn a_fix_in_flight_reads_working_in_the_live_row() {
    let r = rig().await;
    // A task of this project that already passed, and a fix of a review finding that has not started.
    let parent = r.task_with_outcome("A fix waits.", 1);
    let stamper = crate::crew::tests::support::fake::stamper();
    let fix_brief = stamper
        .brief(&crate::crew::tests::support::fake::draft(
            json!({ "outcome": "Fix the finding." }),
        ))
        .unwrap();
    let fix_key = stamper.answer_key(&key(), &fix_brief.id).unwrap();
    r.w.core
        .store
        .create_crew_task(&fix_brief, &fix_key, "run-fix-1")
        .unwrap();
    let finding = format!("sha256:{}", "f".repeat(64));
    {
        let conn = r.w.core.store.writer_for_test();
        conn.execute(
            "UPDATE crew_tasks SET state='passed' WHERE id = ?1",
            [parent.as_str()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO crew_findings (id, task_id, subject_id, lane, round, fingerprint, body)
             VALUES (?1, ?2, ?2, 'correctness', 1, 'fp', '{}')",
            rusqlite::params![finding, parent],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO crew_fixes (finding_id, subject_id, fix_task_id, fingerprint, created_at)
             VALUES (?1, ?2, ?3, 'fp', '2026-11-12T09:00:00Z')",
            rusqlite::params![finding, parent, fix_brief.id.as_str()],
        )
        .unwrap();
    }
    assert_eq!(
        r.read(Some(30), 0, NOW).live.working,
        vec![wire::CrewDashboardWorking {
            why: wire::FlowWorking::Fix,
            count: 1
        }]
    );

    // The fix is a task of its own with its own run, and it is running: still one worker, counted once, as a fix
    // (the fix task's own row must not add a second "running").
    r.w.core
        .store
        .add_crew_run(fix_brief.id.as_str(), &r.w.lead, "worker-fix")
        .unwrap();
    r.w.core
        .store
        .writer_for_test()
        .execute(
            "UPDATE crew_tasks SET state='running' WHERE id = ?1",
            [fix_brief.id.as_str()],
        )
        .unwrap();
    assert_eq!(
        r.read(Some(30), 0, NOW).live.working,
        vec![wire::CrewDashboardWorking {
            why: wire::FlowWorking::Fix,
            count: 1
        }]
    );

    // The fix ends: the same read counts no worker.
    r.w.core
        .store
        .writer_for_test()
        .execute(
            "UPDATE crew_tasks SET state='passed' WHERE id = ?1",
            [fix_brief.id.as_str()],
        )
        .unwrap();
    assert!(r.read(Some(30), 0, NOW).live.working.is_empty());
}

// The project menu's counts (issue 975: "per-project merge counts in the project menu", which "needs a read of every
// repository first"). One read answers every repository the service lists, so the menu never makes a request per
// repository before it can name a count.

/// A second repository with one crew task of its own and its merge at `merged`: the counts read spans every
/// repository, so a test needs a merge whose task was led from a project that is not the rig's.
fn merged_elsewhere(r: &Rig, name: &str, merged: i64) -> String {
    let folder = r.w.repo.parent().unwrap().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    let other =
        r.w.core
            .store
            .add_project(crate::store::NewProject {
                path: folder.to_str().unwrap(),
                name,
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
    let thread =
        r.w.core
            .store
            .create_thread(crate::store::NewThread {
                project_id: other.id.clone(),
                title: "Elsewhere".into(),
                engine: "alpha".into(),
                model: None,
                cwd: folder.to_str().unwrap().to_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
    let mut stamper = crate::crew::tests::support::fake::stamper();
    stamper.crew_id = orbyn_contracts::CrewId::new(thread.id.clone()).unwrap();
    let draft = crate::crew::tests::support::fake::draft(json!({ "outcome": "Elsewhere." }));
    let task_brief = stamper.brief(&draft).unwrap();
    let sealed = stamper.answer_key(&key(), &task_brief.id).unwrap();
    let task =
        r.w.core
            .store
            .create_crew_task(&task_brief, &sealed, &format!("run-{name}"))
            .unwrap();
    r.w.core
        .store
        .add_crew_run(task.id.as_str(), &thread.id, "worker-elsewhere")
        .unwrap();
    r.w.core
        .store
        .add_crew_merge(&MergeRecord {
            id: 0,
            task_id: task.id.clone(),
            crew_id: task.crew_id.clone(),
            repo: folder.to_string_lossy().into_owned(),
            branch: "fake-main".into(),
            before_commit: format!("{:040x}", 2),
            merge_commit: format!("{:040x}", 3),
            candidate: format!("{:040x}", 3),
            risk: "medium".into(),
            reasons: json!(["ordinary feature work"]),
            areas: vec!["src/elsewhere".into()],
            engine: "alpha".into(),
            mode: "full".into(),
            files: 1,
            lines: 1,
            proof: json!({}),
            not_verified: json!([]),
            merged_unix: merged,
            due_unix: None,
            review_state: "waiting".into(),
            comment: None,
            watch: "unknown".into(),
            reverted_commit: None,
            reverted_reason: None,
            needs_person: None,
        })
        .unwrap();
    other.id
}

/// A repository the person has never used Crew in: a project, no task, no merge.
fn unused_project(r: &Rig, name: &str) -> String {
    let folder = r.w.repo.parent().unwrap().join(name);
    std::fs::create_dir_all(&folder).unwrap();
    r.w.core
        .store
        .add_project(crate::store::NewProject {
            path: folder.to_str().unwrap(),
            name,
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id
}

/// The count a read answers for one repository.
fn count_of(answer: &wire::CrewDashboardProjects, project: &str) -> u32 {
    answer
        .projects
        .iter()
        .find(|row| row.project == project)
        .unwrap_or_else(|| panic!("a row for project {project}"))
        .merges
}

/// Every repository the service lists is a row, its own merges are the count, and the window is the one asked: the
/// figure is the same one the one-repository dashboard read answers, so the menu and the page never disagree.
#[tokio::test]
async fn the_projects_read_counts_every_repository_and_only_the_window() {
    let mut r = rig().await;
    let now = crate::util::unix_now();
    r.merge("src/a/**", now - 2 * DAY, "alpha", json!({})).await;
    r.merge("src/b/**", now - 40 * DAY, "alpha", json!({}))
        .await; // inside 60, outside 30
    r.merge("src/c/**", now - 100 * DAY, "alpha", json!({}))
        .await; // outside every window
    let elsewhere = merged_elsewhere(&r, "counts-elsewhere", now - DAY);
    let unused = unused_project(&r, "counts-unused");

    for (days, merges) in [(Some(30), 1), (Some(60), 2), (Some(90), 2)] {
        let answer = r.w.core.crew_dashboard_projects(days, now).unwrap();
        assert_eq!(
            answer.days,
            days.unwrap(),
            "the window asked is the one read"
        );
        assert_eq!(
            count_of(&answer, &r.project),
            merges,
            "days {days:?}: only the window's merges are counted"
        );
        assert_eq!(
            merges,
            r.read(days, 0, now).merges,
            "days {days:?}: the menu's count is the page's own figure"
        );
        // A second repository's merge is its own row, never added to another's.
        assert_eq!(count_of(&answer, &elsewhere), 1);
        assert_eq!(
            count_of(&answer, &unused),
            0,
            "no Crew use is zero, never left out"
        );
        assert!(!answer.truncated);
        assert!(answer.as_of > 0);
    }
    let answer = r.w.core.crew_dashboard_projects(None, now).unwrap();
    assert_eq!(answer.days, 60, "60 days when none is asked");

    // Every repository the service lists has a row, and no other row is invented.
    let listed: Vec<String> =
        r.w.core
            .store
            .list_projects()
            .unwrap()
            .into_iter()
            .map(|project| project.id)
            .collect();
    let mut rows: Vec<String> = answer
        .projects
        .iter()
        .map(|row| row.project.clone())
        .collect();
    let mut expected = listed.clone();
    rows.sort();
    expected.sort();
    assert_eq!(rows, expected);
}

/// A window the dashboard does not serve is refused, and with Crew Preview off the read is not there at all.
#[tokio::test]
async fn the_projects_read_refuses_a_window_it_does_not_serve_and_the_flag_being_off() {
    let r = rig().await;
    let now = crate::util::unix_now();
    for days in [Some(0), Some(45), Some(120)] {
        assert!(
            matches!(
                r.w.core.crew_dashboard_projects(days, now),
                Err(CoreError::Invalid(_))
            ),
            "days {days:?} was accepted"
        );
    }
    let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
    let refused = w
        .core
        .crew_dashboard_projects(None, crate::util::unix_now());
    assert!(
        matches!(refused, Err(CoreError::NotFound(_))),
        "{refused:?}"
    );
}

/// The count read changes no row of any table: it is a read of records the queue already wrote.
#[tokio::test]
async fn the_projects_read_writes_nothing() {
    let mut r = rig().await;
    let now = crate::util::unix_now();
    r.merge("src/a/**", now - DAY, "alpha", json!({})).await;
    merged_elsewhere(&r, "counts-writes", now - DAY);
    let before = dump(&r);
    let answer = r.w.core.crew_dashboard_projects(None, now).unwrap();
    assert_eq!(dump(&r), before, "the read changed no row of any table");
    assert_eq!(answer.projects.len(), 2);
}

/// A repository list longer than one answer holds is cut and says so, so the menu can say the count is partial
/// rather than draw an incomplete list as complete.
#[tokio::test]
async fn the_projects_read_says_when_the_menu_lists_more_repositories_than_one_answer_holds() {
    let r = rig().await;
    let now = crate::util::unix_now();
    unused_project(&r, "counts-second");
    let full = r.w.core.crew_dashboard_projects(None, now).unwrap();
    assert_eq!(full.projects.len(), 2);
    assert!(!full.truncated);
    let cut =
        r.w.core
            .crew_dashboard_projects_with_cap(None, now, 1)
            .unwrap();
    assert_eq!(cut.projects.len(), 1);
    assert!(cut.truncated, "a cut list says so");
}

/// The records cannot be read: the answer is the contract's `history_unreadable`, never an empty menu, which would
/// read as "this device has no merges at all".
#[tokio::test]
async fn the_projects_read_answers_history_unreadable_when_the_records_cannot_be_read() {
    let r = rig().await;
    r.w.core.store.break_crew_dashboard_for_test();
    let refused =
        r.w.core
            .crew_dashboard_projects(None, crate::util::unix_now());
    assert!(
        matches!(
            refused,
            Err(CoreError::Refused {
                code: "history_unreadable",
                ..
            })
        ),
        "{refused:?}"
    );
}

/// M23: the dashboard's Idle is the repository's state: no Crew work ever is "no workers yet", a worker at work is not
/// idle, and finished work with nothing waiting is.
#[tokio::test]
async fn the_live_row_is_idle_only_after_work_that_has_finished_with_nothing_waiting() {
    let mut r = rig().await;
    assert!(
        !r.read(Some(30), 0, NOW).live.idle,
        "a repository that never ran a task has no workers yet"
    );
    let merged = r
        .merge("src/idle", NOW, "alpha", with_usage(None, None, None))
        .await;
    // The rig leaves the worker running, so the repository is working, not idle.
    assert!(!r.read(Some(30), 0, NOW).live.idle, "a worker is at work");
    // Finish it and acknowledge its merge's review: nothing works and nothing waits.
    r.w.core
        .store
        .writer_for_test()
        .execute(
            "UPDATE crew_tasks SET state = 'passed' WHERE id = ?1",
            [&merged],
        )
        .unwrap();
    let live = r.read(Some(30), 0, NOW).live;
    assert!(live.working.is_empty(), "{live:?}");
    assert!(live.needs_you.is_empty(), "{live:?}");
    assert!(
        live.idle,
        "finished work and nothing waiting is idle: {live:?}"
    );
}
