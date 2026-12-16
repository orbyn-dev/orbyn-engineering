//! Resume after restart (KC8): one resume for a builder or fix task, a stop for everyone else,
//! and off time out of the budget.

use std::sync::Arc;

use orbyn_contracts::{AuditEvent, CreateThread, ModelSelection, NeedsYouKind, StopDetail};
use rusqlite::params;
use serde_json::json;

use crate::crew::tests::support::harness::{Turn, World, brief, key, world};
use crate::crew::{Page, WORKER_STOPPED_TWICE};
use crate::store::ResumeOutcome;

const DAY: i64 = 24 * 60 * 60;

fn page() -> Page {
    Page::new(None, None).unwrap()
}

/// An idle worker thread in the lead's project, as a restart leaves one.
async fn idle_thread(w: &World, title: &str) -> String {
    let project = w.core.store.thread(&w.lead).unwrap().project_id;
    w.core
        .create_thread(CreateThread {
            project_id: Some(project),
            engine: "alpha".into(),
            model: None,
            title: Some(title.to_owned()),
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: Default::default(),
            branch_name_seed: None,
        })
        .await
        .unwrap()
        .id
}

/// A `running` task with a worker and nothing active. It is what a restart leaves behind.
async fn dead_task(w: &World, member: &str, minutes: u32) -> (String, String, String) {
    use crate::crew::tests::fake::stamper;
    let s = stamper();
    let draft = brief(json!({
        "outcome": "Resume after a restart.",
        "files": [],
        "budget": { "turns": 20, "minutes": minutes },
    }));
    let brief = s.brief(&draft).unwrap();
    let answer_key = s.answer_key(&key(), &brief.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&brief, &answer_key, &crate::util::new_id())
        .unwrap();
    w.core
        .store
        .add_crew_run(&task.id, &w.lead, member)
        .unwrap();
    let thread = idle_thread(w, "worker").await;
    let cwd = w.core.store.thread(&w.lead).unwrap().cwd;
    w.core
        .store
        .set_crew_worker(&task.id, &thread, &cwd, None)
        .unwrap();
    for step in ["routed", "running"] {
        w.core.store.move_crew_task(&task.id, step, None).unwrap();
    }
    (task.id, thread, answer_key.id.as_str().to_owned())
}

fn audits(w: &World, task: &str, action: &str) -> Vec<AuditEvent> {
    w.core
        .store
        .list_audit(None, 1000)
        .unwrap()
        .into_iter()
        .filter(|row| row.target == task && row.action == action)
        .collect()
}

/// The one audit row `task` recorded for `action`, unpacked from the store's list rather than read by place.
/// A missing row or a second one fails here by the action the test asked for.
fn one_audit(w: &World, task: &str, action: &str) -> AuditEvent {
    let mut rows = audits(w, task, action);
    assert_eq!(rows.len(), 1, "one {action} audit for the task: {rows:?}");
    rows.pop().expect("the task's one audit row")
}

fn set_times(w: &World, task: &str, created: i64, updated: i64) {
    w.core
        .store
        .reader()
        .execute(
            "UPDATE crew_tasks SET created_at = ?2, updated_at = ?3 WHERE id = ?1",
            params![
                task,
                crate::util::format_unix(created),
                crate::util::format_unix(updated)
            ],
        )
        .unwrap();
}

#[tokio::test]
async fn a_running_builder_resumes_once_with_its_key_and_attempt() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, worker, key_id) = dead_task(&w, "worker-resume", 30).await;
    w.core.recover_crew_tasks().await;

    let task = w.task(&id);
    assert_eq!(task.state, "running");
    assert_eq!(task.stop_reason, None);
    assert_eq!(task.stop_detail, None);
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!((run.resume_count, run.attempts), (1, 1));
    assert!(run.resumed_at.is_some(), "the resume time is stored");
    assert!(
        run.downtime_secs <= 2,
        "a live task has no off time beyond a second boundary"
    );

    let resumed = one_audit(&w, &id, "crew.task.resumed");
    assert_eq!(
        (resumed.actor.as_str(), resumed.source.as_str()),
        ("core", "core")
    );
    assert_eq!(
        resumed.detail,
        json!({ "round": 1, "member": "worker-resume" })
    );
    assert!(audits(&w, &id, "crew.task.restart_stopped").is_empty());

    // The same answer key, and one resume brief on the same worker thread.
    assert_eq!(
        w.core
            .store
            .crew_answer_key(&id)
            .unwrap()
            .unwrap()
            .id
            .as_str(),
        key_id
    );
    w.until("the resume prompt starts", |w| {
        !w.sent_to(&worker).is_empty()
    })
    .await;
    let prompts = w.sent_to(&worker);
    assert_eq!(prompts.len(), 1, "one resume brief on the worker thread");
    let prompt = prompts.first().expect("the restart's one resume brief");
    assert!(prompt.contains("lost when Orbyn restarted"), "{prompt}");
    assert!(prompt.contains("call crew_report again"), "{prompt}");
    assert!(prompt.contains("last verified round (round 1)"), "{prompt}");
    assert!(!prompt.contains(&key_id), "the brief held the key id");
}

