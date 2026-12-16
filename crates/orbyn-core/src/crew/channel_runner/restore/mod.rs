//! F5 restore-once: a Crew worker can ask to restore its own last recorded pre-compaction plan
//! after its local to-dos were lost to context compaction. State is event-based on the worker
//! thread (`crew.plan_restore`), applied once at the next run's context, and never invents a plan,
//! writes code, copies another worker's plan or touches the Chief's checklist.

use std::sync::Arc;

use orbyn_contracts::{CrewError, ErrorCode, Thread};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::guard::refuse_secret;
use crate::crew::lifecycle::is_final;
use crate::crew::start::Caller;
use crate::crew::tool::{RESTORE_PLAN_TOOL, invalid};
use crate::tools::mcp::McpBinding;
use crate::util::{now, sha256_hex};

use crate::crew::plan_restore::{
    EVENT_TAIL, PLAN_RESTORE_EVENT, latest_compaction, plan_after, plan_before, plan_recovery,
    render_restored_plan_block, restore_state,
};

/// Worker prompt queued when a running worker asks for a restore, so a next run can apply it.
pub(crate) const PLAN_RESTORE_NOTE_EVENT: &str = "crew-plan-restore-note";

struct RestoreTarget {
    worker: String,
    task_id: Option<String>,
    parent_thread_id: Option<String>,
    running: bool,
}

/// The tool spec listed for Crew workers (channel bots and formal workers).
pub(crate) fn restore_plan_tool_spec() -> Value {
    json!({
        "name": RESTORE_PLAN_TOOL,
        "description": "Restore your own last pre-compaction plan once when your local to-dos were lost after context compaction. Takes no arguments. Only your own recorded plan snapshot before the latest completed compaction can be restored; nothing is invented and the Chief's checklist is not substituted. The plan is applied once at the start of your next run; a repeat request for the same compaction is refused.",
        "inputSchema": {"type":"object", "properties":{}, "additionalProperties":false}
    })
}

fn plan_restore_note() -> String {
    format!(
        "<{PLAN_RESTORE_NOTE_EVENT}/>\nYour own last pre-compaction plan is restored once at the start of this run if it is still missing. Continue from it; do not request restoration again."
    )
}

