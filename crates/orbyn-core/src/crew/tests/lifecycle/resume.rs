//! Resume after restart (KC8): one auto-resume, a held crash loop or a stop, and off time out of the budget.

use std::sync::Arc;

use orbyn_contracts::{AuditEvent, CreateThread, ModelSelection, NeedsYouKind};
use rusqlite::params;
use serde_json::json;

use crate::crew::Page;
use crate::crew::tests::support::harness::{Turn, World, brief, key, world};
use crate::store::ResumeOutcome;

const DAY: i64 = 24 * 60 * 60;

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

/// The one audit row `task` recorded for `action`, unpacked from the store's list; a missing or second fails.
fn one_audit(w: &World, task: &str, action: &str) -> AuditEvent {
    let mut rows = audits(w, task, action);
    assert_eq!(rows.len(), 1, "one {action} audit for the task: {rows:?}");
    rows.pop().expect("the task's one audit row")
}

pub(super) fn set_times(w: &World, task: &str, created: i64, updated: i64) {
    w.core
        .store
        .writer_for_test()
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
    assert_eq!(resumed.detail["round"], 1);
    assert_eq!(resumed.detail["member"], "worker-resume");
    assert_eq!(resumed.detail["last_progress"]["state"], "running");
    assert_eq!(resumed.detail["last_progress"]["attempts"], 0);
    assert!(resumed.detail["last_progress"]["last_event_at"].is_string());
    assert!(audits(&w, &id, "crew.task.restart_stopped").is_empty());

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
async fn a_second_restart_holds_the_task_without_another_resume() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, first, _) = dead_task(&w, "worker-twice", 30).await;
    w.core.recover_crew_tasks().await;
    assert_eq!(w.task(&id).state, "running");
    w.until("the first resume starts", |w| !w.sent_to(&first).is_empty())
        .await;

    // The next restart leaves the same task with a dead worker again: no second automatic resume.
    let second = idle_thread(&w, "worker-again").await;
    let cwd = w.core.store.thread(&w.lead).unwrap().cwd;
    w.core
        .store
        .set_crew_worker(&id, &second, &cwd, None)
        .unwrap();
    w.core.recover_crew_tasks().await;

    let task = w.task(&id);
    assert_eq!(
        task.state, "needs_person",
        "the second interruption is held, never auto-resumed or stopped"
    );
    assert_eq!(
        (task.stop_reason.as_deref(), task.stop_detail.as_deref()),
        (None, None),
        "a held task is not a stop"
    );
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!(
        (run.resume_count, run.attempts),
        (1, 2),
        "the one automatic resume stays spent and the second interrupted turn is counted"
    );
    assert_eq!(audits(&w, &id, "crew.task.resumed").len(), 1);
    assert!(w.sent_to(&second).is_empty(), "no second resume was sent");

    let held = one_audit(&w, &id, "crew.task.restart_stopped");
    assert_eq!(held.detail["why"], "already_resumed");
    assert_eq!(held.detail["held"], "needs_person");
    assert_eq!(held.detail["interruptions"], 2);
    assert_eq!(held.detail["auto_resume_paused"], true);
    assert_eq!(held.detail["unknown_writes"], false);
    assert_eq!(held.detail["last_progress"]["state"], "running");
    assert_eq!(held.detail["last_progress"]["attempts"], 2);
    assert!(held.detail["last_progress"]["last_event_at"].is_string());

    let ours: Vec<_> = w
        .core
        .crew_needs_you()
        .unwrap()
        .items
        .into_iter()
        .filter(|item| item.id == id)
        .collect();
    assert_eq!(ours.len(), 1, "one item for the held task");
    let item = &ours[0];
    assert_eq!(item.kind, NeedsYouKind::TaskNeedsPerson);
    let reason = item.reason.as_deref().unwrap_or_default();
    assert!(
        reason.starts_with("Automatic resume paused after 2 interruptions."),
        "{reason}"
    );
    assert!(reason.ends_with("Resume is manual."), "{reason}");
    assert!(reason.chars().count() <= 160, "one bounded line: {reason}");

    let ledger = w
        .core
        .crew_task_ledger(&id, Page::new(None, None).unwrap())
        .unwrap();
    let stopped = ledger
        .lines
        .iter()
        .find(|line| line.kind == orbyn_contracts::CrewTaskLedgerKind::RestartStopped)
        .expect("the held restart line");
    assert_eq!(stopped.why.as_deref(), Some("already_resumed"));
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
        let conn = w.core.store.writer_for_test();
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
        let conn = w.core.store.writer_for_test();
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
    // The newest event is the exact boundary: one second earlier would resume and one second later would hide it.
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
        "no resume or turn was counted"
    );
    assert!(run.resumed_at.is_none());
    assert!(audits(&w, &id, "crew.task.resumed").is_empty());
    assert!(audits(&w, &id, "crew.task.restart_stopped").is_empty());
    assert!(w.sent_to(&worker).is_empty(), "no turn was sent");
}

#[tokio::test]
async fn a_crash_between_the_resume_commit_and_the_prompt_holds_once() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, worker, _) = dead_task(&w, "worker-crash", 30).await;
    // A restart commits the one resume, then dies before the prompt: running, nothing on the worker, resume spent.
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

    w.core.recover_crew_tasks().await;
    let run = w.core.store.crew_run(&id).unwrap().unwrap();
    assert_eq!((run.resume_count, run.attempts), (1, 2));
    assert_eq!(audits(&w, &id, "crew.task.resumed").len(), 1);
    let task = w.task(&id);
    assert_eq!(task.state, "needs_person");
    assert_eq!(
        (task.stop_reason.as_deref(), task.stop_detail.as_deref()),
        (None, None)
    );
    let held = one_audit(&w, &id, "crew.task.restart_stopped");
    assert_eq!(held.detail["why"], "already_resumed");
    assert_eq!(held.detail["held"], "needs_person");
    assert_eq!(held.detail["interruptions"], 2);
    assert!(w.sent_to(&worker).is_empty(), "no second turn was sent");
    assert!(
        w.core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .any(|item| item.id == id),
        "the person is asked about the held task"
    );
}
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
async fn a_queue_stranded_after_the_one_resume_holds_the_task_instead_of_waiting() {
    let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
    let (id, worker, _) = dead_task(&w, "worker-stranded-twice", 30).await;
    match w.core.store.resume_crew_task(&id).unwrap() {
        ResumeOutcome::Resumed { .. } => {}
        ResumeOutcome::Refused(why) => panic!("the resume was refused: {why}"),
        ResumeOutcome::NotInFlight => panic!("the task was not in flight"),
    }
    strand(&w, &worker);
    w.core.recover_crew_tasks().await;

    let task = w.task(&id);
    assert_eq!(task.state, "needs_person");
    assert_eq!(
        one_audit(&w, &id, "crew.task.restart_stopped").detail["why"],
        "already_resumed"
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

    let ledger = w
        .core
        .crew_task_ledger(&id, Page::new(None, None).unwrap())
        .unwrap();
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
        w.core
            .crew_task_ledger("sha256:none", Page::new(None, None).unwrap()),
        Err(crate::error::CoreError::NotFound(_))
    ));
}
