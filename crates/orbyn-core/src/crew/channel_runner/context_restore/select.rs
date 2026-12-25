//! K9-a Local route core: candidate list, select and cancel for person-selected recorded context.

use orbyn_contracts::{
    AgUiEvent, CancelContextRestoreRequest, ContextRestoreCandidates, SelectContextRestoreRequest,
    SessionContextRestore, ThreadEvent,
};
use serde_json::{Value, json};

use super::target::{Target, resolve_own_target, resolve_target};
use super::{
    ACTOR_PERSON, BLOCK_MAX_BYTES, CANDIDATES_MAX, Collected, ITEM_MAX_BYTES, SELECTION_MAX, block,
    candidates_response, collect, episode_name, event_actor, parse_episode, read_state_for_episode,
    refuse, valid_selection_id,
};
use crate::app::Core;
use crate::crew::plan_restore;
use crate::error::{CoreError, Result};
use crate::util::now;

const EVENT: &str = super::EVENT;

fn restore_value(row: &ThreadEvent) -> Option<&Value> {
    match &row.event {
        AgUiEvent::Custom { name, value } if name == EVENT => Some(value),
        _ => None,
    }
}

fn latest_for_episode(events: &[ThreadEvent], seq: i64) -> Option<&Value> {
    let episode = episode_name(seq);
    events.iter().rev().find_map(|row| {
        let value = restore_value(row)?;
        (value.get("episode").and_then(Value::as_str) == Some(episode.as_str())).then_some(value)
    })
}

fn latest_for_selection<'a>(
    events: &'a [ThreadEvent],
    seq: i64,
    selection_id: &str,
) -> Option<&'a Value> {
    let episode = episode_name(seq);
    events.iter().rev().find_map(|row| {
        let value = restore_value(row)?;
        (value.get("episode").and_then(Value::as_str) == Some(episode.as_str())
            && value.get("selection_id").and_then(Value::as_str) == Some(selection_id))
        .then_some(value)
    })
}

fn state_of(value: &Value) -> &str {
    value
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("unavailable")
}

/// Write the superseded audit event for any pending selection whose episode is no longer current.
pub(super) fn supersede_old_pending(
    core: &Core,
    worker: &str,
    events: &[ThreadEvent],
    latest_seq: i64,
) {
    // A previously requested selection may since have been applied or cancelled.
    let Some(value) = events.iter().rev().find_map(restore_value) else {
        return;
    };
    let Some(episode) = value
        .get("episode")
        .and_then(Value::as_str)
        .and_then(parse_episode)
    else {
        return;
    };
    if state_of(value) != "requested" || episode == latest_seq {
        return;
    }
    let Some(selection_id) = value.get("selection_id").and_then(Value::as_str) else {
        return;
    };
    let items = value.get("items").cloned().unwrap_or(json!([]));
    let count = items.as_array().map_or(0, Vec::len);
    let bytes = value.get("bytes").and_then(Value::as_u64).unwrap_or(0);
    let actor = event_actor(value);
    let _ = core.store.note_thread_event(
        worker,
        EVENT,
        json!({
            "schema": 1,
            "state": "superseded",
            "selection_id": selection_id,
            "episode": episode_name(episode),
            "actor": actor,
            "at": now(),
            "items": items,
            "item_count": count,
            "bytes": bytes,
            "reason": "episode_superseded",
        }),
    );
}

fn fresh_state(core: &Core, worker: &str, latest_seq: i64) -> Result<SessionContextRestore> {
    let events = core.store.thread_event_tail(worker, 5_000)?;
    read_state_for_episode(&events, latest_seq, Some(latest_seq))
        .ok_or_else(|| CoreError::NotFound("context restore selection".into()))
}

impl Core {
    /// `GET .../session/restore/candidates`: bounded metadata + redacted previews for the worker's
    /// latest completed compaction episode (or the explicitly named current episode).
    pub fn crew_context_restore_candidates(
        &self,
        thread_id: &str,
        worker_id: &str,
        episode: Option<&str>,
    ) -> Result<ContextRestoreCandidates> {
        let target = resolve_target(self, thread_id, worker_id, episode)?;
        self.candidates_in_target(worker_id, target)
    }

