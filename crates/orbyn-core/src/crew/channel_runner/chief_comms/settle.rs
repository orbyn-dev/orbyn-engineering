//! Pre-close 5-case settlement for `ToolOnly` Chief of Staff runs (`#4668` / `#4672`).

use orbyn_contracts::{
    AgUiEvent, ChiefCommsMode, ChiefEmptyNoticeEvent, ChiefMessageEvent, ChiefMessageKind,
    ChiefSilentHandoffEvent,
};
use serde_json::json;

use super::tool::MAX_TELL_USER_MESSAGE_BYTES;
use crate::app::Core;
use crate::error::Result;
use crate::governance::approvals::RunScope;
use crate::store::AuditRecord;

pub(crate) const CHIEF_EMPTY_NOTICE_MESSAGE: &str =
    "Chief finished without posting an update. Open Activity to inspect.";

fn chief_comms_audit(
    scope: &RunScope,
    action: &str,
    target: String,
    detail: serde_json::Value,
) -> AuditRecord {
    AuditRecord {
        actor: "system:chief_comms".into(),
        action: action.into(),
        target,
        decision: None,
        source: "system".into(),
        thread_id: Some(scope.thread_id.clone()),
        run_id: Some(scope.run_id.clone()),
        detail,
    }
}

fn cap_fallback_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = crate::redaction::cut_safely(text, text[..end].chars().count());
    if cut.is_empty() {
        "[redacted]".into()
    } else {
        cut
    }
}

impl Core {
    /// True when `run_id` was committed in `ChiefCommsMode::ToolOnly`.
    pub(crate) fn run_is_tool_only_chief(&self, run_id: &str) -> bool {
        self.store.run_chief_comms_mode(run_id).ok().flatten() == Some(ChiefCommsMode::ToolOnly)
    }

    pub(crate) fn has_pending_goal_or_ci_work(&self, thread_id: &str) -> Result<bool> {
        if let Some(g) = self.store.crew_goal(thread_id)?
            && g.state == "active"
            && (super::super::goals::delivery_wait::pending(&g).is_some()
                || g.attempts.iter().any(|a| {
                    a.superseded_at.is_none() && matches!(a.state.as_str(), "queued" | "running")
                }))
        {
            return Ok(true);
        }
        let has_ci = self
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .goal_ci_rechecks
            .contains_key(thread_id);
        let has_task = self
            .store
            .crew_tasks_led_by(thread_id)?
            .iter()
            .any(|t| !crate::crew::lifecycle::is_final(&t.state) && t.state != "needs_person");
        Ok(has_ci || has_task)
    }

