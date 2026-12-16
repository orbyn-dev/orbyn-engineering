//! Background job folding from `background.task.*` events for the session view.

use std::collections::BTreeMap;

use orbyn_contracts::{AgUiEvent, ThreadEvent};

use super::JOB_TITLE_CHARS;
use super::workers::non_empty;
use crate::crew::guard::redact;

#[derive(Default)]
pub(super) struct JobTrack {
    pub(super) kind: String,
    pub(super) title: String,
    pub(super) state: String,
    pub(super) started_at: String,
    pub(super) ended_at: Option<String>,
    pub(super) elapsed_secs: Option<u64>,
    pub(super) stoppable: bool,
}

fn clipped_title(value: &str) -> String {
    redact(value).chars().take(JOB_TITLE_CHARS).collect()
}

/// Folds `background.task.*` events of one thread into job rows, keyed by source thread and task id.
pub(super) fn fold_jobs(
    thread: &str,
    worker_thread: bool,
    events: &[ThreadEvent],
    jobs: &mut BTreeMap<(String, String), (JobTrack, Option<String>)>,
) {
    for row in events {
        let AgUiEvent::Custom { name, value } = &row.event else {
            continue;
        };
        let Some(task_id) = non_empty(value["taskId"].as_str()) else {
            continue;
        };
        let key = (thread.to_owned(), task_id.to_owned());
        let worker = worker_thread.then(|| thread.to_owned());
        match name.as_str() {
            "background.task.started" => {
                let existing = jobs.get(&key).map(|(track, _)| track);
                let kind = value["kind"]
                    .as_str()
                    .filter(|s| matches!(*s, "shell" | "agent" | "workflow"))
                    .or(existing.map(|t| t.kind.as_str()))
                    .unwrap_or("shell")
                    .to_owned();
                let title = value["command"]
                    .as_str()
                    .or_else(|| value["tool"].as_str())
                    .or(existing.map(|t| t.title.as_str()))
                    .unwrap_or(task_id);
                let started = value["startedAt"]
                    .as_str()
                    .or(existing.map(|t| t.started_at.as_str()))
                    .unwrap_or(row.ts.as_str())
                    .to_owned();
                let stoppable = value["stoppable"]
                    .as_bool()
                    .or(existing.map(|t| t.stoppable))
                    .unwrap_or(false);
                jobs.insert(
                    key,
                    (
                        JobTrack {
                            kind,
                            title: clipped_title(title),
                            state: "running".into(),
                            started_at: started,
                            ended_at: existing.and_then(|t| t.ended_at.clone()),
                            elapsed_secs: existing.and_then(|t| t.elapsed_secs),
                            stoppable,
                        },
                        worker,
                    ),
                );
            }
            "background.task.progress" => {
                if let Some((track, _)) = jobs.get_mut(&key)
                    && let Some(elapsed) = value["elapsedSecs"].as_u64()
                {
                    track.elapsed_secs = Some(elapsed);
                }
            }
            "background.task.ended" => {
                let state = value["state"]
                    .as_str()
                    .filter(|s| matches!(*s, "running" | "finished" | "failed" | "stopped"))
                    .unwrap_or("finished")
                    .to_owned();
                let ended = value["endedAt"]
                    .as_str()
                    .unwrap_or(row.ts.as_str())
                    .to_owned();
                let kind = value["kind"]
                    .as_str()
                    .filter(|s| matches!(*s, "shell" | "agent" | "workflow"));
                let existing = jobs.get(&key).map(|(track, _)| track);
                let track = JobTrack {
                    kind: kind
                        .or(existing.map(|t| t.kind.as_str()))
                        .unwrap_or("shell")
                        .to_owned(),
                    title: existing
                        .map(|t| t.title.clone())
                        .unwrap_or_else(|| clipped_title(task_id)),
                    state,
                    started_at: existing
                        .map(|t| t.started_at.clone())
                        .unwrap_or_else(|| row.ts.clone()),
                    ended_at: Some(ended),
                    elapsed_secs: value["elapsedSecs"]
                        .as_u64()
                        .or(existing.and_then(|t| t.elapsed_secs)),
                    stoppable: existing.map(|t| t.stoppable).unwrap_or(false),
                };
                jobs.insert(key, (track, worker));
            }
            _ => {}
        }
    }
}