    /// A worker MCP tool's own candidate list: the caller's thread and latest completed episode.
    pub(crate) fn context_restore_candidates_own(
        &self,
        worker_id: &str,
        episode: Option<&str>,
    ) -> Result<ContextRestoreCandidates> {
        let target = resolve_own_target(self, worker_id, episode)?;
        self.candidates_in_target(worker_id, target)
    }

    fn candidates_in_target(
        &self,
        worker_id: &str,
        target: Target,
    ) -> Result<ContextRestoreCandidates> {
        let collected = collect(
            self,
            &target.worker,
            worker_id,
            target.latest_seq,
            &target.events,
        )?;
        Ok(candidates_response(worker_id, target.latest_seq, collected))
    }

    /// The worker's current episode name (`compaction:<seq>`), for a Chief or worker tool that
    /// omits an episode and means the latest completed compaction.
    pub(crate) fn context_restore_episode(
        &self,
        parent_thread_id: Option<&str>,
        worker_id: &str,
    ) -> Result<String> {
        let target = match parent_thread_id {
            Some(parent) => resolve_target(self, parent, worker_id, None)?,
            None => resolve_own_target(self, worker_id, None)?,
        };
        Ok(episode_name(target.latest_seq))
    }

    /// `POST .../session/restore/select`: validate the explicit selection against the current
    /// recorded candidates, caps and digests, then queue one pending selection for the next
    /// non-bare sent worker run. Never starts or queues a run.
    pub fn crew_context_restore_select(
        &self,
        thread_id: &str,
        request: &SelectContextRestoreRequest,
    ) -> Result<SessionContextRestore> {
        let target = resolve_target(
            self,
            thread_id,
            &request.worker_thread_id,
            Some(&request.episode),
        )?;
        self.select_in_target(target, request, ACTOR_PERSON)
    }

    /// A Chief Crew tool's selection: parent conversation + trusted project verified as for the
    /// person routes; the event records `actor` (`chief`).
    pub(crate) fn context_restore_select_as(
        &self,
        thread_id: &str,
        request: &SelectContextRestoreRequest,
        actor: &str,
    ) -> Result<SessionContextRestore> {
        let target = resolve_target(
            self,
            thread_id,
            &request.worker_thread_id,
            Some(&request.episode),
        )?;
        self.select_in_target(target, request, actor)
    }

    /// A worker MCP tool's own selection: the caller's thread and episode, recording `actor`
    /// (`worker`); a request naming another thread is refused.
    pub(crate) fn context_restore_select_own(
        &self,
        worker_id: &str,
        request: &SelectContextRestoreRequest,
        actor: &str,
    ) -> Result<SessionContextRestore> {
        if request.worker_thread_id != worker_id {
            return Err(CoreError::NotFound(format!(
                "worker thread {worker_id} in this conversation"
            )));
        }
        let target = resolve_own_target(self, worker_id, Some(&request.episode))?;
        self.select_in_target(target, request, actor)
    }

