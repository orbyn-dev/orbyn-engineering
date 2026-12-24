use orbyn_contracts::ThreadUsage;

use super::super::*;

/// True when `usage` carries a post-compaction context-window fill snapshot
/// rather than a cumulative turn-end billing summary.
pub(super) fn is_post_compaction_context_snapshot(usage: &ThreadUsage) -> bool {
    usage.raw.get("used").is_some() || usage.raw.pointer("/last/totalTokens").is_some()
}

pub(super) fn compaction_failure_message(outcome: &EngineOutcome) -> String {
    match outcome {
        EngineOutcome::Cancelled => "Compaction was cancelled.".to_owned(),
        EngineOutcome::Failed(message) => message.clone(),
        EngineOutcome::FailedWith(failure) => failure.message.clone(),
        EngineOutcome::SessionLost => "The engine lost this conversation.".to_owned(),
        EngineOutcome::Completed => String::new(),
    }
}

/// A leftover turn's event as itself, and whether it is the prompt's own: only the prompt's own counts as the engine answering.
pub(super) fn split_leftover(event: EngineEvent) -> (EngineEvent, bool) {
    match event {
        EngineEvent::Leftover(inner) => (*inner, false),
        event => (event, true),
    }
}

/// How a run reads when the engine ended an ordinary turn without saying or doing anything.
pub(in crate::conversation::runs) const NO_REPLY: &str =
    "No reply: the engine finished without answering. Send your message again.";

/// Whether an engine event is the engine answering: words, a tool, a command, a plan, a state change
/// or a question for the person. Thinking alone is not, nor is an echo of the person's own message.
pub(super) fn shows_work(
    event: &EngineEvent,
    user_messages: &mut std::collections::HashSet<String>,
) -> bool {
    match event {
        EngineEvent::Agui(AgUiEvent::TextMessageStart { message_id, role }) => {
            if role == "user" {
                user_messages.insert(message_id.clone());
            }
            false
        }
        EngineEvent::Agui(AgUiEvent::TextMessageContent { message_id, delta }) => {
            !user_messages.contains(message_id) && !delta.trim().is_empty()
        }
        EngineEvent::Agui(
            AgUiEvent::ToolCallStart { .. }
            | AgUiEvent::ActivitySnapshot { .. }
            | AgUiEvent::Raw { .. },
        ) => true,
        // The engine's own record of the prompt and of its thinking is not an answer.
        EngineEvent::Item(item) => !matches!(item.kind.as_str(), "userMessage" | "reasoning"),
        EngineEvent::Question(_) | EngineEvent::Permission(_) | EngineEvent::McpApp(_) => true,
        _ => false,
    }
}

pub(super) fn injects_crew_coordinator(kind: &RunKind) -> bool {
    matches!(kind, RunKind::Turn | RunKind::Goal(_))
}

impl RunManager {
    /// Resolves and persists `runs.chief_comms_mode` before warm-slot adoption, MCP registration,
    /// prompt assembly, and driver start. Session-loss retries (`retry == true`) reuse the
    /// committed mode directly without re-resolving settings or emitting a duplicate event.
    pub(super) fn snapshot_chief_comms_mode(
        &self,
        thread: &Thread,
        scope: &RunScope,
        kind: &RunKind,
        retry: bool,
    ) -> Result<orbyn_contracts::ChiefCommsMode> {
        use orbyn_contracts::{ChiefCommsDowngradeReason, ChiefCommsMode, ChiefCommsModeEvent};
        if retry {
            return Ok(self
                .store
                .run_chief_comms_mode(&scope.run_id)?
                .unwrap_or(ChiefCommsMode::Standard));
        }
        let crew_core = self.crew.get().and_then(std::sync::Weak::upgrade);
        let (requested, effective, downgrade_reason) = if injects_crew_coordinator(kind)
            && let Some(core) = crew_core.as_ref()
        {
            let r = core.resolve_chief_comms_mode(thread);
            (r.requested, r.effective, r.downgrade_reason)
        } else {
            (ChiefCommsMode::Standard, ChiefCommsMode::Standard, None)
        };
        let persisted = self
            .store
            .set_run_chief_comms_mode(&scope.run_id, effective)?;
        let explicit_person_override = crate::conversation::runs::check_person_thread(thread)
            .is_ok()
            && !crew_core
                .as_ref()
                .is_some_and(|c| c.is_crew_worker_thread(&thread.id))
            && self
                .store
                .crew_thread_chief_comms_mode(&thread.id)
                .ok()
                .flatten()
                == Some(ChiefCommsMode::ToolOnly);
        if requested == ChiefCommsMode::ToolOnly
            && (downgrade_reason != Some(ChiefCommsDowngradeReason::NotTeamChiefThread)
                || explicit_person_override)
        {
            let event = ChiefCommsModeEvent {
                run_id: scope.run_id.clone(),
                mode: persisted,
                requested_mode: requested,
                downgrade_reason,
            }
            .into_event();
            match self.write_service_events(scope, vec![event]) {
                None => {}
                Some(EngineOutcome::Cancelled) => return Err(CoreError::RunClosed),
                Some(EngineOutcome::Failed(msg)) => return Err(CoreError::Invalid(msg)),
                Some(_) => {}
            }
        }
        Ok(persisted)
    }

    pub(in crate::conversation::runs) fn take_pending_chief_nudge(&self, run_id: &str) -> bool {
        self.crew
            .get()
            .and_then(std::sync::Weak::upgrade)
            .is_some_and(|core| core.take_pending_chief_nudge(run_id))
    }

