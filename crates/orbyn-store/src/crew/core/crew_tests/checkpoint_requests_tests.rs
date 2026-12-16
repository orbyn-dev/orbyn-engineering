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
        goal_id: "goal-1",
        step_id: "T-controls",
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