#[tokio::test]
async fn a_second_restart_stops_the_task_without_another_resume() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, first, _) = dead_task(&w, "worker-twice", 30).await;
    w.core.recover_crew_tasks().await;
    assert_eq!(w.task(&id).state, "running");
    w.until("the first resume starts", |w| !w.sent_to(&first).is_empty())
        .await;

    // The next restart leaves the same task with a dead worker again.
    let second = idle_thread(&w, "worker-again").await;
    let cwd = w.core.store.thread(&w.lead).unwrap().cwd;
    w.core
        .store
        .set_crew_worker(&id, &second, &cwd, None)
        .unwrap();
    w.core.recover_crew_tasks().await;

    let task = w.task(&id);
    assert_eq!(task.state, "stopped");
    assert_eq!(task.stop_reason.as_deref(), Some("engine_error"));
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!((run.resume_count, run.attempts), (1, 1));
    assert_eq!(
        one_audit(&w, &id, "crew.task.restart_stopped").detail,
        json!({ "why": "already_resumed" })
    );
    assert_eq!(audits(&w, &id, "crew.task.resumed").len(), 1);
    assert!(w.sent_to(&second).is_empty(), "no second resume was sent");

    // Old readers see the stop they always saw; the typed detail names the second death for the new readers.
    assert_eq!(task.stop_detail.as_deref(), Some(WORKER_STOPPED_TWICE));
    let old: (String, Option<String>) = w
        .core
        .store
        .reader()
        .query_row(
            "SELECT state, stop_reason FROM crew_tasks WHERE id = ?1",
            [&id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (old.0.as_str(), old.1.as_deref()),
        ("stopped", Some("engine_error"))
    );

    // The Flow row and the board card carry the typed word.
    let crew = task.crew_id.clone();
    let rows = w
        .core
        .crew_flow_tasks(&crew, None, None, None, page())
        .unwrap();
    let row = rows
        .tasks
        .iter()
        .find(|row| row.id == id)
        .expect("the task's Flow row");
    assert_eq!(row.stop_detail, Some(StopDetail::WorkerStoppedTwice));
    let board = w
        .core
        .crew_flow_board(&crew, None, None, None, None, None, page())
        .unwrap();
    let card = board
        .columns
        .iter()
        .flat_map(|column| &column.cards)
        .find(|card| card.id == id)
        .expect("the task's board card");
    assert_eq!(card.stop_reason.as_deref(), Some("engine_error"));
    assert_eq!(card.stop_detail, Some(StopDetail::WorkerStoppedTwice));

    // One needs-you item names it, and only one.
    let ours: Vec<_> = w
        .core
        .crew_needs_you()
        .unwrap()
        .items
        .into_iter()
        .filter(|item| item.id == id)
        .collect();
    assert_eq!(ours.len(), 1, "one item for the task");
    let item = ours.first().expect("the task's one needs-you item");
    assert_eq!(item.kind, NeedsYouKind::WorkerStoppedTwice);
}

#[tokio::test]
async fn a_reviewer_lane_stops_without_a_resume() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, worker, _) = dead_task(&w, "reviewer-abc", 30).await;
    w.core.recover_crew_tasks().await;

    let task = w.task(&id);
    assert_eq!(task.state, "stopped");
    assert_eq!(task.stop_reason.as_deref(), Some("engine_error"));
    assert_eq!(task.stop_detail, None);
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!((run.resume_count, run.attempts), (0, 0));
    assert!(run.resumed_at.is_none());
    assert_eq!(
        one_audit(&w, &id, "crew.task.restart_stopped").detail,
        json!({ "why": "reviewer" })
    );
    assert!(audits(&w, &id, "crew.task.resumed").is_empty());
    assert!(w.sent_to(&worker).is_empty());
    assert!(
        w.core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .all(|item| item.id != id),
        "a reviewer's stop is not the second-death wait"
    );
}

