//! Durable Chief checkpoint requests: one row per attempt + episode, first-observation acks, pending
//! queries and survival across a reopen.

use super::*;
use crate::{CHECKPOINT_NOTE_CHARS, NewCrewCheckpointRequest};

const NOTE: &str = "Please give a short progress checkpoint.";

fn parent(store: &Store, dir: &TempDir) -> (String, String) {
    let path = dir.path().join("checkpoint-repo");
    std::fs::create_dir_all(&path).unwrap();
    let project = store
        .add_project(NewProject {
            path: &path.to_string_lossy(),
            name: "checkpoint",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let thread = store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "chief".into(),
            engine: "alpha".into(),
            model: None,
            cwd: path.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    (project.id, thread.id)
}

#[allow(clippy::too_many_arguments)]
fn request<'a>(
    parent: &'a str,
    project: &'a str,
    task: &'a str,
    episode: &'a str,
    kind: &'a str,
    note: Option<&'a str>,
    marker: i64,
) -> NewCrewCheckpointRequest<'a> {
    NewCrewCheckpointRequest {
        parent_thread_id: parent,
        project_id: project,
        goal_id: Some("goal-1"),
        step_id: Some("T-controls"),
        task_id: task,
        bot_id: "builder",
        worker_thread_id: "worker-thread",
        episode_key: episode,
        episode_kind: kind,
        note,
        requested_by: "chief",
        event_marker: marker,
    }
}

#[test]
fn one_request_per_attempt_and_episode_and_first_ack_wins() {
    let (dir, store) = open();
    let (project, parent) = parent(&store, &dir);

    let (first, created) = store
        .record_crew_checkpoint_request(&request(
            &parent,
            &project,
            "task-1",
            "e1",
            "stuck_quiet",
            Some(NOTE),
            3,
        ))
        .unwrap();
    assert!(created);
    assert_eq!(first.note.as_deref(), Some(NOTE));
    assert_eq!(first.requested_by, "chief");
    assert_eq!(first.event_marker, 3);
    assert!(first.acknowledged_at.is_none());
    assert!(first.acknowledged_by.is_none());
    assert!(!first.requested_at.is_empty());

    // The same attempt and quiet/stall episode returns the existing row; it never asks twice.
    let (again, created) = store
        .record_crew_checkpoint_request(&request(
            &parent,
            &project,
            "task-1",
            "e1",
            "possible_stall",
            None,
            9,
        ))
        .unwrap();
    assert!(!created);
    assert_eq!(again, first);
    assert_eq!(store.crew_checkpoint_requests(&parent).unwrap().len(), 1);

    // New meaningful progress/state names a new episode, and a new attempt always re-arms.
    let (second, created) = store
        .record_crew_checkpoint_request(&request(
            &parent,
            &project,
            "task-1",
            "e2",
            "possible_stall",
            None,
            12,
        ))
        .unwrap();
    assert!(created);
    assert_ne!(second.id, first.id);
    let other_task = store
        .record_crew_checkpoint_request(&request(
            &parent,
            &project,
            "task-2",
            "e1",
            "stuck_quiet",
            None,
            0,
        ))
        .unwrap();
    assert!(other_task.1);
    assert_eq!(store.crew_checkpoint_requests(&parent).unwrap().len(), 3);

    // Only a real worker observation acknowledges; the first is kept and never overwritten.
    assert!(
        store
            .acknowledge_crew_checkpoint_request(&first.id, "2026-12-17T01:00:00Z", "report")
            .unwrap()
    );
    assert!(
        !store
            .acknowledge_crew_checkpoint_request(&first.id, "2026-12-17T02:00:00Z", "progress")
            .unwrap()
    );
    let acked = store.crew_checkpoint_request(&first.id).unwrap().unwrap();
    assert_eq!(
        acked.acknowledged_at.as_deref(),
        Some("2026-12-17T01:00:00Z")
    );
    assert_eq!(acked.acknowledged_by.as_deref(), Some("report"));
    assert!(
        !store
            .acknowledge_crew_checkpoint_request("missing", "2026-12-17T01:00:00Z", "progress")
            .unwrap()
    );
    assert!(
        store
            .acknowledge_crew_checkpoint_request(&second.id, "2026-12-17T01:00:00Z", "guess")
            .is_err()
    );

    let pending = store.pending_crew_checkpoint_requests(&parent).unwrap();
    assert_eq!(pending.len(), 2);
    assert!(pending.iter().all(|row| row.id != first.id));
    let worker_pending = store
        .pending_crew_checkpoint_requests_for_worker("worker-thread")
        .unwrap();
    assert_eq!(worker_pending.len(), 2);
    assert_eq!(
        store
            .crew_checkpoint_request_for_episode("task-1", "e1")
            .unwrap()
            .unwrap()
            .id,
        first.id
    );
}

