use orbyn_contracts::{DelegateTask, PermissionMode, Thread, UpdateThread};
use serde_json::{Value, json};

use super::super::{MAX_BATCH, MAX_HITS, MAX_SEARCH_CHARS, matches_words, text, wait_seconds};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::tools::mcp::McpBinding;

const ACTIVITY_PREVIEW_CHARS: usize = 160;

fn read_view(args: &Value) -> Result<&str> {
    match args.get("view") {
        None | Some(Value::Null) => Ok("summary"),
        Some(Value::String(view)) => match view.as_str() {
            "summary" | "activity" | "item" => Ok(view.as_str()),
            _ => Err(CoreError::Invalid(
                "view must be summary, activity, or item.".into(),
            )),
        },
        Some(_) => Err(CoreError::Invalid(
            "view must be summary, activity, or item.".into(),
        )),
    }
}

fn optional_usize(args: &Value, key: &str, default: usize) -> Result<usize> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(value) => value
            .as_u64()
            .map(|n| usize::try_from(n).unwrap_or(usize::MAX))
            .ok_or_else(|| CoreError::Invalid(format!("{key} must be a non-negative integer."))),
    }
}

fn item_preview(text: &str, max_chars: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = normalized.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}...")
    } else {
        head
    }
}

impl Core {
    fn read_thread_view(&self, thread: &Thread, args: &Value) -> Result<Value> {
        match read_view(args)? {
            "summary" => {
                let summary = self.store.thread_summary_with_omissions(&thread.id)?;
                Ok(json!({
                    "thread": thread,
                    "text": summary.text,
                    "omitted_item_ids": summary.omitted_item_ids,
                    "omitted_count": summary.omitted_count,
                    "recovery_hint": summary.recovery_hint,
                }))
            }
            "activity" => {
                let items = self.store.list_thread_historical_items(&thread.id)?;
                let indexed: Vec<Value> = items
                    .iter()
                    .map(|item| {
                        json!({
                            "id": item.id,
                            "kind": item.kind,
                            "role": item.role,
                            "run_id": item.run_id,
                            "seq": item.seq,
                            "ts": item.ts,
                            "status": item.status,
                            "total_chars": item.text.chars().count(),
                            "preview": item_preview(&item.text, ACTIVITY_PREVIEW_CHARS),
                        })
                    })
                    .collect();
                Ok(json!({
                    "thread": thread,
                    "view": "activity",
                    "items": indexed,
                }))
            }
            "item" => {
                let item_id = match args.get("item_id") {
                    None | Some(Value::Null) => {
                        return Err(CoreError::Invalid(
                            "item_id is required when view is item.".into(),
                        ));
                    }
                    Some(Value::String(value)) if !value.trim().is_empty() => value.as_str(),
                    Some(Value::String(_)) => {
                        return Err(CoreError::Invalid(
                            "item_id is required when view is item.".into(),
                        ));
                    }
                    Some(_) => {
                        return Err(CoreError::Invalid("item_id must be a string.".into()));
                    }
                };
                let max_chars = optional_usize(
                    args,
                    "max_chars_per_item",
                    orbyn_store::DEFAULT_MAX_CHARS_PER_ITEM,
                )?;
                let text_offset = optional_usize(args, "text_offset", 0)?;
                let page = self
                    .store
                    .read_thread_item_page(&thread.id, item_id, max_chars, text_offset)?
                    .ok_or_else(|| CoreError::NotFound(format!("item {item_id}")))?;
                let mut item_json = serde_json::to_value(&page.item)?;
                if let Some(obj) = item_json.as_object_mut() {
                    obj.insert("text".into(), json!(page.text_chunk));
                    obj.insert(
                        "truncated".into(),
                        json!(page.next_text_offset.is_some() || page.text_offset > 0),
                    );
                }
                Ok(json!({
                    "thread": thread,
                    "view": "item",
                    "item": item_json,
                    "text": page.text_chunk,
                    "text_offset": page.text_offset,
                    "total_chars": page.total_chars,
                    "next_text_offset": page.next_text_offset,
                }))
            }
            _ => unreachable!("validated by read_view"),
        }
    }

