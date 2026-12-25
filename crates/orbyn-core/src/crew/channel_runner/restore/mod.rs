//! F5 restore-once: a Crew worker can ask to restore its own last recorded pre-compaction plan
//! after its local to-dos were lost to context compaction. State is event-based on the worker
//! thread (`crew.plan_restore`), applied once at the next run's context, and never invents a plan,
//! writes code, copies another worker's plan or touches the Chief's checklist.

use std::collections::HashMap;
use std::sync::Arc;

use orbyn_contracts::{
    AgUiEvent, ContextHandoff, ContextHandoffStrategy, CrewError, ErrorCode, HistoricalItem,
    HistoricalItemKind, Thread,
};
use serde_json::{Value, json};

use super::wake::render_crew_handoff_enrichment;
use crate::app::Core;
use crate::crew::guard::{redact, refuse_secret};
use crate::crew::lifecycle::is_final;
use crate::crew::start::Caller;
use crate::crew::tool::{RESTORE_PLAN_TOOL, invalid};
use crate::redaction::{Surface, redactor_from};
use crate::store::Store;
use crate::tools::mcp::McpBinding;
use crate::util::{now, sha256_hex};

use crate::crew::plan_restore::{
    EVENT_TAIL, PLAN_RESTORE_EVENT, latest_compaction, plan_after, plan_before, plan_recovery,
    render_restored_plan_block, restore_state,
};

/// Worker prompt queued when a running worker asks for a restore, so a next run can apply it.
pub(crate) const PLAN_RESTORE_NOTE_EVENT: &str = "crew-plan-restore-note";

pub(crate) fn truncate_utf8_prefix(text: &str, max_bytes: usize) -> &str {
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(crate) fn scrub_text(store: &Store, project_id: Option<&str>, raw: &str) -> String {
    let crew = redact(raw);
    redactor_from(store, Surface::Agents, project_id).map_or(crew.clone(), |r| r.labelled(&crew))
}

pub(crate) fn make_historical_item(
    id: String,
    kind: HistoricalItemKind,
    role: Option<&str>,
    tid: &str,
    seq: i64,
    text: String,
    status: Option<&str>,
) -> HistoricalItem {
    HistoricalItem {
        id,
        kind,
        role: role.map(str::to_owned),
        thread_id: tid.to_owned(),
        run_id: None,
        seq,
        ts: now(),
        text,
        status: status.map(str::to_owned),
        truncated: false,
    }
}

struct Cx<'a>(&'a Store, Option<&'a str>, &'a str, i64);
impl Cx<'_> {
    fn push(
        &self,
        dst: &mut Vec<HistoricalItem>,
        id: String,
        k: HistoricalItemKind,
        r: &str,
        raw: &str,
        st: Option<&str>,
    ) {
        self.at(dst, id, (k, r, self.3), raw, st);
    }
    fn at(
        &self,
        dst: &mut Vec<HistoricalItem>,
        id: String,
        meta: (HistoricalItemKind, &str, i64),
        raw: &str,
        st: Option<&str>,
    ) {
        let t = scrub_text(self.0, self.1, raw.trim());
        if !t.is_empty() {
            dst.push(make_historical_item(
                id,
                meta.0,
                Some(meta.1),
                self.2,
                meta.2,
                t,
                st,
            ));
        }
    }
}