    fn select_in_target(
        &self,
        target: Target,
        request: &SelectContextRestoreRequest,
        actor: &str,
    ) -> Result<SessionContextRestore> {
        let selection_id = valid_selection_id(&request.selection_id)?;
        if request.items.is_empty() || request.items.len() > SELECTION_MAX {
            return Err(refuse(
                422,
                "restore_invalid_request",
                "Select 1 to 8 recorded items to restore.",
            ));
        }
        let mut ids = std::collections::BTreeSet::new();
        for item in &request.items {
            if item.id.trim().is_empty() || !ids.insert(item.id.as_str()) {
                return Err(refuse(
                    422,
                    "restore_invalid_request",
                    "A selection lists each recorded item once.",
                ));
            }
        }
        let _claim = self.crew.lock_restore(&target.worker.id);
        let events = self.store.thread_event_tail(&target.worker.id, 5_000)?;
        if super::latest_completed_compaction(&events) != Some(target.latest_seq) {
            return Err(refuse(
                409,
                "restore_episode_superseded",
                "A newer compaction episode has replaced this selection episode.",
            ));
        }
        supersede_old_pending(self, &target.worker.id, &events, target.latest_seq);
        if let Some(existing) = latest_for_selection(&events, target.latest_seq, &selection_id) {
            let latest = latest_for_episode(&events, target.latest_seq);
            let state = state_of(existing);
            if state == "requested"
                && latest.is_some_and(|value| {
                    value.get("selection_id").and_then(Value::as_str) != Some(selection_id.as_str())
                })
            {
                return Err(refuse(
                    409,
                    "restore_pending",
                    "Another context restore selection is pending for this compaction episode.",
                ));
            }
            return fresh_state(self, &target.worker.id, target.latest_seq);
        }
        if let Some(latest) = latest_for_episode(&events, target.latest_seq) {
            match state_of(latest) {
                "requested" => {
                    return Err(refuse(
                        409,
                        "restore_pending",
                        "Another context restore selection is pending for this compaction episode.",
                    ));
                }
                "applied" => {
                    return Err(refuse(
                        409,
                        "restore_already_applied",
                        "A context restore was already applied for this compaction episode.",
                    ));
                }
                _ => {}
            }
        }
        let collected = collect(
            self,
            &target.worker,
            &target.worker.id,
            target.latest_seq,
            &events,
        )?;
        let Some(compaction) = super::compaction_row(&events, target.latest_seq) else {
            return Err(refuse(
                409,
                "restore_no_compaction",
                "This worker has no completed context compaction to restore from.",
            ));
        };
        let at = now();
        let mut entries: Vec<Value> = Vec::new();
        let mut text_items: Vec<(String, String, String, String, u64, String)> = Vec::new();
        let mut plan_block: Option<String> = None;
        for item in &request.items {
            let Some(record) = collected.find(&item.id) else {
                return Err(refuse(
                    422,
                    "restore_item_unavailable",
                    "A selected recorded item is no longer available. Refresh the candidates and select again.",
                ));
            };
            let candidate = &record.candidate;
            if candidate.source_digest != item.source_digest {
                return Err(refuse(
                    422,
                    "restore_item_unavailable",
                    "A selected recorded item is no longer available. Refresh the candidates and select again.",
                ));
            }
            if candidate.bytes > ITEM_MAX_BYTES as u64 {
                return Err(refuse(
                    422,
                    "restore_item_unavailable",
                    "A selected recorded item is too large to restore (over 4 KiB).",
                ));
            }
            if !candidate.selectable {
                return Err(refuse(
                    422,
                    "restore_item_unavailable",
                    "A selected recorded item is no longer available. Refresh the candidates and select again.",
                ));
            }
            let mut entry = json!({
                "id": candidate.id,
                "kind": candidate.kind,
                "source": candidate.source,
                "ref": candidate.reference,
                "source_digest": candidate.source_digest,
                "bytes": candidate.bytes,
            });
            if let Some(label) = &candidate.label {
                entry["label"] = json!(label);
            }
            entries.push(entry);
            if candidate.kind == "plan_snapshot" {
                plan_block = Some(record.text.clone());
            } else {
                text_items.push((
                    candidate.kind.clone(),
                    candidate.reference.clone(),
                    candidate.source_digest.clone(),
                    candidate.label.clone().unwrap_or_default(),
                    candidate.bytes,
                    record.text.clone(),
                ));
            }
        }
        let text_block = if text_items.is_empty() {
            None
        } else {
            let Some(block) =
                block::render_selected_block(&text_items, &at, target.latest_seq, actor)
            else {
                return Err(CoreError::Refused {
                    status: 422,
                    code: "restore_over_cap",
                    message: "The selected recorded context is over the 12 KiB block limit. Select fewer or shorter items.".into(),
                    detail: Value::Null,
                });
            };
            Some(block)
        };
        let text_bytes = text_block.as_ref().map_or(0, String::len) as u64;
        let plan_bytes = plan_block.as_ref().map_or(0, String::len) as u64;
        let total_bytes = text_bytes + plan_bytes;
        if total_bytes > BLOCK_MAX_BYTES as u64 {
            return Err(CoreError::Refused {
                status: 422,
                code: "restore_over_cap",
                message: "The selected recorded context is over the 12 KiB block limit. Select fewer or shorter items.".into(),
                detail: json!({ "bytes": total_bytes, "limit": BLOCK_MAX_BYTES }),
            });
        }
        let _ = compaction;
        let value = json!({
            "schema": 1,
            "state": "requested",
            "selection_id": selection_id,
            "episode": episode_name(target.latest_seq),
            "actor": actor,
            "at": at,
            "items": entries,
            "item_count": entries.len(),
            "bytes": total_bytes,
        });
        self.store
            .note_thread_event(&target.worker.id, EVENT, value)?;
        fresh_state(self, &target.worker.id, target.latest_seq)
    }