#[test]
fn checkpoint_validation_and_removal_keep_bad_rows_out() {
    let (dir, store) = open();
    let (project, parent) = parent(&store, &dir);
    let mut base = request(&parent, &project, "task-1", "e1", "stuck_quiet", None, 0);
    base.episode_kind = "tired";
    assert!(store.record_crew_checkpoint_request(&base).is_err());
    let mut base = request(&parent, &project, "task-1", "e1", "stuck_quiet", None, 0);
    let long = "x".repeat(CHECKPOINT_NOTE_CHARS + 1);
    base.note = Some(&long);
    assert!(store.record_crew_checkpoint_request(&base).is_err());
    let mut base = request(&parent, &project, "task-1", "e1", "stuck_quiet", None, 0);
    base.task_id = " ";
    assert!(store.record_crew_checkpoint_request(&base).is_err());
    let base = request(&parent, &project, "task-1", "e1", "stuck_quiet", None, -1);
    assert!(store.record_crew_checkpoint_request(&base).is_err());
    assert!(store.crew_checkpoint_requests(&parent).unwrap().is_empty());

    // A request that could not be delivered is removed, so the episode can be asked again.
    let (row, created) = store
        .record_crew_checkpoint_request(&request(
            &parent,
            &project,
            "task-1",
            "e1",
            "stuck_quiet",
            None,
            0,
        ))
        .unwrap();
    assert!(created);
    store.delete_crew_checkpoint_request(&row.id).unwrap();
    assert!(store.crew_checkpoint_request(&row.id).unwrap().is_none());
    assert!(
        store
            .pending_crew_checkpoint_requests(&parent)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn checkpoint_requests_and_ack_survive_a_reopen() {
    let dir = TempDir::new();
    let path = dir.path().join("orbyn.sqlite3");
    let (parent, first, second) = {
        let store = Store::open(&path, "epoch-a").unwrap();
        let (project, chief) = parent(&store, &dir);
        let (row, _) = store
            .record_crew_checkpoint_request(&request(
                &chief,
                &project,
                "task-1",
                "e1",
                "possible_stall",
                Some(NOTE),
                7,
            ))
            .unwrap();
        let pending = store
            .record_crew_checkpoint_request(&request(
                &chief,
                &project,
                "task-2",
                "e2",
                "stuck_quiet",
                None,
                0,
            ))
            .unwrap()
            .0;
        store
            .acknowledge_crew_checkpoint_request(&row.id, "2026-12-17T03:00:00Z", "progress")
            .unwrap();
        (chief, row, pending)
    };
    let store = Store::open(&path, "epoch-a").unwrap();
    let reopened = store.crew_checkpoint_requests(&parent).unwrap();
    assert_eq!(reopened.len(), 2);
    let acked = reopened.iter().find(|row| row.id == first.id).unwrap();
    assert_eq!(
        acked.acknowledged_at.as_deref(),
        Some("2026-12-17T03:00:00Z")
    );
    assert_eq!(acked.acknowledged_by.as_deref(), Some("progress"));
    assert_eq!(acked.note.as_deref(), Some(NOTE));
    assert_eq!(acked.event_marker, 7);
    let pending = store.pending_crew_checkpoint_requests(&parent).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, second.id);
    // The unique key still dedupes after the reopen.
    let (again, created) = store
        .record_crew_checkpoint_request(&request(
            &parent,
            &acked.project_id,
            "task-1",
            "e1",
            "possible_stall",
            None,
            9,
        ))
        .unwrap();
    assert!(!created);
    assert_eq!(again.id, first.id);
}

#[test]
fn non_goal_rows_allow_nullable_goal_step_and_repeated_failure_kind() {
    let (dir, store) = open();
    let (project, parent) = parent(&store, &dir);
    let non_goal = NewCrewCheckpointRequest {
        parent_thread_id: &parent,
        project_id: &project,
        goal_id: None,
        step_id: None,
        task_id: "task-nongoal",
        bot_id: "builder",
        worker_thread_id: "worker-thread",
        episode_key: "failure-1",
        episode_kind: "repeated_failure",
        note: Some("Repeated failure ask."),
        requested_by: "stall",
        event_marker: 4,
    };
    let (row, created) = store.record_crew_checkpoint_request(&non_goal).unwrap();
    assert!(created);
    assert_eq!(row.goal_id, None);
    assert_eq!(row.step_id, None);
    assert_eq!(row.episode_kind, "repeated_failure");
    assert_eq!(row.requested_by, "stall");
    assert_eq!(row.task_id, "task-nongoal");
    assert_eq!(row.bot_id, "builder");
    assert_eq!(row.worker_thread_id, "worker-thread");
    assert_eq!(row.event_marker, 4);
    // Same task + episode dedupes; a quiet kind for a non-goal worker is also storable.
    let (again, created) = store.record_crew_checkpoint_request(&non_goal).unwrap();
    assert!(!created);
    assert_eq!(again.id, row.id);
    let (quiet, created) = store
        .record_crew_checkpoint_request(&NewCrewCheckpointRequest {
            episode_key: "quiet-1",
            episode_kind: "stuck_quiet",
            ..non_goal.clone()
        })
        .unwrap();
    assert!(created);
    assert_eq!(quiet.goal_id, None);
    assert_eq!(quiet.step_id, None);
    assert_eq!(store.crew_checkpoint_requests(&parent).unwrap().len(), 2);
    assert_eq!(
        store
            .pending_crew_checkpoint_requests_for_worker("worker-thread")
            .unwrap()
            .len(),
        2
    );
    store
        .acknowledge_crew_checkpoint_request(&row.id, "2026-12-17T01:00:00Z", "progress")
        .unwrap();
    let acked = store.crew_checkpoint_request(&row.id).unwrap().unwrap();
    assert_eq!(acked.acknowledged_by.as_deref(), Some("progress"));

    // Goal and step must be both present or both absent.
    let mut half = non_goal.clone();
    half.goal_id = Some("goal-1");
    assert!(store.record_crew_checkpoint_request(&half).is_err());
    let mut half = non_goal.clone();
    half.step_id = Some("step-1");
    assert!(store.record_crew_checkpoint_request(&half).is_err());
    // Empty strings are rejected when present.
    let mut empty = non_goal.clone();
    empty.goal_id = Some(" ");
    empty.step_id = Some("step-1");
    assert!(store.record_crew_checkpoint_request(&empty).is_err());
}

#[test]
fn migration_142_preserves_rows_and_adds_nullable_goal_and_repeated_failure() {
    let dir = TempDir::new();
    let path = dir.path().join("checkpoint-142.sqlite3");
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE projects (id TEXT PRIMARY KEY);
         CREATE TABLE threads (id TEXT PRIMARY KEY);
         INSERT INTO projects (id) VALUES ('proj-1');
         INSERT INTO threads (id) VALUES ('thread-1');",
    )
    .unwrap();
    conn.execute_batch(include_str!(
        "../../../sql/crew_planning/checkpoints/crew_checkpoint_requests.sql"
    ))
    .unwrap();
    conn.execute(
        "INSERT INTO crew_checkpoint_requests
         (id, parent_thread_id, project_id, goal_id, step_id, task_id, bot_id, worker_thread_id,
          episode_key, episode_kind, note, requested_by, requested_at, event_marker)
         VALUES ('old-row', 'thread-1', 'proj-1', 'goal-1', 'step-1', 'task-old', 'builder',
                 'worker-old', 'old-episode', 'possible_stall', 'old note', 'chief', 't', 3)",
        [],
    )
    .unwrap();
    conn.execute_batch(include_str!(
        "../../../sql/crew_planning/checkpoints/crew_checkpoint_requests_all_channel.sql"
    ))
    .unwrap();
    let (goal, step, kind, note, marker): (
        Option<String>,
        Option<String>,
        String,
        Option<String>,
        i64,
    ) = conn
        .query_row(
            "SELECT goal_id, step_id, episode_kind, note, event_marker
             FROM crew_checkpoint_requests WHERE id = 'old-row'",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(goal.as_deref(), Some("goal-1"));
    assert_eq!(step.as_deref(), Some("step-1"));
    assert_eq!(kind, "possible_stall");
    assert_eq!(note.as_deref(), Some("old note"));
    assert_eq!(marker, 3);

    // A non-goal repeated_failure row is accepted; a half goal/step pair or unknown kind is not.
    let insert = |id: &str, goal: Option<&str>, step: Option<&str>, kind: &str| {
        conn.execute(
            "INSERT INTO crew_checkpoint_requests
             (id, parent_thread_id, project_id, goal_id, step_id, task_id, bot_id,
              worker_thread_id, episode_key, episode_kind, requested_by, requested_at)
             VALUES (?1, 'thread-1', 'proj-1', ?2, ?3, ?4, 'builder', 'worker-new', ?5, ?6, 'stall', 't')",
            rusqlite::params![id, goal, step, id, id, kind],
        )
    };
    insert("new-row", None, None, "repeated_failure").unwrap();
    insert("second-row", None, None, "stuck_quiet").unwrap();
    assert!(insert("half-row", Some("goal-1"), None, "stuck_quiet").is_err());
    assert!(insert("bad-kind", None, None, "tired").is_err());
    assert!(
        insert("new-row", None, None, "possible_stall").is_err(),
        "UNIQUE(task_id, episode_key)"
    );
    for index in [
        "crew_checkpoint_requests_by_parent",
        "crew_checkpoint_requests_by_worker",
        "crew_checkpoint_requests_by_task",
    ] {
        let exists: i64 = conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
                [index],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1, "{index}");
    }
    // Foreign keys are preserved: deleting the parent thread cascades the rows.
    conn.execute("DELETE FROM threads WHERE id='thread-1'", [])
        .unwrap();
    let remaining: i64 = conn
        .query_row("SELECT COUNT(*) FROM crew_checkpoint_requests", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(remaining, 0, "rows cascade with their parent thread");
}