    pub(super) async fn run_thread_tool(
        &self,
        binding: &McpBinding,
        own: &Thread,
        actor: &str,
        name: &str,
        args: &Value,
    ) -> Result<Value> {
        let thread_arg = || self.project_thread(binding, text(args, "thread_id")?);
        Ok(match name {
            "orbyn_thread_list" => json!(self.store.list_threads(Some(&own.project_id), false)?),
            "orbyn_thread_read" => {
                let thread = thread_arg()?;
                self.read_thread_view(&thread, args)?
            }
            "orbyn_thread_search" => {
                let query = text(args, "query")?;
                let mut hits = Vec::new();
                for thread in self.store.list_threads(Some(&own.project_id), false)? {
                    let body = self.store.transcript(&thread.id, MAX_SEARCH_CHARS)?;
                    if matches_words(&format!("{} {body}", thread.title), query) {
                        hits.push(json!({ "id": thread.id, "title": thread.title }));
                        if hits.len() == MAX_HITS {
                            break;
                        }
                    }
                }
                json!(hits)
            }
            "orbyn_thread_wait" => {
                let thread = thread_arg()?;
                if thread.id == own.id {
                    return Err(CoreError::Invalid(
                        "A thread cannot wait for itself.".into(),
                    ));
                }
                let seconds = wait_seconds(args)?;
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
                loop {
                    let thread = self.store.thread(&thread.id)?;
                    let ended = thread.active_run.is_none();
                    if ended || std::time::Instant::now() >= deadline {
                        break json!({
                            "ended": ended,
                            "last_run_state": thread.last_run_state,
                        });
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                }
            }
            "orbyn_queue_list" => json!(self.store.list_queue(&thread_arg()?.id)?),
            "orbyn_pending_requests" => {
                let thread = thread_arg()?;
                json!({
                    "approvals": self.store.pending_for_thread(&thread.id)?,
                    "questions": self.store.list_questions(
                        Some(&thread.id),
                        Some(orbyn_contracts::QuestionState::Pending),
                    )?,
                })
            }
            "orbyn_task_status" => {
                let thread = thread_arg()?;
                json!({
                    "active": thread.active_run.is_some(),
                    "last_run_state": thread.last_run_state,
                })
            }
            "orbyn_thread_launch" => self.launch(own, args, None).await?,
            "orbyn_threads_create" => {
                let specs = args
                    .get("threads")
                    .and_then(Value::as_array)
                    .filter(|specs| specs.len() <= MAX_BATCH)
                    .ok_or_else(|| {
                        CoreError::Invalid(format!("threads is a list of up to {MAX_BATCH}."))
                    })?;
                let mut results = Vec::with_capacity(specs.len());
                for spec in specs {
                    results.push(match self.launch(own, spec, None).await {
                        Ok(started) => started,
                        Err(error) => json!({ "error": error.public_message() }),
                    });
                }
                json!(results)
            }
            "orbyn_thread_send" => {
                let thread = thread_arg()?;
                let attachments: Vec<String> = args
                    .get("attachment_ids")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|id| id.as_str().map(str::to_owned))
                    .collect();
                json!(
                    self.runs
                        .enqueue(&thread.id, text(args, "prompt")?, &attachments)?
                )
            }
            "orbyn_attachment_add" => {
                let thread = thread_arg()?;
                json!(self.attach_from_checkout(own, &thread.id, text(args, "path")?)?)
            }
            "orbyn_attachment_discard" => {
                let thread = thread_arg()?;
                let id = text(args, "attachment_id")?;
                let held = self.store.list_attachments(&thread.id)?;
                if !held.iter().any(|(attachment, _)| attachment.id == id) {
                    return Err(CoreError::NotFound("attachment".into()));
                }
                self.remove_attachment(id)?;
                json!({ "discarded": true })
            }
            "orbyn_thread_organize" => {
                let thread = thread_arg()?;
                let flag = |key: &str| args.get(key).and_then(Value::as_bool);
                let patch = UpdateThread {
                    pinned: flag("pinned"),
                    settled: flag("settled"),
                    archived: flag("archived"),
                    unread: flag("unread"),
                    snoozed_until: args
                        .get("snoozed_until")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    ..UpdateThread::default()
                };
                json!(self.update_thread(&thread.id, &patch, actor)?)
            }
            "orbyn_thread_configure" => {
                let thread = thread_arg()?;
                let string = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_owned);
                let mode: Option<PermissionMode> = args
                    .get("permission_mode")
                    .filter(|value| !value.is_null())
                    .map(|value| serde_json::from_value(value.clone()))
                    .transpose()
                    .map_err(|_| CoreError::Invalid("That is not a permission mode.".into()))?;
                // A looser mode grants an engine more, so only the person may choose it, in the app (#441).
                if let Some(wanted) = mode {
                    let current = thread
                        .lifecycle
                        .as_ref()
                        .map_or(PermissionMode::Supervised, |lifecycle| {
                            lifecycle.permission_mode
                        });
                    if wanted.looser_than(current) {
                        return Err(CoreError::Invalid(
                            "An agent can't loosen a thread's permission mode. Ask the person to change it in the app."
                                .into(),
                        ));
                    }
                }
                let patch = UpdateThread {
                    model: string("model"),
                    effort: string("effort"),
                    permission_mode: mode,
                    ..UpdateThread::default()
                };
                json!(self.update_thread(&thread.id, &patch, actor)?)
            }
            "orbyn_thread_update" => {
                let thread = thread_arg()?;
                let patch = UpdateThread {
                    title: args.get("title").and_then(Value::as_str).map(str::to_owned),
                    pinned: args.get("pinned").and_then(Value::as_bool),
                    settled: args.get("settled").and_then(Value::as_bool),
                    ..UpdateThread::default()
                };
                json!(self.update_thread(&thread.id, &patch, actor)?)
            }
            "orbyn_workflow_stop" => {
                let id = text(args, "thread_id")?;
                if id.len() > 128 {
                    return Err(CoreError::Invalid("thread_id is at most 128 bytes.".into()));
                }
                let thread = self.project_thread(binding, id)?;
                if !thread.lifecycle.as_ref().is_some_and(|lifecycle| {
                    lifecycle.relation.as_deref() == Some("subagent")
                        && lifecycle.parent_thread_id.as_deref() == Some(own.id.as_str())
                }) {
                    return Err(CoreError::NotFound("delegated thread".into()));
                }
                let stopped = if let Some(run) = thread.active_run {
                    self.runs.cancel(&run.id)?;
                    true
                } else {
                    false
                };
                json!({ "stopped": stopped })
            }
            "orbyn_thread_interrupt" | "orbyn_task_cancel" => {
                let thread = thread_arg()?;
                if thread.id == own.id {
                    return Err(CoreError::Invalid("A thread cannot stop itself.".into()));
                }
                let stopped = match thread.active_run {
                    Some(run) => match self.runs.cancel(&run.id) {
                        Ok(()) => true,
                        Err(CoreError::RunClosed) => false,
                        Err(error) => return Err(error),
                    },
                    None => false,
                };
                json!({ "stopped": stopped })
            }
            "orbyn_delegate_task" => {
                let nested =
                    own.lifecycle.as_ref().and_then(|l| l.relation.as_deref()) == Some("subagent");
                if nested {
                    return Err(CoreError::Invalid(
                        "A delegated thread cannot delegate further.".into(),
                    ));
                }
                let task = DelegateTask {
                    prompt: text(args, "prompt")?.to_owned(),
                    title: args.get("title").and_then(Value::as_str).map(str::to_owned),
                    engine: args
                        .get("engine")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    model: None,
                    effort: None,
                    options: std::collections::BTreeMap::new(),
                    skill_profile: None,
                };
                let child = self.delegate(&own.id, &task, actor)?;
                json!({ "thread_id": child.id })
            }
            other => return Err(CoreError::NotFound(format!("tool {other}"))),
        })
    }
}

#[cfg(test)]
#[path = "threads_tests.rs"]
mod threads_tests;