#[tokio::test]
async fn a_not_resumable_member_stops_without_a_stop_detail() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, worker, _) = dead_task(&w, "member-01", 30).await;
    w.core.recover_crew_tasks().await;

    let task = w.task(&id);
    assert_eq!(task.state, "stopped");
    assert_eq!(task.stop_reason.as_deref(), Some("engine_error"));
    assert_eq!(task.stop_detail, None);
    assert_eq!(
        one_audit(&w, &id, "crew.task.restart_stopped").detail,
        json!({ "why": "not_resumable" })
    );
    assert!(audits(&w, &id, "crew.task.resumed").is_empty());
    assert!(w.sent_to(&worker).is_empty());
    assert!(
        w.core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .all(|item| item.id != id),
        "a stop with no typed detail is not the second-death wait"
    );
}

#[tokio::test]
async fn downtime_is_free_for_the_timer() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, _, _) = dead_task(&w, "worker-down", 60).await;
    let now = crate::util::unix_now();
    let created = now - 3 * DAY;
    let last = created + 10 * 60;
    set_times(&w, &id, created, last);

    w.core.recover_crew_tasks().await;

    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!(run.resume_count, 1);
    let expected = 3 * DAY - 10 * 60;
    assert!(
        (expected - 5..=expected + 5).contains(&run.downtime_secs),
        "the off time is stored: {} vs {expected}",
        run.downtime_secs
    );
    // The task spent ten minutes before the restart, so fifty of its sixty remain.
    let task = w.task(&id);
    let left = crate::crew::verify::budget_left_after_downtime(
        &task.created_at,
        60,
        crate::util::unix_now(),
        run.downtime_secs,
    );
    assert!(
        (49 * 60..=50 * 60).contains(&left.as_secs()),
        "the timer keeps the fifty minutes: {}s",
        left.as_secs()
    );
}

#[tokio::test]
async fn a_budget_spent_before_the_restart_stops_budget() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, worker, _) = dead_task(&w, "worker-spent", 30).await;
    let now = crate::util::unix_now();
    set_times(&w, &id, now - 2 * 60 * 60, now - 31 * 60);

    w.core.recover_crew_tasks().await;

    let task = w.task(&id);
    assert_eq!(task.state, "stopped");
    assert_eq!(task.stop_reason.as_deref(), Some("budget"));
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!((run.resume_count, run.attempts), (0, 0));
    assert!(audits(&w, &id, "crew.task.resumed").is_empty());
    assert!(audits(&w, &id, "crew.task.restart_stopped").is_empty());
    assert!(w.sent_to(&worker).is_empty());
}

#[tokio::test]
async fn a_failed_resume_recheck_writes_nothing() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, _, _) = dead_task(&w, "worker-recheck", 30).await;
    {
        let conn = w.core.store.reader();
        conn.execute(
            "UPDATE crew_runs SET resume_count = 1 WHERE task_id = ?1",
            params![id],
        )
        .unwrap();
    }
    let before = w.core.store.crew_run(&id).unwrap().unwrap();
    match w.core.store.resume_crew_task(&id).unwrap() {
        ResumeOutcome::Refused("already_resumed") => {}
        _ => panic!("the second resume was not refused"),
    }
    let after = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!(after, before, "the refused resume wrote no column");
    assert_eq!(w.task(&id).state, "running");
    assert!(audits(&w, &id, "crew.task.resumed").is_empty());
    assert!(audits(&w, &id, "crew.task.restart_stopped").is_empty());
}

#[tokio::test]
async fn a_resume_brief_that_cannot_be_sent_stops_send_failed() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, _, _) = dead_task(&w, "worker-gone", 30).await;
    {
        let conn = w.core.store.reader();
        conn.execute(
            "UPDATE crew_runs SET worker_thread_id = 'thread-that-does-not-exist' WHERE task_id = ?1",
            params![id],
        )
        .unwrap();
    }

    w.core.recover_crew_tasks().await;

    let task = w.task(&id);
    assert_eq!(task.state, "stopped");
    assert_eq!(task.stop_reason.as_deref(), Some("engine_error"));
    assert_eq!(task.stop_detail, None);
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!((run.resume_count, run.attempts), (1, 1));
    assert_eq!(
        one_audit(&w, &id, "crew.task.restart_stopped").detail,
        json!({ "why": "send_failed" })
    );
    assert!(
        w.core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .all(|item| item.id != id),
        "a resume that could not be sent is not the second-death wait"
    );
}