impl Core {
    /// `crew_restore_plan`: the current worker asks once per compaction episode to restore its own
    /// last recorded pre-compaction plan. Never invents a plan, copies another worker's plan or
    /// changes work ownership/state.
    pub(crate) async fn crew_restore_plan_tool(
        self: &Arc<Self>,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        if !self.crew_enabled() {
            return Err(CrewError::new(ErrorCode::UnknownTool, RESTORE_PLAN_TOOL));
        }
        refuse_secret(args)?;
        if !args.as_object().is_some_and(|fields| fields.is_empty()) {
            return Err(invalid("crew_restore_plan takes no arguments"));
        }
        let target = self.restore_target(binding)?;
        let worker = target.worker.as_str();
        let events = self
            .store
            .thread_event_tail(worker, EVENT_TAIL)
            .map_err(|error| CrewError::new(ErrorCode::InvalidObject, error.public_message()))?;
        let Some(compaction) = latest_compaction(&events) else {
            return Err(invalid(
                "No completed context compaction is recorded for this worker; there is no lost plan to restore.",
            ));
        };
        let compaction_seq = compaction.seq;
        if plan_after(&events, compaction_seq) {
            return Err(invalid(
                "Your local plan is already present after the last compaction; no restore is needed.",
            ));
        }
        let Some(snapshot) = plan_before(&events, compaction_seq) else {
            let at = now();
            let _ = self.store.note_thread_event(
                worker,
                PLAN_RESTORE_EVENT,
                json!({
                    "schema": 1,
                    "state": "unavailable",
                    "episode": compaction_seq,
                    "at": at,
                    "reason": "no_pre_compaction_plan",
                    "task_id": target.task_id,
                    "parent_thread_id": target.parent_thread_id,
                }),
            );
            return Err(invalid(
                "No pre-compaction plan snapshot is recorded for this worker; nothing can be restored.",
            ));
        };
        if let Some(recovery) = restore_state(&events, compaction_seq) {
            match recovery.state.as_str() {
                "restored" => {
                    return Err(CrewError::new(
                        ErrorCode::InvalidTransition,
                        "This worker's plan was already restored once for this compaction.",
                    ));
                }
                "awaiting" => {
                    return Ok(json!({
                        "state": "awaiting",
                        "episode": recovery.episode,
                        "requested_at": recovery.requested_at,
                        "item_count": recovery.item_count,
                        "unfinished": recovery.unfinished,
                        "plan_digest": recovery.plan_digest,
                        "deduplicated": true,
                        "next_step": "Your own last pre-compaction plan is already scheduled for the start of your next run. Do not request it again."
                    }));
                }
                // `unavailable` is retryable only if a snapshot is now readable; record the new request below.
                _ => {}
            }
        }
        let at = now();
        let event = json!({
            "schema": 1,
            "state": "requested",
            "episode": compaction_seq,
            "at": at,
            "task_id": target.task_id,
            "parent_thread_id": target.parent_thread_id,
            "plan_digest": snapshot.digest,
            "item_count": snapshot.item_count,
            "unfinished": snapshot.unfinished,
        });
        self.store
            .note_thread_event(worker, PLAN_RESTORE_EVENT, event)
            .map_err(|error| CrewError::new(ErrorCode::InvalidObject, error.public_message()))?;
        let mut queued = false;
        if target.running
            && let Err(error) = self
                .runs
                .enqueue_crew_note(worker, &plan_restore_note(), &[])
        {
            let _ = self.store.note_thread_event(
                worker,
                PLAN_RESTORE_EVENT,
                json!({
                    "schema": 1,
                    "state": "cancelled",
                    "episode": compaction_seq,
                    "at": now(),
                    "requested_at": at,
                    "reason": "note_not_queued",
                    "task_id": target.task_id,
                    "parent_thread_id": target.parent_thread_id,
                }),
            );
            return Err(CrewError::new(
                ErrorCode::InvalidObject,
                format!(
                    "could not schedule the next worker turn for plan restoration: {}",
                    error.public_message()
                ),
            ));
        } else if target.running {
            queued = true;
        }
        Ok(json!({
            "state": "awaiting",
            "episode": format!("compaction:{compaction_seq}"),
            "requested_at": at,
            "item_count": snapshot.item_count,
            "unfinished": snapshot.unfinished,
            "plan_digest": snapshot.digest,
            "deduplicated": false,
            "next_step": if queued {
                "End this turn; your own last pre-compaction plan is restored once at the start of your next run. Do not request it again."
            } else {
                "Your own last pre-compaction plan is restored once at the start of your next run. Do not request it again."
            },
        }))
    }

