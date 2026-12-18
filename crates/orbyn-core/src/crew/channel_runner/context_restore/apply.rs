//! K9-a apply: once-only injected block, audit events, context.injection authentication and read model.

use orbyn_contracts::{AgUiEvent, Thread};
use serde_json::{Value, json};

use super::{block::render_selected_block, event_items, item_string, restore_event};
use crate::app::Core;
use crate::crew::plan_restore::{self, plan_before, restore_state};
use crate::error::Result;
use crate::util::{now, sha256_hex};

pub(super) const EVENT: &str = super::EVENT;
pub(crate) const PLAN_EVENT: &str = plan_restore::PLAN_RESTORE_EVENT;

fn write_event(core: &Core, worker: &str, value: Value) -> Result<()> {
    core.store.note_thread_event(worker, EVENT, value)?;
    Ok(())
}

/// Optional ending fields of a `crew.context_restore` event, grouped to keep `state_event`
/// within the argument limit.
struct Outcome<'a> {
    actor: &'a str,
    reason: Option<&'a str>,
    block_digest: Option<&'a str>,
}

fn state_event(
    state: &str,
    selection_id: &str,
    episode_seq: i64,
    at: &str,
    items: &[Value],
    bytes: u64,
    outcome: Outcome<'_>,
) -> Value {
    let Outcome {
        actor,
        reason,
        block_digest,
    } = outcome;
    let mut value = json!({
        "schema": 1,
        "state": state,
        "selection_id": selection_id,
        "episode": super::episode_name(episode_seq),
        "actor": actor,
        "at": at,
        "items": items,
        "item_count": items.len(),
        "bytes": bytes,
    });
    if let Some(reason) = reason {
        value["reason"] = json!(reason);
    }
    if let Some(digest) = block_digest {
        value["block_digest"] = json!(digest);
    }
    value
}

fn selection_items(event: &Value, collected: &super::Collected) -> Vec<Value> {
    let mut items = Vec::new();
    for item in event_items(event) {
        let id = item_string(&item, "id").unwrap_or_default();
        let mut out = json!({
            "id": id,
            "kind": item_string(&item, "kind").unwrap_or_default(),
            "source": item_string(&item, "source").unwrap_or_default(),
            "ref": item_string(&item, "ref").unwrap_or_default(),
            "source_digest": item_string(&item, "source_digest"),
            "bytes": item.get("bytes").cloned().unwrap_or(json!(0)),
        });
        if let Some(label) = collected
            .find(&id)
            .and_then(|record| record.candidate.label.clone())
        {
            out["label"] = json!(label);
        }
        items.push(out);
    }
    items
}