#[tokio::test]
async fn a_restart_on_the_exact_budget_boundary_stops_without_a_resume() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, worker, _) = dead_task(&w, "worker-edge", 30).await;
    // The newest recorded event is the second the thirty minutes ran out: exactly nothing is left. The
    // boundary is the case, not a budget blown long ago (that is a_budget_spent_before_the_restart...):
    // one second earlier would be a resume and one second of clock drift would hide an off-by-one.
    let created = crate::util::unix_now() - 2 * DAY;
    let last = created + 30 * 60;
    set_times(&w, &id, created, last);

    w.core.recover_crew_tasks().await;

    let task = w.task(&id);
    assert_eq!(task.state, "stopped");
    assert_eq!(task.stop_reason.as_deref(), Some("budget"));
    assert_eq!(task.stop_detail, None);
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!(
        (run.resume_count, run.attempts),
        (0, 0),
        "one resume then a turn were counted"
    );
    assert!(run.resumed_at.is_none());
    assert!(audits(&w, &id, "crew.task.resumed").is_empty());
    assert!(audits(&w, &id, "crew.task.restart_stopped").is_empty());
    assert!(w.sent_to(&worker).is_empty(), "no turn was sent");
}

#[tokio::test]
async fn a_crash_between_the_resume_commit_and_the_prompt_stops_once() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, worker, _) = dead_task(&w, "worker-crash", 30).await;
    // A restart commits the one resume (resume_crew_task) and then dies before the worker's prompt is
    // queued: the task is left running with nothing on the worker and the one resume already spent. A crash
    // at that instruction boundary cannot be injected into the process, so the test takes the commit itself,
    // which is exactly what recover calls, and skips only the send that would follow it.
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!((run.resume_count, run.attempts), (0, 0));
    match w.core.store.resume_crew_task(&id).unwrap() {
        ResumeOutcome::Resumed { task, .. } => assert_eq!(task.state, "running"),
        ResumeOutcome::Refused(why) => panic!("the resume was refused: {why}"),
        ResumeOutcome::NotInFlight => panic!("the task was not in flight"),
    }
    assert_eq!(w.task(&id).state, "running");
    assert!(
        w.core.store.list_queue(&worker).unwrap().is_empty(),
        "the prompt never reached the worker"
    );

    // The next start must not resume it a second time (a second turn for one resume): the one resume is
    // spent, so it stops the task as the second death and tells the person, with no prompt sent.
    w.core.recover_crew_tasks().await;

    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!(
        (run.resume_count, run.attempts),
        (1, 1),
        "the resume was taken again"
    );
    assert_eq!(audits(&w, &id, "crew.task.resumed").len(), 1);
    let task = w.task(&id);
    assert_eq!(task.state, "stopped");
    assert_eq!(task.stop_reason.as_deref(), Some("engine_error"));
    assert_eq!(task.stop_detail.as_deref(), Some(WORKER_STOPPED_TWICE));
    let stopped = audits(&w, &id, "crew.task.restart_stopped");
    assert_eq!(stopped.len(), 1);
    assert_eq!(stopped[0].detail, json!({ "why": "already_resumed" }));
    assert!(w.sent_to(&worker).is_empty(), "no second turn was sent");
    assert!(
        w.core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .any(|item| item.id == id),
        "the person is asked about the second death"
    );
}

/// A message left on the worker with no run to start it: what a restart leaves behind a tool approval it took away.
fn strand(w: &World, worker: &str) {
    w.core
        .store
        .enqueue(
            worker,
            "stale resume brief",
            &[],
            &ModelSelection::default(),
        )
        .unwrap();
    assert_eq!(w.core.store.list_queue(worker).unwrap().len(), 1);
}