    fn restore_target(&self, binding: &McpBinding) -> Result<RestoreTarget, CrewError> {
        let unauthorized = || {
            CrewError::new(
                ErrorCode::NotAuthorized,
                "Only the current Crew worker can request restoration of its own plan.",
            )
        };
        let worker = binding.scope.thread_id.as_str();
        let thread = self.store.thread(worker).map_err(|_| unauthorized())?;
        if thread.project_id != binding.scope.project_id {
            return Err(unauthorized());
        }
        let caller = self.crew_caller(binding)?;
        match caller {
            Caller::Worker { task, .. } => {
                if is_final(&task.state) {
                    return Err(CrewError::new(ErrorCode::RunEnded, "this run has ended"));
                }
                if let Some(active) = thread.active_run.as_ref()
                    && active.id != binding.scope.run_id
                {
                    return Err(unauthorized());
                }
                let run = self.store.crew_run(&task.id).ok().flatten();
                let parent_thread_id = run.map(|run| run.lead_thread_id).or_else(|| {
                    thread
                        .lifecycle
                        .as_ref()
                        .and_then(|life| life.parent_thread_id.clone())
                });
                Ok(RestoreTarget {
                    worker: worker.to_owned(),
                    task_id: Some(task.id),
                    parent_thread_id,
                    running: thread.active_run.is_some(),
                })
            }
            Caller::ChannelBot => {
                let active = {
                    let reg = self
                        .crew
                        .channel_runs
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    reg.active_by_child.get(worker).cloned()
                };
                let Some(active) = active else {
                    return Err(unauthorized());
                };
                if active.project_id != binding.scope.project_id
                    || thread
                        .active_run
                        .as_ref()
                        .is_none_or(|run| run.id != binding.scope.run_id)
                {
                    return Err(unauthorized());
                }
                Ok(RestoreTarget {
                    worker: worker.to_owned(),
                    task_id: Some(active.task_id),
                    parent_thread_id: Some(active.parent_thread_id),
                    running: true,
                })
            }
            _ => Err(unauthorized()),
        }
    }

    /// At a worker run start, attach its pending restored-plan block once and mark it applied.
    /// Called for every context build; it is a no-op unless this thread has an awaiting restore.
    pub(crate) fn attach_restored_plan_context(
        &self,
        thread: &Thread,
        context: &mut Option<String>,
    ) {
        if !self.crew_enabled() || !self.is_crew_worker_thread(&thread.id) {
            return;
        }
        let Ok(events) = self.store.thread_event_tail(&thread.id, EVENT_TAIL) else {
            return;
        };
        let Some(recovery) = plan_recovery(&events) else {
            return;
        };
        if recovery.state != "awaiting" {
            return;
        }
        let Some(compaction) = latest_compaction(&events) else {
            return;
        };
        let at = now();
        let requested_at = recovery.requested_at.clone().unwrap_or_else(|| at.clone());
        // A plan may have reappeared between the request and this run; then no restore is needed
        // and the old snapshot is never injected over the worker's current plan.
        if plan_after(&events, compaction.seq) {
            let _ = self.store.note_thread_event(
                &thread.id,
                PLAN_RESTORE_EVENT,
                json!({
                    "schema": 1,
                    "state": "cancelled",
                    "episode": compaction.seq,
                    "at": at,
                    "requested_at": requested_at,
                    "reason": "plan_reappeared",
                }),
            );
            return;
        }
        let Some(snapshot) = plan_before(&events, compaction.seq) else {
            let _ = self.store.note_thread_event(
                &thread.id,
                PLAN_RESTORE_EVENT,
                json!({
                    "schema": 1,
                    "state": "unavailable",
                    "episode": compaction.seq,
                    "at": at,
                    "reason": "no_pre_compaction_plan",
                }),
            );
            return;
        };
        let Some(block) = render_restored_plan_block(&snapshot, &at) else {
            let _ = self.store.note_thread_event(
                &thread.id,
                PLAN_RESTORE_EVENT,
                json!({
                    "schema": 1,
                    "state": "unavailable",
                    "episode": compaction.seq,
                    "at": at,
                    "requested_at": requested_at,
                    "reason": "plan_not_renderable",
                }),
            );
            return;
        };
        let applied = json!({
            "schema": 1,
            "state": "applied",
            "episode": compaction.seq,
            "at": at,
            "requested_at": requested_at,
            "plan_digest": snapshot.digest,
            "item_count": snapshot.item_count,
            "unfinished": snapshot.unfinished,
            "block_digest": sha256_hex(block.as_bytes()),
            "block_bytes": block.len(),
        });
        if let Err(error) = self
            .store
            .note_thread_event(&thread.id, PLAN_RESTORE_EVENT, applied)
        {
            tracing::warn!(%error, worker = %thread.id, "could not record the restored plan application");
            return;
        }
        let text = context.get_or_insert_with(String::new);
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&block);
    }
}