/// Prepare text privately. The caller holds the worker's restore lock through the audit write.
fn prepare_selection(core: &Core, thread: &Thread) -> Option<(Value, Option<String>)> {
    if !core.is_crew_worker_thread(&thread.id) {
        return None;
    }
    let events = core.store.thread_event_tail(&thread.id, 5_000).ok()?;
    let latest_seq = super::latest_completed_compaction(&events)?;
    let request = events
        .iter()
        .rev()
        .find_map(restore_event)
        .filter(|value| value.get("state").and_then(Value::as_str) == Some("requested"))?;
    let actor = super::event_actor(request);
    let selection_id = request.get("selection_id").and_then(Value::as_str)?;
    let requested_episode = request
        .get("episode")
        .and_then(Value::as_str)
        .and_then(super::parse_episode)?;
    let at = now();
    let requested_items = event_items(request);
    let requested_bytes = request.get("bytes").and_then(Value::as_u64).unwrap_or(0);
    if requested_episode != latest_seq {
        let _ = write_event(
            core,
            &thread.id,
            state_event(
                "superseded",
                selection_id,
                requested_episode,
                &at,
                &requested_items,
                requested_bytes,
                Outcome {
                    actor,
                    reason: Some("episode_superseded"),
                    block_digest: None,
                },
            ),
        );
        return None;
    }
    let Ok(collected) = super::collect(core, thread, &thread.id, latest_seq, &events) else {
        return None;
    };
    let items = selection_items(request, &collected);
    // Re-verify every selected item against the re-read recorded text; any failure is atomic.
    let mut text_items: Vec<(String, String, String, String, u64, String)> = Vec::new();
    let mut plan_selected = false;
    for item in &items {
        let id = item_string(item, "id").unwrap_or_default();
        let kind = item_string(item, "kind").unwrap_or_default();
        let reference = item_string(item, "ref").unwrap_or_default();
        let digest = item_string(item, "source_digest").unwrap_or_default();
        let bytes = item.get("bytes").and_then(Value::as_u64).unwrap_or(0);
        let Some(record) = collected.find(&id) else {
            let reason = if collected.secret_ids.contains(&id) {
                "secret"
            } else {
                "source_missing"
            };
            let _ = write_event(
                core,
                &thread.id,
                state_event(
                    "unavailable",
                    selection_id,
                    latest_seq,
                    &at,
                    &items,
                    requested_bytes,
                    Outcome {
                        actor,
                        reason: Some(reason),
                        block_digest: None,
                    },
                ),
            );
            return None;
        };
        let candidate = &record.candidate;
        if candidate.source_digest != digest
            || candidate.bytes != bytes
            || candidate.kind != kind
            || candidate.reference != reference
        {
            let _ = write_event(
                core,
                &thread.id,
                state_event(
                    "unavailable",
                    selection_id,
                    latest_seq,
                    &at,
                    &items,
                    requested_bytes,
                    Outcome {
                        actor,
                        reason: Some("source_changed"),
                        block_digest: None,
                    },
                ),
            );
            return None;
        }
        if candidate.reason.as_deref() == Some("too_large") {
            let _ = write_event(
                core,
                &thread.id,
                state_event(
                    "unavailable",
                    selection_id,
                    latest_seq,
                    &at,
                    &items,
                    requested_bytes,
                    Outcome {
                        actor,
                        reason: Some("too_large"),
                        block_digest: None,
                    },
                ),
            );
            return None;
        }
        if candidate.reason.as_deref() == Some("already_restored") {
            let _ = write_event(
                core,
                &thread.id,
                state_event(
                    "unavailable",
                    selection_id,
                    latest_seq,
                    &at,
                    &items,
                    requested_bytes,
                    Outcome {
                        actor,
                        reason: Some("already_applied"),
                        block_digest: None,
                    },
                ),
            );
            return None;
        }
        if kind == "plan_snapshot" {
            plan_selected = true;
        } else {
            text_items.push((
                kind,
                reference,
                digest,
                candidate.label.clone().unwrap_or_default(),
                bytes,
                record.text.clone(),
            ));
        }
    }
    if plan_selected {
        // Route the plan item through F5's one-shot machinery: make sure a plan request exists so
        // F5's attach (run after this block) applies it; an existing awaiting/applied request is
        // reused (one plan, no duplicate block).
        let state = restore_state(&events, latest_seq);
        let needs_request = state
            .as_ref()
            .is_none_or(|recovery| recovery.state == "unavailable");
        if needs_request && let Some(snapshot) = plan_before(&events, latest_seq) {
            let (task_id, parent_thread_id) = core
                .store
                .crew_task_for_worker(&thread.id)
                .ok()
                .flatten()
                .map(|(task, _)| {
                    let parent = core
                        .store
                        .crew_run(&task.id)
                        .ok()
                        .flatten()
                        .map(|run| run.lead_thread_id);
                    (Some(task.id), parent)
                })
                .unwrap_or((None, None));
            let _ = core.store.note_thread_event(
                &thread.id,
                PLAN_EVENT,
                json!({
                    "schema": 1,
                    "state": "requested",
                    "episode": latest_seq,
                    "at": at,
                    "task_id": task_id,
                    "parent_thread_id": parent_thread_id,
                    "plan_digest": snapshot.digest,
                    "item_count": snapshot.item_count,
                    "unfinished": snapshot.unfinished,
                }),
            );
        }
    }
    let text = if text_items.is_empty() {
        None
    } else {
        let Some(block) = render_selected_block(&text_items, &at, latest_seq, actor) else {
            let _ = write_event(
                core,
                &thread.id,
                state_event(
                    "unavailable",
                    selection_id,
                    latest_seq,
                    &at,
                    &items,
                    requested_bytes,
                    Outcome {
                        actor,
                        reason: Some("too_large"),
                        block_digest: None,
                    },
                ),
            );
            return None;
        };
        Some(block)
    };
    Some((request.clone(), text))
}