pub(crate) fn extract_thread_items(
    store: &Store,
    tid: &str,
    proj: Option<&str>,
    through: i64,
) -> (Vec<HistoricalItem>, Vec<HistoricalItem>) {
    use HistoricalItemKind::{
        ActivePlan, AssistantMessage, CommandExecution, Error, PinnedConstraint, UserMessage,
    };
    let (mut pinned, mut timeline) = (Vec::new(), Vec::new());
    let Ok(thread) = store.thread(tid) else {
        return (pinned, timeline);
    };
    let c = Cx(store, proj, tid, through);
    if let Some(g) = &thread.goal {
        c.push(
            &mut pinned,
            format!("goal:{tid}"),
            PinnedConstraint,
            "goal",
            &g.objective,
            Some(&g.status),
        );
    }
    if let Ok(ps) = store.session_plan(tid)
        && let Some(p) = ps.plan
    {
        c.push(
            &mut pinned,
            format!("constraints:{}", p.id),
            PinnedConstraint,
            "constraints",
            &p.constraints,
            None,
        );
        let st: Vec<_> = p
            .steps
            .iter()
            .map(|s| format!("- [{}] {}", if s.completed { "x" } else { " " }, s.title))
            .collect();
        let body = if st.is_empty() {
            p.markdown
        } else {
            format!("{}\n{}", p.title, st.join("\n"))
        };
        c.push(
            &mut pinned,
            format!("plan:{}", p.id),
            ActivePlan,
            "active_plan",
            &body,
            Some("active"),
        );
    }
    let (mut roles, mut order, mut msgs) = (
        HashMap::new(),
        Vec::new(),
        HashMap::<String, (i64, String, String)>::new(),
    );
    let events = match store.effective_handoff_events(tid, through, &[]) {
        Ok(events) => events,
        Err(err) => {
            tracing::warn!(
                thread_id = tid,
                through,
                %err,
                "failed to read effective handoff events for thread context restore"
            );
            Vec::new()
        }
    };
    for ev in events {
        match ev.event {
            AgUiEvent::TextMessageStart { message_id, role } => {
                roles.insert(message_id, role);
            }
            AgUiEvent::TextMessageContent { message_id, delta } => {
                let r = roles
                    .get(&message_id)
                    .cloned()
                    .unwrap_or_else(|| "assistant".into());
                msgs.entry(message_id.clone())
                    .and_modify(|e| e.2.push_str(&delta))
                    .or_insert_with(|| {
                        order.push(message_id);
                        (ev.seq, r, delta)
                    });
            }
            AgUiEvent::ToolCallStart {
                tool_call_id,
                tool_call_name,
                ..
            } => c.at(
                &mut timeline,
                format!("tool:{tool_call_id}"),
                (CommandExecution, "outcome", ev.seq),
                &format!("tool {tool_call_name}"),
                Some("started"),
            ),
            AgUiEvent::RunError { message, .. } => c.at(
                &mut timeline,
                format!("err:{}", ev.seq),
                (Error, "error", ev.seq),
                &message,
                Some("failed"),
            ),
            _ => {}
        }
    }
    for id in order {
        if let Some((seq, r, body)) = msgs.remove(&id)
            && !crate::store::is_internal_chief_nudge_text(&r, &body)
        {
            c.at(
                &mut timeline,
                id,
                (
                    if r == "user" {
                        UserMessage
                    } else {
                        AssistantMessage
                    },
                    &r,
                    seq,
                ),
                &body,
                None,
            );
        }
    }
    timeline.sort_by_key(|item| item.seq);
    (pinned, timeline)
}

