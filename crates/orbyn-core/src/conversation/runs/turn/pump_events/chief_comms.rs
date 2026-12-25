//! `ToolOnly` Chief comms interception, scratchpad flush, and pre-close settlement hooks.

use orbyn_contracts::{AgUiEvent, ChiefCommsMode};

use super::PumpState;
use crate::agents::driver::EngineOutcome;
use crate::conversation::runs::RunManager;
use crate::crew::channel_runner::chief_comms::ScratchpadIntercept;
use crate::governance::approvals::RunScope;

impl PumpState {
    fn write_scratchpad(
        &mut self,
        runs: &RunManager,
        scope: &RunScope,
        events: Vec<AgUiEvent>,
    ) -> Option<EngineOutcome> {
        if events.is_empty() {
            return None;
        }
        runs.write_events(scope, self.shaper.flush())
            .or_else(|| runs.write_service_events(scope, events))
    }

    pub(in crate::conversation::runs::turn) fn flush_scratchpad(
        &mut self,
        runs: &RunManager,
        scope: &RunScope,
    ) -> Option<EngineOutcome> {
        let flushed = self.scratchpad.as_mut()?.flush_pending();
        self.write_scratchpad(runs, scope, flushed)
    }

    pub(super) fn intercept_chief_comms(
        &mut self,
        runs: &RunManager,
        scope: &RunScope,
        event: &AgUiEvent,
        own_turn: bool,
    ) -> Option<Option<EngineOutcome>> {
        let scratch = self.scratchpad.as_mut()?;
        if let AgUiEvent::ToolCallStart { tool_call_name, .. } = event {
            let flushed = scratch.on_tool_call_start(tool_call_name, own_turn);
            return self.write_scratchpad(runs, scope, flushed).map(Some);
        }
        match scratch.intercept(event, own_turn, tokio::time::Instant::now()) {
            ScratchpadIntercept::NotIntercepted => None,
            ScratchpadIntercept::Intercepted(flushed) => {
                Some(self.write_scratchpad(runs, scope, flushed))
            }
        }
    }

    pub(super) fn finish_chief_comms(
        &mut self,
        runs: &RunManager,
        scope: &RunScope,
        outcome: &EngineOutcome,
    ) {
        let last_post_tool = self.scratchpad.take().map_or_else(String::new, |s| {
            let (flushed, post_tool) = s.finish();
            if !flushed.is_empty() {
                let _ = runs.write_service_events(scope, flushed);
            }
            post_tool
        });
        if self.chief_comms_mode != ChiefCommsMode::ToolOnly
            || !matches!(outcome, EngineOutcome::Completed)
        {
            return;
        }
        let Some(core) = &self.crew else { return };
        match core.settle_chief_comms_run(scope, &last_post_tool, self.is_nudge_turn) {
            Ok(public_messages) => {
                for (message_id, text) in public_messages {
                    for ev in [
                        AgUiEvent::TextMessageStart {
                            message_id: message_id.clone(),
                            role: "assistant".into(),
                        },
                        AgUiEvent::TextMessageContent {
                            message_id: message_id.clone(),
                            delta: text,
                        },
                        AgUiEvent::TextMessageEnd { message_id },
                    ] {
                        if self.request.is_some() {
                            self.answer.observe(&ev);
                        }
                        self.link_collector.observe(&ev);
                    }
                }
            }
            Err(error) => {
                tracing::warn!(%error, run = %scope.run_id, "could not settle ToolOnly Chief comms");
            }
        }
    }
}