fn finish_selected_apply(
    core: &Core,
    thread: &Thread,
    request: &Value,
    block: Option<&str>,
) -> bool {
    let Ok(events) = core.store.thread_event_tail(&thread.id, 5_000) else {
        return false;
    };
    let Some(latest_seq) = super::latest_completed_compaction(&events) else {
        return false;
    };
    if events.iter().rev().find_map(restore_event) != Some(request) {
        return false;
    }
    let actor = super::event_actor(request);
    let Some(selection_id) = request.get("selection_id").and_then(Value::as_str) else {
        return false;
    };
    let Some(requested_episode) = request
        .get("episode")
        .and_then(Value::as_str)
        .and_then(super::parse_episode)
    else {
        return false;
    };
    if requested_episode != latest_seq {
        return false;
    }
    let at = now();
    let entries = event_items(request);
    let requested_bytes = request.get("bytes").and_then(Value::as_u64).unwrap_or(0);
    let plan_item = entries
        .iter()
        .any(|item| item_string(item, "kind").as_deref() == Some("plan_snapshot"));
    let has_text = entries
        .iter()
        .any(|item| item_string(item, "kind").as_deref() != Some("plan_snapshot"));
    let plan_applied = events.iter().rev().find_map(|row| {
        let AgUiEvent::Custom { name, value } = &row.event else {
            return None;
        };
        (name == PLAN_EVENT
            && value.get("state").and_then(Value::as_str) == Some("applied")
            && value.get("episode").and_then(Value::as_i64) == Some(latest_seq))
        .then_some(value)
    });
    if (has_text && block.is_none()) || (plan_item && plan_applied.is_none()) {
        let _ = write_event(
            core,
            &thread.id,
            state_event(
                "unavailable",
                selection_id,
                latest_seq,
                &at,
                &entries,
                requested_bytes,
                Outcome {
                    actor,
                    reason: Some("source_missing"),
                    block_digest: None,
                },
            ),
        );
        return false;
    }
    let (block_digest, plan_bytes) = match (block, plan_applied) {
        (Some(block), plan) => (
            sha256_hex(block.as_bytes()),
            plan.and_then(|value| value.get("block_bytes").and_then(Value::as_u64))
                .unwrap_or(0),
        ),
        (None, Some(plan)) => (
            plan.get("block_digest")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            plan.get("block_bytes").and_then(Value::as_u64).unwrap_or(0),
        ),
        (None, None) => return false,
    };
    if block_digest.is_empty() {
        return false;
    }
    let bytes = block.map(|block| block.len() as u64).unwrap_or(0) + plan_bytes;
    write_event(
        core,
        &thread.id,
        state_event(
            "applied",
            selection_id,
            latest_seq,
            &at,
            &entries,
            bytes,
            Outcome {
                actor,
                reason: None,
                block_digest: Some(&block_digest),
            },
        ),
    )
    .is_ok()
}

/// Coordinates the run-start attaches used by `crew_turn_context_inner`: Chief monitoring, K9
/// restored context (skipped for a bare `/compact`), F5 restored plan, K9 apply finish, checkpoint.
impl Core {
    pub(crate) fn attach_turn_restores(
        &self,
        thread: &Thread,
        context: &mut Option<String>,
        prompt: &str,
    ) {
        self.attach_chief_monitoring(thread, context);
        let bare_compact = matches!(
            crate::agents::driver::RunKind::parse(prompt),
            crate::agents::driver::RunKind::Compact
        );
        {
            // The same guard covers selection and cancellation. A cancellation that wins
            // prevents delivery; one that loses sees the applied record and is refused.
            let _claim = self.crew.lock_restore(&thread.id);
            let selected = if bare_compact {
                None
            } else {
                prepare_selection(self, thread)
            };
            let mut plan = None;
            self.attach_restored_plan_context(thread, &mut plan);
            if let Some((request, text)) = selected
                && finish_selected_apply(self, thread, &request, text.as_deref())
                && let Some(block) = text
            {
                append_block(context, &block);
            }
            if let Some(block) = plan {
                append_block(context, &block);
            }
        }
        self.attach_checkpoint_context(thread, context, prompt);
    }
}

fn append_block(context: &mut Option<String>, block: &str) {
    let text = context.get_or_insert_with(String::new);
    if !text.is_empty() {
        text.push('\n');
    }
    text.push_str(block);
}