    /// Runs pre-close 5-case settlement for a `Completed` `ToolOnly` Chief run while active in SQLite,
    /// returning committed/promoted public `(message_id, text)` entries for `LinkCollector` & M20.
    pub(crate) fn settle_chief_comms_run(
        &self,
        scope: &RunScope,
        last_post_tool_internal_text: &str,
        is_nudge_turn: bool,
    ) -> Result<Vec<(String, String)>> {
        let _commit_guard = self.crew.chief_comms.lock_commit(&scope.run_id);

        // Case 1: Chief sent >= 1 deliberate user message via `crew_tell_user`.
        let committed = self.chief_comms_committed_messages(&scope.run_id);
        if !committed.is_empty() {
            return Ok(committed
                .into_iter()
                .map(|m| (m.message_id, m.text))
                .collect());
        }

        // Case 2: Zero `crew_tell_user`, but delegated work, a fast-worker wake batch,
        // pending goal/CI work, or an unheld queued crew note is in flight -> silent handoff.
        let active_bots = self.crew.channels.active_bots(&scope.thread_id);
        let active_workers = u32::try_from(active_bots.len()).unwrap_or(u32::MAX);
        let (pending_wake_batches, batch_bots) = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                reg.wake.pending_batch_count(&scope.thread_id),
                reg.wake.pending_batch_bots(&scope.thread_id),
            )
        };
        let s = &self.store;
        if active_workers > 0
            || pending_wake_batches > 0
            || self.has_pending_goal_or_ci_work(&scope.thread_id)?
            || s.has_queued_crew_note(&scope.thread_id)?
        {
            let mut delegated_bots: Vec<String> =
                active_bots.iter().map(|b| b.bot_id.clone()).collect();
            for bot_id in batch_bots {
                if !delegated_bots.contains(&bot_id) {
                    delegated_bots.push(bot_id);
                }
            }
            delegated_bots.sort();
            s.mark_run_silent_handoff(&scope.run_id)?;
            let audit = chief_comms_audit(
                scope,
                "crew.chief_comms.silent_handoff",
                scope.run_id.clone(),
                json!({
                    "thread_id": scope.thread_id, "run_id": scope.run_id,
                    "delegated_bots": delegated_bots, "active_workers": active_workers,
                    "pending_wake_batches": pending_wake_batches,
                }),
            );
            let event = ChiefSilentHandoffEvent {
                run_id: scope.run_id.clone(),
                delegated_bots,
                active_workers,
                pending_wake_batches,
            }
            .into_event();
            s.append_run_events_with_audit(&scope.run_id, &audit, &[event])?;
            return Ok(Vec::new());
        }

        // Case 3: Zero `crew_tell_user`, idle thread, non-empty post-tool internal prose ->
        // fail-closed redact + promote atomically as a `fallback` message.
        let trimmed_internal = last_post_tool_internal_text.trim();
        if !trimmed_internal.is_empty() {
            match self.sanitize_chief_comms_text(trimmed_internal) {
                Ok(sanitized) if !sanitized.trim().is_empty() => {
                    let promoted =
                        cap_fallback_bytes(sanitized.trim(), MAX_TELL_USER_MESSAGE_BYTES);
                    let message_id = format!("chief-msg-{}-fallback", scope.run_id);
                    let audit = chief_comms_audit(
                        scope,
                        "crew.chief_comms.fallback",
                        message_id.clone(),
                        json!({
                            "thread_id": scope.thread_id, "run_id": scope.run_id,
                            "message_id": message_id, "reason": "omitted_comms_tool",
                            "bytes": promoted.len(),
                        }),
                    );
                    let events = [
                        ChiefMessageEvent {
                            message_id: message_id.clone(),
                            run_id: scope.run_id.clone(),
                            kind: ChiefMessageKind::Fallback,
                            headline: None,
                            worker_refs: Vec::new(),
                            fallback_reason: Some("omitted_comms_tool".into()),
                            call_index: 1,
                        }
                        .into_event(),
                        AgUiEvent::TextMessageStart {
                            message_id: message_id.clone(),
                            role: "assistant".into(),
                        },
                        AgUiEvent::TextMessageContent {
                            message_id: message_id.clone(),
                            delta: promoted.clone(),
                        },
                        AgUiEvent::TextMessageEnd {
                            message_id: message_id.clone(),
                        },
                    ];
                    s.append_run_events_with_audit(&scope.run_id, &audit, &events)?;
                    return Ok(vec![(message_id, promoted)]);
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        run = %scope.run_id,
                        reason = %error.message,
                        "fail-closed redaction prevented Chief fallback promotion; emitting empty notice"
                    );
                    self.commit_chief_empty_notice(scope, "redaction_unavailable")?;
                    return Ok(Vec::new());
                }
            }
        }

        // Case 4: Zero `crew_tell_user`, idle thread, empty post-tool internal prose ->
        // at most 1 bounded internal nudge for a human-initiated turn; otherwise warn notice.
        if !s.run_is_crew_note(&scope.run_id)?
            && !is_nudge_turn
            && s.list_queue(&scope.thread_id)?.is_empty()
            && self
                .crew
                .chief_comms
                .try_claim_thread_nudge(&scope.thread_id)
        {
            s.mark_run_silent_handoff(&scope.run_id)?;
            s.append_audit(&chief_comms_audit(
                scope,
                "crew.chief_comms.empty_nudge",
                scope.run_id.clone(),
                json!({ "thread_id": scope.thread_id, "run_id": scope.run_id }),
            ))?;
            self.crew.chief_comms.set_pending_nudge(&scope.run_id);
            return Ok(Vec::new());
        }

        self.commit_chief_empty_notice(scope, "empty_turn")?;
        Ok(Vec::new())
    }

    fn commit_chief_empty_notice(&self, scope: &RunScope, reason: &str) -> Result<()> {
        let audit = chief_comms_audit(
            scope,
            "crew.chief_comms.empty_notice",
            scope.run_id.clone(),
            json!({ "thread_id": scope.thread_id, "run_id": scope.run_id, "reason": reason }),
        );
        let events = [ChiefEmptyNoticeEvent {
            run_id: scope.run_id.clone(),
            message: CHIEF_EMPTY_NOTICE_MESSAGE.into(),
        }
        .into_event()];
        self.store
            .append_run_events_with_audit(&scope.run_id, &audit, &events)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::error::CoreError;
    use crate::testing::TempDir;

    fn drop_tables(core: &Core, tables: &[&str]) {
        for table in tables {
            core.store
                .writer_for_test()
                .execute_batch(&format!("DROP TABLE {table}"))
                .unwrap();
        }
    }

    #[test]
    fn pending_chief_work_propagates_store_errors() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        drop_tables(&core, &["crew_goals"]);
        assert!(matches!(
            core.has_pending_goal_or_ci_work("thread"),
            Err(CoreError::Store(_))
        ));
    }

    #[test]
    fn pending_chief_work_surfaces_task_list_store_errors() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        drop_tables(&core, &["crew_tasks"]);
        assert!(matches!(
            core.has_pending_goal_or_ci_work("thread"),
            Err(CoreError::Store(_))
        ));
    }
}
