//! Background job folding from `background.task.*` events for the session view.

use std::collections::BTreeMap;

use orbyn_contracts::{AgUiEvent, ThreadEvent};

use super::JOB_TITLE_CHARS;
use super::workers::non_empty;
use crate::crew::guard::redact;

/// A redacted output preview or failure reason is short: it is for a row, never raw output.
const PREVIEW_CHARS: usize = 400;
const REASON_CHARS: usize = 200;

#[derive(Default)]
pub(super) struct JobTrack {
    pub(super) kind: String,
    pub(super) title: String,
    pub(super) state: String,
    pub(super) started_at: String,
    pub(super) ended_at: Option<String>,
    pub(super) elapsed_secs: Option<u64>,
    pub(super) stoppable: bool,
    pub(super) exit_code: Option<i64>,
    pub(super) failure_reason: Option<String>,
    pub(super) output_tail: Option<String>,
    /// A log path was recorded, so output exists even when no preview was kept.
    pub(super) output_seen: bool,
}

fn clipped_title(value: &str) -> String {
    redact(value).chars().take(JOB_TITLE_CHARS).collect()
}

fn clipped(value: &str, chars: usize) -> String {
    let text: String = redact(value).chars().take(chars).collect();
    text.trim().to_owned()
}

fn preview(value: &serde_json::Value) -> Option<String> {
    non_empty(value["outputTail"].as_str()).map(|tail| clipped(tail, PREVIEW_CHARS))
}

fn has_log(value: &serde_json::Value) -> bool {
    non_empty(value["logPath"].as_str()).is_some()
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
                            exit_code: existing.and_then(|t| t.exit_code),
                            failure_reason: existing.and_then(|t| t.failure_reason.clone()),
                            output_tail: preview(value)
                                .or_else(|| existing.and_then(|t| t.output_tail.clone())),
                            output_seen: has_log(value)
                                || preview(value).is_some()
                                || existing.is_some_and(|t| t.output_seen),
                        },
                        worker,
                    ),
                );
            }
            "background.task.progress" => {
                if let Some((track, _)) = jobs.get_mut(&key) {
                    if let Some(elapsed) = value["elapsedSecs"].as_u64() {
                        track.elapsed_secs = Some(elapsed);
                    }
                    if let Some(tail) = preview(value) {
                        track.output_tail = Some(tail);
                        track.output_seen = true;
                    }
                    if has_log(value) {
                        track.output_seen = true;
                    }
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
                let failure_reason = non_empty(value["reason"].as_str())
                    .map(|reason| clipped(reason, REASON_CHARS))
                    .or_else(|| existing.and_then(|t| t.failure_reason.clone()));
                let output_tail =
                    preview(value).or_else(|| existing.and_then(|t| t.output_tail.clone()));
                let output_seen = has_log(value)
                    || preview(value).is_some()
                    || existing.is_some_and(|t| t.output_seen);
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
                    exit_code: value["exitCode"]
                        .as_i64()
                        .or(existing.and_then(|t| t.exit_code)),
                    failure_reason,
                    output_tail,
                    output_seen,
                };
                jobs.insert(key, (track, worker));
            }
            _ => {}
        }
    }
}