#[tokio::test]
async fn a_queue_stranded_behind_a_dead_run_does_not_hold_the_first_resume() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, worker, _) = dead_task(&w, "worker-stranded", 30).await;
    strand(&w, &worker);
    w.core.recover_crew_tasks().await;

    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!((run.resume_count, run.attempts), (1, 1), "resumed once");
    assert_eq!(w.task(&id).state, "running");
    w.until("the resume brief starts", |w| {
        !w.sent_to(&worker).is_empty()
    })
    .await;
    let prompts = w.sent_to(&worker);
    assert_eq!(prompts.len(), 1, "only the resume brief ran: {prompts:?}");
    assert!(
        prompts
            .iter()
            .all(|p| p.contains("lost when Orbyn restarted")),
        "{prompts:?}"
    );
}

#[tokio::test]
async fn a_queue_stranded_after_the_one_resume_stops_the_task_instead_of_waiting() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, worker, _) = dead_task(&w, "worker-stranded-twice", 30).await;
    // The first restart spent the one resume; the second finds its prompt stranded on the worker.
    match w.core.store.resume_crew_task(&id).unwrap() {
        ResumeOutcome::Resumed { .. } => {}
        ResumeOutcome::Refused(why) => panic!("the resume was refused: {why}"),
        ResumeOutcome::NotInFlight => panic!("the task was not in flight"),
    }
    strand(&w, &worker);
    w.core.recover_crew_tasks().await;

    let task = w.task(&id);
    assert_eq!(task.state, "stopped");
    assert_eq!(task.stop_reason.as_deref(), Some("engine_error"));
    assert_eq!(
        one_audit(&w, &id, "crew.task.restart_stopped").detail,
        json!({ "why": "already_resumed" })
    );
    assert!(
        w.core.store.list_queue(&worker).unwrap().is_empty(),
        "the stranded message was cleared"
    );
    assert!(w.sent_to(&worker).is_empty(), "nothing ran on the worker");
}

