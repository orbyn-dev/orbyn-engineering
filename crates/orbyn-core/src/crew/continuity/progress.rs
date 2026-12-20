use super::{MAX_ITEM_CHARS, MAX_LIST_ITEMS, validate_safe_text, validate_text_list};
use crate::app::Core;
use orbyn_contracts::{AgUiEvent, ChangeStatus, CheckOutcome};
use serde_json::Value;
#[derive(Default)]
pub(super) struct CheckpointProgress {
    pub(super) completed_steps: Vec<String>,
    pub(super) changed_files: Vec<String>,
    pub(super) verified_evidence: Vec<String>,
}
fn clean_line(text: &str) -> Option<String> {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    let clipped = if collapsed.chars().count() > MAX_ITEM_CHARS {
        let mut out: String = collapsed.chars().take(MAX_ITEM_CHARS - 1).collect();
        out.push('…');
        out
    } else {
        collapsed
    };
    validate_safe_text(&clipped, MAX_ITEM_CHARS, false, "checkpoint").ok()
}
fn clean_path(path: &str) -> Option<String> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_ITEM_CHARS {
        return None;
    }
    validate_safe_text(trimmed, MAX_ITEM_CHARS, false, "changedFiles").ok()
}
fn plan_items(content: &Value) -> Vec<(String, Option<String>)> {
    let raw = content
        .as_array()
        .or_else(|| content.get("steps").and_then(Value::as_array))
        .or_else(|| content.get("entries").and_then(Value::as_array))
        .or_else(|| content.get("items").and_then(Value::as_array));
    let Some(items) = raw else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let text = if let Some(text) = item.as_str() {
                text
            } else {
                item.get("title")
                    .or_else(|| item.get("text"))
                    .or_else(|| item.get("content"))
                    .or_else(|| item.get("description"))
                    .and_then(Value::as_str)?
            };
            let status = item
                .get("status")
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase);
            Some((text.to_owned(), status))
        })
        .collect()
}
fn push_bounded(list: &mut Vec<String>, item: Option<String>) {
    if let Some(item) = item
        && list.len() < MAX_LIST_ITEMS
        && !list.iter().any(|existing| existing == &item)
    {
        list.push(item);
    }
}
impl Core {
    /// The real progress a PausedForOwner checkpoint can honestly carry.
    pub(super) fn checkpoint_progress(
        &self,
        thread_id: Option<&str>,
        run_id: Option<&str>,
        task_id: Option<&str>,
    ) -> CheckpointProgress {
        let mut progress = CheckpointProgress::default();
        if let Some(thread_id) = thread_id {
            let events = self
                .store
                .thread_event_tail(thread_id, 5_000)
                .unwrap_or_default();
            let latest_plan = events.iter().rev().find_map(|row| match &row.event {
                AgUiEvent::ActivitySnapshot {
                    activity_type,
                    content,
                    ..
                } if activity_type == "plan" => Some(content),
                _ => None,
            });
            if let Some(content) = latest_plan {
                for (text, status) in plan_items(content) {
                    if matches!(status.as_deref(), Some("completed" | "done")) {
                        push_bounded(&mut progress.completed_steps, clean_line(&text));
                    }
                }
            }
        }
        let run = run_id.map(str::to_owned).or_else(|| {
            thread_id.and_then(|id| self.store.latest_run(id).ok().flatten().map(|run| run.id))
        });
        if let Some(run) = run {
            for file in self.store.changed_files(&run).unwrap_or_default() {
                if file.status == ChangeStatus::Unchanged {
                    continue;
                }
                push_bounded(&mut progress.changed_files, clean_path(&file.path));
            }
        }
        if let Some(task_id) = task_id {
            for evidence in self.store.crew_evidence(task_id).unwrap_or_default() {
                if evidence.outcome != CheckOutcome::Pass {
                    continue;
                }
                let text = format!(
                    "{}: {} — {}",
                    evidence.check.as_str(),
                    evidence.command.as_str(),
                    evidence.proves.as_str()
                );
                push_bounded(&mut progress.verified_evidence, clean_line(&text));
            }
        }
        progress.completed_steps =
            validate_text_list(progress.completed_steps, "completedSteps").unwrap_or_default();
        progress.changed_files =
            validate_text_list(progress.changed_files, "changedFiles").unwrap_or_default();
        progress.verified_evidence =
            validate_text_list(progress.verified_evidence, "verifiedEvidence").unwrap_or_default();
        progress
    }
}
