//! The call follows one admitted instruction. Ending playback never cancels its run.
use std::sync::Arc;

use orbyn_contracts::VoiceRoutingMode;
use orbyn_voice::live::{ChiefHandoffReceipt, LiveTalkerEvent};
use tokio::sync::broadcast;
use tokio_util::sync::{CancellationToken, DropGuard};

use super::{Core, LiveTalkerController};
use crate::plugins::voice::fast_talker::{controls, resolve_chief_chat_client};

type Account = (String, u64);

pub(super) struct Tracked {
    generation: u64,
    receipt: ChiefHandoffReceipt,
    account: Account,
    _stop: DropGuard,
}

fn permitted(core: &Core, receipt: &ChiefHandoffReceipt, account: &Account) -> bool {
    core.voice_config()
        .is_ok_and(|cfg| cfg.enabled && cfg.effective_routing_mode() == VoiceRoutingMode::ChiefChat)
        && resolve_chief_chat_client(core, &receipt.thread_id).is_some_and(|(tools, client)| {
            !tools.is_empty() && client.account().as_ref() == Some(account)
        })
}

impl LiveTalkerController {
    pub(in crate::plugins::voice) fn clear_handoff(&self, session: &str) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.session_id.as_deref() == Some(session) {
            state.progress = None;
        }
    }

    fn track(
        &self,
        receipt: ChiefHandoffReceipt,
        account: Account,
        generation: u64,
    ) -> Option<CancellationToken> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.active
            || !state.chief_chat
            || state
                .progress
                .as_ref()
                .is_some_and(|current| current.generation >= generation)
            || state.session_id.as_ref() != Some(&receipt.session_id)
            || state.thread_id.as_ref() != Some(&receipt.thread_id)
        {
            return None;
        }
        let stop = CancellationToken::new();
        state.progress = Some(Tracked {
            generation,
            receipt: receipt.clone(),
            account,
            _stop: stop.clone().drop_guard(),
        });
        let _ = self.events_tx.send(LiveTalkerEvent::ChiefHandoff(receipt));
        Some(stop)
    }

    // Publish under the same lock as subscribe/snapshot. A superseded watcher
    // can never overwrite the latest handoff, including during shutdown.
    fn publish(&self, receipt: &ChiefHandoffReceipt, stop: &CancellationToken) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(current) = state.progress.as_mut()
            && !stop.is_cancelled()
            && current.receipt.request_id == receipt.request_id
            && current.receipt.session_id == receipt.session_id
            && current.receipt != *receipt
        {
            current.receipt = receipt.clone();
            let _ = self
                .events_tx
                .send(LiveTalkerEvent::ChiefHandoff(receipt.clone()));
        }
    }

    pub(in crate::plugins::voice) fn follow_handoff(
        &self,
        core: &Arc<Core>,
        mut receipt: ChiefHandoffReceipt,
        account: Account,
        generation: u64,
    ) -> bool {
        let mut wake = core.subscribe_thread_events(&receipt.thread_id);
        controls::refresh(core, &mut receipt);
        if !permitted(core, &receipt, &account) {
            return false;
        }
        let Some(stop) = self.track(receipt.clone(), account.clone(), generation) else {
            return false;
        };
        let weak = Arc::downgrade(core);
        tokio::spawn(async move {
            while !matches!(
                receipt.state.as_str(),
                "completed" | "failed" | "cancelled" | "interrupted" | "unavailable"
            ) {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => return,
                    result = wake.changed() => if result.is_err() { return; },
                }
                {
                    let Some(core) = weak.upgrade() else { return };
                    if stop.is_cancelled() {
                        return;
                    }
                    let previous = (receipt.run_id.clone(), receipt.state.clone());
                    controls::refresh(&core, &mut receipt);
                    if (receipt.run_id.as_ref(), &receipt.state)
                        != (previous.0.as_ref(), &previous.1)
                    {
                        let live = &core.voice.inner.live;
                        if !permitted(&core, &receipt, &account) {
                            let mut state = live
                                .state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if !stop.is_cancelled() {
                                state.progress = None;
                            }
                            return;
                        }
                        live.publish(&receipt, &stop);
                    }
                }
            }
        });
        true
    }
}

impl Core {
    /// Subscribe and recover the latest receipt only for the active, authorized call.
    pub fn subscribe_live_with_handoff(
        &self,
    ) -> (
        broadcast::Receiver<LiveTalkerEvent>,
        Option<LiveTalkerEvent>,
    ) {
        let live = &self.voice.inner.live;
        let (rx, latest) = {
            let state = live
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (
                live.subscribe(),
                state
                    .progress
                    .as_ref()
                    .map(|p| (p.receipt.clone(), p.account.clone())),
            )
        };
        let handoff = latest.and_then(|(receipt, account)| {
            if !permitted(self, &receipt, &account) {
                return None;
            }
            let current = live.active_session_snapshot()?;
            (current.session_id == receipt.session_id
                && current.thread_id.as_ref() == Some(&receipt.thread_id))
            .then_some(LiveTalkerEvent::ChiefHandoff(receipt))
        });
        (rx, handoff)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::broadcast::error::TryRecvError;

    #[test]
    fn only_the_latest_live_receipt_can_report_transitions() {
        let live = LiveTalkerController::new();
        let mut rx = live.subscribe();
        let mut receipt = ChiefHandoffReceipt {
            session_id: "session".into(),
            thread_id: "chat".into(),
            request_id: "first".into(),
            queued_message_id: "q1".into(),
            prompt: "Check login".into(),
            run_id: None,
            state: "queued".into(),
        };
        let track = |r, generation| live.track(r, ("account".into(), 1), generation);
        assert!(track(receipt.clone(), 1).is_none());
        {
            let mut state = live.state.lock().unwrap();
            state.active = true;
            state.chief_chat = true;
            state.session_id = Some("session".into());
            state.thread_id = Some("chat".into());
        }
        let first = track(receipt.clone(), 1).unwrap();
        assert!(matches!(
            rx.try_recv(),
            Ok(LiveTalkerEvent::ChiefHandoff(_))
        ));
        let mut other = receipt.clone();
        other.thread_id = "unrelated".into();
        assert!(track(other, 2).is_none());
        let delayed = receipt.clone();
        receipt.request_id = "second".into();
        receipt.queued_message_id = "q2".into();
        let second = track(receipt.clone(), 2).unwrap();
        assert!(track(delayed, 1).is_none());
        assert!(track(receipt.clone(), 2).is_none());
        assert!(!second.is_cancelled());
        assert!(first.is_cancelled());
        assert!(matches!(
            rx.try_recv(),
            Ok(LiveTalkerEvent::ChiefHandoff(_))
        ));
        receipt.run_id = Some("r2".into());
        for state in ["running", "awaiting_approval", "completed"] {
            receipt.state = state.into();
            live.publish(&receipt, &first);
            assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
            live.publish(&receipt, &second);
            live.publish(&receipt, &second);
            assert!(matches!(rx.try_recv(), Ok(LiveTalkerEvent::ChiefHandoff(r)) if r == receipt));
            assert!(matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        }
        let _ = live.finish_session("session");
        assert!(second.is_cancelled());
        assert!(live.state.lock().unwrap().progress.is_none());
    }
}