    /// `POST .../session/restore/cancel`: cancel the pending selection by `selection_id`; idempotent
    /// once cancelled and never touches a run.
    pub fn crew_context_restore_cancel(
        &self,
        thread_id: &str,
        request: &CancelContextRestoreRequest,
    ) -> Result<SessionContextRestore> {
        let target = resolve_target(
            self,
            thread_id,
            &request.worker_thread_id,
            Some(&request.episode),
        )?;
        self.cancel_in_target(target, request, ACTOR_PERSON)
    }

    /// A Chief Crew tool's cancel: the parent conversation and trusted project are verified; the
    /// cancellation event records `actor` (`chief`).
    pub(crate) fn context_restore_cancel_as(
        &self,
        thread_id: &str,
        request: &CancelContextRestoreRequest,
        actor: &str,
    ) -> Result<SessionContextRestore> {
        let target = resolve_target(
            self,
            thread_id,
            &request.worker_thread_id,
            Some(&request.episode),
        )?;
        self.cancel_in_target(target, request, actor)
    }

    fn cancel_in_target(
        &self,
        target: Target,
        request: &CancelContextRestoreRequest,
        actor: &str,
    ) -> Result<SessionContextRestore> {
        let selection_id = valid_selection_id(&request.selection_id)?;
        let _claim = self.crew.lock_restore(&target.worker.id);
        let events = self.store.thread_event_tail(&target.worker.id, 5_000)?;
        if super::latest_completed_compaction(&events) != Some(target.latest_seq) {
            return Err(refuse(
                409,
                "restore_episode_superseded",
                "A newer compaction episode has replaced this selection episode.",
            ));
        }
        let Some(existing) = latest_for_selection(&events, target.latest_seq, &selection_id) else {
            return Err(CoreError::NotFound(format!(
                "context restore selection {selection_id}"
            )));
        };
        match state_of(existing) {
            "applied" => {
                return Err(refuse(
                    409,
                    "restore_already_applied",
                    "A context restore already applied for this compaction episode cannot be cancelled.",
                ));
            }
            "requested" => {
                let items = existing.get("items").cloned().unwrap_or(json!([]));
                let count = items.as_array().map_or(0, Vec::len);
                let bytes = existing.get("bytes").and_then(Value::as_u64).unwrap_or(0);
                self.store.note_thread_event(
                    &target.worker.id,
                    EVENT,
                    json!({
                        "schema": 1,
                        "state": "cancelled",
                        "selection_id": selection_id,
                        "episode": episode_name(target.latest_seq),
                        "actor": actor,
                        "at": now(),
                        "items": items,
                        "item_count": count,
                        "bytes": bytes,
                        "reason": "cancelled",
                    }),
                )?;
            }
            _ => {}
        }
        fresh_state(self, &target.worker.id, target.latest_seq)
    }
}

/// Keep imports and constants visible to tests through the module.
#[allow(dead_code)]
const _CANDIDATES_MAX: usize = CANDIDATES_MAX;
#[allow(dead_code)]
fn _collected_type(_: &Collected) {}
#[allow(dead_code)]
fn _plan_digest(_: &plan_restore::PlanSnapshot) {}