/// Returns the latest `CrewHandoff` record for `thread_id`, preferring a `Ready` entry.
pub(crate) fn latest_crew_handoff(store: &Store, thread_id: &str) -> Option<ContextHandoff> {
    if let Ok(Some(ready)) = store.latest_ready_context_handoff(thread_id)
        && ready.strategy == ContextHandoffStrategy::CrewHandoff
    {
        return Some(ready);
    }
    store
        .list_context_handoffs(thread_id)
        .ok()?
        .into_iter()
        .find(|h| h.strategy == ContextHandoffStrategy::CrewHandoff)
}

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
        let note_unavail =
            |reason: &str, ep: i64, at: &str| {
                let _ = self.store.note_thread_event(worker, PLAN_RESTORE_EVENT, json!({
                "schema": 1, "state": "unavailable", "episode": ep, "at": at, "reason": reason,
                "task_id": target.task_id, "parent_thread_id": target.parent_thread_id,
            }));
            };
        let crew_handoff = latest_crew_handoff(&self.store, worker)
            .filter(|h| !h.summary_text.trim().is_empty() || !h.included_items.is_empty());
        let snapshot = plan_before(&events, compaction_seq);
        if snapshot.is_none() && crew_handoff.is_none() {
            note_unavail("no_pre_compaction_plan", compaction_seq, &now());
            return Err(invalid(
                "No pre-compaction plan snapshot is recorded for this worker; nothing can be restored.",
            ));
        }
        let (plan_digest, item_count, unfinished) = match &snapshot {
            Some(snap) => (snap.digest.clone(), snap.item_count, snap.unfinished),
            None => {
                let h = crew_handoff.as_ref().expect("checked above");
                (
                    sha256_hex(h.id.as_bytes()),
                    u32::try_from(h.included_items.len().max(1)).unwrap_or(u32::MAX),
                    Some(1),
                )
            }
        };
        if let Some(r) = restore_state(&events, compaction_seq) {
            match r.state.as_str() {
                "restored" => {
                    return Err(CrewError::new(
                        ErrorCode::InvalidTransition,
                        "This worker's plan was already restored once for this compaction.",
                    ));
                }
                "awaiting" => {
                    return Ok(json!({
                        "state": "awaiting", "episode": r.episode, "requested_at": r.requested_at,
                        "item_count": r.item_count, "unfinished": r.unfinished, "plan_digest": r.plan_digest, "deduplicated": true,
                        "next_step": "Your own last pre-compaction plan is already scheduled for the start of your next run. Do not request it again."
                    }));
                }
                _ => {}
            }
        }
        let at = now();
        let event = json!({
            "schema": 1, "state": "requested", "episode": compaction_seq, "at": at,
            "task_id": target.task_id, "parent_thread_id": target.parent_thread_id,
            "plan_digest": plan_digest, "item_count": item_count, "unfinished": unfinished,
        });
        self.store
            .note_thread_event(worker, PLAN_RESTORE_EVENT, event)
            .map_err(|e| CrewError::new(ErrorCode::InvalidObject, e.public_message()))?;
        let mut queued = false;
        if target.running
            && let Err(error) = self
                .runs
                .enqueue_crew_note(worker, &plan_restore_note(), &[])
        {
            let _ = self.store.note_thread_event(worker, PLAN_RESTORE_EVENT, json!({
                "schema": 1, "state": "cancelled", "episode": compaction_seq, "at": now(),
                "requested_at": at, "reason": "note_not_queued", "task_id": target.task_id, "parent_thread_id": target.parent_thread_id,
            }));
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
            "state": "awaiting", "episode": format!("compaction:{compaction_seq}"), "requested_at": at,
            "item_count": item_count, "unfinished": unfinished, "plan_digest": plan_digest, "deduplicated": false,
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
        let note_stop = |st: &str, reason: &str| {
            let _ = self.store.note_thread_event(&thread.id, PLAN_RESTORE_EVENT, json!({
                "schema": 1, "state": st, "episode": compaction.seq, "at": at, "requested_at": requested_at, "reason": reason,
            }));
        };
        if plan_after(&events, compaction.seq) {
            return note_stop("cancelled", "plan_reappeared");
        }
        let crew_handoff = latest_crew_handoff(&self.store, &thread.id);
        let enrichment = crew_handoff
            .as_ref()
            .and_then(render_crew_handoff_enrichment);
        let handoff_id = crew_handoff.as_ref().map(|h| h.id.clone());
        let mut record_applied = |digest: String,
                                  item_count: u32,
                                  unfinished: Option<u32>,
                                  primary: &str,
                                  extra: Option<&str>| {
            let applied = json!({
                "schema": 1, "state": "applied", "episode": compaction.seq, "at": at, "requested_at": requested_at,
                "plan_digest": digest, "item_count": item_count, "unfinished": unfinished,
                "block_digest": sha256_hex(primary.as_bytes()), "block_bytes": primary.len(), "handoff_id": handoff_id,
            });
            if let Err(error) =
                self.store
                    .note_thread_event(&thread.id, PLAN_RESTORE_EVENT, applied)
            {
                tracing::warn!(%error, worker = %thread.id, "could not record the restored plan application");
                return;
            }
            let text = context.get_or_insert_with(String::new);
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(primary);
            if let Some(extra_block) = extra {
                text.push('\n');
                text.push_str(extra_block);
            }
        };
        if let Some(snapshot) = plan_before(&events, compaction.seq) {
            let Some(block) = render_restored_plan_block(&snapshot, &at) else {
                return note_stop("unavailable", "plan_not_renderable");
            };
            return record_applied(
                snapshot.digest,
                snapshot.item_count,
                snapshot.unfinished,
                &block,
                enrichment.as_deref(),
            );
        }
        let Some(enrich_block) = enrichment else {
            return note_stop("unavailable", "no_pre_compaction_plan");
        };
        let handoff = crew_handoff.expect("enrichment requires handoff");
        let item_count = u32::try_from(handoff.included_items.len().max(1)).unwrap_or(u32::MAX);
        record_applied(
            sha256_hex(handoff.id.as_bytes()),
            item_count,
            Some(1),
            &enrich_block,
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::wake::{
        build_crew_handoff, render_crew_handoff_enrichment, tests::crew_threads,
    };
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn crew_handoff_enriches_post_compaction_plan_restore() {
        let dir = TempDir::new();
        let (core, _, worker) = crew_threads(&dir);
        let outs = ["wrote parser.rs".into()];
        let h = build_crew_handoff(
            &core.store,
            &worker.id,
            Some("codex"),
            Some("codex"),
            Some("Finish parser"),
            Some("Step 1: AST"),
            &outs,
        )
        .unwrap();
        let loaded = latest_crew_handoff(&core.store, &worker.id).unwrap();
        assert_eq!(loaded.id, h.id);
        let block = render_crew_handoff_enrichment(&loaded).unwrap();
        assert!(
            block.contains("Finish parser")
                && block.contains("Step 1: AST")
                && block.contains("wrote parser.rs")
        );
    }
}