    pub(in crate::conversation::runs) fn maybe_enqueue_chief_nudge(
        self: &Arc<Self>,
        thread_id: &str,
        completed: bool,
        pending_nudge: bool,
    ) {
        if completed
            && pending_nudge
            && self.store.list_queue(thread_id).is_ok_and(|q| q.is_empty())
            && let Err(error) = self.enqueue_crew_note(
                thread_id,
                crate::crew::channel_runner::chief_comms::CHIEF_EMPTY_NUDGE_PROMPT,
                &[],
            )
        {
            tracing::warn!(%error, thread = %thread_id, "could not enqueue Chief empty-turn nudge");
        }
    }

    /// Resolves Crew coordinator and solo `<computer_use>` turn contexts together.
    pub(super) async fn turn_role_contexts(
        &self,
        crew: Option<&crate::Core>,
        thread: &Thread,
        (kind, prompt, selection, chief_comms_mode): (
            &RunKind,
            &str,
            &[String],
            orbyn_contracts::ChiefCommsMode,
        ),
    ) -> (Option<String>, Option<String>) {
        let crew_context = if injects_crew_coordinator(kind) {
            crate::Core::crew_ctx(crew, thread, prompt, selection, chief_comms_mode).await
        } else {
            None
        };
        let computer_use =
            self.turn_computer_use_context(crew, thread, kind, crew_context.as_deref());
        (crew_context, computer_use)
    }

    /// Returns `<computer_use>` guidance for Solo / ordinary turns when Computer Use is
    /// enabled and not already injected by `chief_of_staff_context`, omitting it on
    /// delegated Crew worker / subagent threads and bare compaction runs.
    pub(super) fn turn_computer_use_context(
        &self,
        crew: Option<&crate::Core>,
        thread: &Thread,
        kind: &RunKind,
        crew_context: Option<&str>,
    ) -> Option<String> {
        if !injects_crew_coordinator(kind)
            || crew.is_some_and(|c| c.is_crew_worker_thread(&thread.id))
            || self
                .store
                .crew_task_for_worker(&thread.id)
                .ok()
                .flatten()
                .is_some()
            || thread.lifecycle.as_ref().is_some_and(|l| {
                matches!(
                    l.relation.as_deref(),
                    Some("subagent") | Some("crew_worker")
                )
            })
            || crew_context.is_some_and(|ctx| ctx.contains("<computer_use>"))
        {
            return None;
        }
        self.store
            .computer_use_config()
            .ok()
            .and_then(|cfg| crate::plugins::computer_use_prompt_block_for(&cfg, false))
    }
}

#[cfg(test)]
mod reply_tests {
    use super::super::trackers::tail_chars_safely;
    use super::*;
    use crate::agents::driver::ItemRecord;

    fn item(kind: &str) -> EngineEvent {
        EngineEvent::Item(ItemRecord {
            id: "i".into(),
            kind: kind.into(),
            raw: serde_json::Value::Null,
            exit_code: None,
        })
    }

    fn agui(event: AgUiEvent) -> EngineEvent {
        EngineEvent::Agui(event)
    }

    #[test]
    fn a_leftover_turns_words_are_shown_but_are_not_the_engine_answering() {
        let said = || {
            agui(AgUiEvent::TextMessageContent {
                message_id: "a".into(),
                delta: "the old agent finished".into(),
            })
        };
        let (shown, own) = split_leftover(EngineEvent::Leftover(Box::new(said())));
        assert!(!own, "a leftover turn is not the prompt's");
        assert!(
            matches!(shown, EngineEvent::Agui(_)),
            "it is still shown as itself"
        );
        let (_, own) = split_leftover(said());
        assert!(own, "an ordinary event is the prompt's");
    }

    #[test]
    fn only_the_engines_own_words_and_work_are_a_reply() {
        let mut users = std::collections::HashSet::new();
        let mut shows = |event: EngineEvent| shows_work(&event, &mut users);
        assert!(!shows(item("reasoning")));
        assert!(!shows(item("userMessage")));
        assert!(shows(item("commandExecution")));
        // An echo of the person's own message is not an answer.
        assert!(!shows(agui(AgUiEvent::TextMessageStart {
            message_id: "u".into(),
            role: "user".into(),
        })));
        assert!(!shows(agui(AgUiEvent::TextMessageContent {
            message_id: "u".into(),
            delta: "hello".into(),
        })));
        assert!(!shows(agui(AgUiEvent::TextMessageContent {
            message_id: "a".into(),
            delta: "  ".into(),
        })));
        assert!(shows(agui(AgUiEvent::TextMessageContent {
            message_id: "a".into(),
            delta: "hi".into(),
        })));
        // An AG-UI agent may answer only through frames outside the subset.
        assert!(shows(agui(AgUiEvent::Raw {
            event: serde_json::json!({ "type": "MESSAGES_SNAPSHOT" }),
            source: None,
        })));
    }

    #[test]
    fn goal_turns_inject_chief_of_staff_coordinator_context() {
        assert!(injects_crew_coordinator(&RunKind::Turn));
        assert!(injects_crew_coordinator(&RunKind::Goal(GoalAction::Set(
            "resolve issues".into()
        ))));
        assert!(injects_crew_coordinator(&RunKind::Goal(GoalAction::Clear)));
        assert!(!injects_crew_coordinator(&RunKind::Compact));
    }

    #[test]
    fn tail_chars_safely_keeps_hidden_marker_intact_when_cut_lands_in_prefix() {
        let text = "prefix [hidden: api key] suffix";
        // Cut lands inside "[hidden: " (right after "[hid").
        assert_eq!(tail_chars_safely(text, 20), "[hidden: api key] suffix");
        // Cut lands inside the label ("api key").
        assert_eq!(tail_chars_safely(text, 12), "[hidden: api key] suffix");
        // Cut lands after the closing ']'.
        assert_eq!(tail_chars_safely(text, 6), "suffix");
    }
}