#[tokio::test]
async fn the_task_ledger_reads_the_resume_then_the_second_death_oldest_first() {
    use orbyn_contracts::CrewTaskLedgerKind as Kind;
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, first, _) = dead_task(&w, "worker-ledger", 30).await;
    w.core.recover_crew_tasks().await;
    w.until("the first resume starts", |w| !w.sent_to(&first).is_empty())
        .await;
    let second = idle_thread(&w, "worker-ledger-again").await;
    let cwd = w.core.store.thread(&w.lead).unwrap().cwd;
    w.core
        .store
        .set_crew_worker(&id, &second, &cwd, None)
        .unwrap();
    w.core.recover_crew_tasks().await;

    // A row the ledger does not show, and one with text in it: neither is read.
    w.core
        .store
        .append_audit(&crate::store::AuditRecord {
            actor: "core".into(),
            action: "crew.task.start_from_brief".into(),
            target: id.clone(),
            decision: None,
            source: "core".into(),
            thread_id: None,
            run_id: None,
            detail: json!({ "note": "sk-secret-text" }),
        })
        .unwrap();

    let ledger = w.core.crew_task_ledger(&id, page()).unwrap();
    assert_eq!(ledger.task_id, id);
    let kinds: Vec<Kind> = ledger.lines.iter().map(|line| line.kind).collect();
    let resumed = kinds.iter().position(|k| *k == Kind::Resumed).unwrap();
    let stopped = kinds
        .iter()
        .position(|k| *k == Kind::RestartStopped)
        .unwrap();
    assert!(resumed < stopped, "oldest first: {kinds:?}");
    assert_eq!(ledger.lines[resumed].round, Some(1));
    assert_eq!(
        ledger.lines[stopped].why.as_deref(),
        Some("already_resumed")
    );
    assert_eq!(ledger.total as usize, ledger.lines.len());
    assert_eq!(ledger.next_offset, None);
    let ids: Vec<i64> = ledger.lines.iter().map(|line| line.id).collect();
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(
        !serde_json::to_string(&ledger)
            .unwrap()
            .contains("sk-secret-text")
    );

    // A page of one says where the next starts, and a task nothing stored is not found.
    let one = w
        .core
        .crew_task_ledger(&id, Page::new(Some(1), None).unwrap())
        .unwrap();
    assert_eq!((one.lines.len(), one.next_offset), (1, Some(1)));
    assert!(matches!(
        w.core.crew_task_ledger("sha256:none", page()),
        Err(crate::error::CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn recover_crew_tasks_skips_worker_with_uncertain_in_flight_tool_effects() {
    use crate::crew::tests::fake::stamper;
    use orbyn_contracts::{AgUiEvent, WorkspaceSetup};

    let dir = crate::testing::TempDir::new();
    let data = dir.path().join("data");
    let root = crate::testing::library(&dir.path().join("library"));
    let make_config = || {
        let mut config = crate::CoreConfig::new(data.clone(), "http://127.0.0.1:1".into());
        config.crew_preview = true;
        config.crew_confine_workers = false;
        config.engines.lookup_latest = false;
        config.engines.update_timeout = std::time::Duration::from_secs(30);
        config
    };

    let first = crate::app::Core::open(make_config()).unwrap();
    first
        .workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = first.new_project("project", false, None).await.unwrap();
    first.store.trust_project(&project.id, "t").unwrap();

    let lead = first
        .create_thread(CreateThread {
            project_id: Some(project.id.clone()),
            engine: "codex".into(),
            model: None,
            title: Some("lead".into()),
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: Default::default(),
            branch_name_seed: None,
        })
        .await
        .unwrap();
    let worker = first
        .create_thread(CreateThread {
            project_id: Some(project.id),
            engine: "codex".into(),
            model: None,
            title: Some("worker".into()),
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: Default::default(),
            branch_name_seed: None,
        })
        .await
        .unwrap();

    let s = stamper();
    let draft = brief(json!({
        "outcome": "Resume after a restart.",
        "files": [],
        "budget": { "turns": 20, "minutes": 30 },
    }));
    let b = s.brief(&draft).unwrap();
    let answer_key = s.answer_key(&key(), &b.id).unwrap();
    let task = first
        .store
        .create_crew_task(&b, &answer_key, &crate::util::new_id())
        .unwrap();
    first
        .store
        .add_crew_run(&task.id, &lead.id, "worker-uncertain")
        .unwrap();
    first
        .store
        .set_crew_worker(&task.id, &worker.id, &lead.cwd, None)
        .unwrap();
    for step in ["routed", "running"] {
        first.store.move_crew_task(&task.id, step, None).unwrap();
    }

    // Simulate a crash mid-Bash tool call on the worker thread.
    let active_run = first
        .store
        .admit_run(crate::store::Admission {
            thread_id: &worker.id,
            prompt: "push changes",
            actor: "system:crew",
        })
        .unwrap();
    first.store.mark_starting(&active_run.id).unwrap();
    first.store.mark_running(&active_run.id).unwrap();
    first
        .store
        .append_run_event(
            &active_run.id,
            &AgUiEvent::ToolCallStart {
                tool_call_id: "tc-bash".into(),
                tool_call_name: "Bash".into(),
            },
        )
        .unwrap();
    drop(first);

    // Reopen Core (triggers Store::recover()) and run Crew restart recovery.
    let restarted = Arc::new(crate::app::Core::open(make_config()).unwrap());
    assert!(
        restarted.recovery.uncertain_threads.contains(&worker.id),
        "startup recovery must flag the worker thread as uncertain"
    );
    restarted.recover_crew_tasks().await;

    let reloaded = restarted
        .store
        .crew_task(&task.id)
        .unwrap()
        .expect("task still exists");
    assert_eq!(
        reloaded.state, "stopped",
        "uncertain crew task must transition out of running cleanly"
    );
    assert_eq!(reloaded.stop_reason.as_deref(), Some("engine_error"));
    assert_eq!(
        restarted.store.run_count(&worker.id).unwrap(),
        1,
        "no new run may be admitted on a worker with uncertain in-flight tool effects"
    );
    let stop_audits: Vec<_> = restarted
        .store
        .list_audit(None, 1000)
        .unwrap()
        .into_iter()
        .filter(|row| row.target == task.id && row.action == "crew.task.restart_stopped")
        .collect();
    assert_eq!(stop_audits.len(), 1);
    assert_eq!(
        stop_audits[0].detail,
        json!({ "why": "uncertain_tool_effects" })
    );
    drop(restarted);

    // A second restart (when `uncertain_threads` is empty) must still never auto-resume the stopped task.
    let second_restart = Arc::new(crate::app::Core::open(make_config()).unwrap());
    assert!(second_restart.recovery.uncertain_threads.is_empty());
    second_restart.recover_crew_tasks().await;
    let reloaded_again = second_restart
        .store
        .crew_task(&task.id)
        .unwrap()
        .expect("task still exists");
    assert_eq!(reloaded_again.state, "stopped");
    assert_eq!(second_restart.store.run_count(&worker.id).unwrap(), 1);
}
