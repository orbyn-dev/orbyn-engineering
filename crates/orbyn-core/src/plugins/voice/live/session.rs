//! One-use IDs are scoped to the live controller's lifetime. A clean service restart
//! ends its calls and clears the ledger. Never evict an entry during that lifetime:
//! a delayed start could otherwise revive a cancelled microphone.
use super::{LiveTalkerController, LiveTalkerStatus, VoiceConfig, build_talker_tools};
use std::collections::HashSet;
use std::sync::atomic::Ordering;

use crate::error::{CoreError, Result};

const CAPACITY: usize = 65_536;

pub(in crate::plugins::voice) fn valid(id: &str) -> bool {
    id.strip_prefix("voice-").is_some_and(|suffix| {
        suffix.len() == 32
            && suffix
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}

#[derive(Default)]
pub(super) struct CallIds(HashSet<String>);

impl CallIds {
    pub(super) fn claim(&mut self, id: &str) -> Result<()> {
        if self.0.len() >= CAPACITY {
            return Err(CoreError::Invalid(
                "Restart the voice service before starting another Chief call.".into(),
            ));
        }
        if !valid(id) || !self.0.insert(id.to_owned()) {
            return Err(CoreError::Invalid(
                "Invalid or reused Chief call ID.".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn cancel(&mut self, id: &str) {
        // At capacity all subsequent claims already fail closed.
        if self.0.len() < CAPACITY && valid(id) {
            self.0.insert(id.to_owned());
        }
    }
}

impl LiveTalkerController {
    pub(in crate::plugins::voice) fn finish_session(
        &self,
        session_id: &str,
    ) -> Option<super::CaptureHandles> {
        // A backend close can arrive after synchronous disable and redial. Check
        // ownership under the playback lock before touching shared speech.
        let _playback = self.hybrid_cancel.playback_guard();
        let (capture, sink, tts, provider) = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.session_id.as_deref() != Some(session_id) {
                return None;
            }
            state.active = false;
            state.progress = None;
            state.idle = None;
            state.transcripts = Default::default();
            state.session_id = None;
            state.screen_frames_enabled = false;
            state.backend = None;
            state.driver_task = None;
            let _ = self.events_tx.send(super::LiveTalkerEvent::Closed);
            self.muted.store(false, Ordering::Release);
            (
                state.capture.take(),
                state.output_sink.take(),
                state.tts.take(),
                state.provider,
            )
        };
        if provider == super::ContractLiveProvider::LocalHybrid
            && let Some(tts) = tts
            && (self.hybrid_cancel.cancel_active_turn() || tts.is_speaking())
        {
            let _ = tts.stop();
        }
        if let Some(sink) = sink {
            sink.stop();
        }
        capture
    }

    /// Returns a snapshot of live talker status (never contains API keys).
    pub fn status(
        &self,
        voice_cfg: &VoiceConfig,
        computer_use_enabled: bool,
        key_configured: bool,
    ) -> LiveTalkerStatus {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let provider = if guard.active {
            guard.provider
        } else {
            voice_cfg.live_provider
        };
        let tools = if guard.active {
            guard.tools.clone()
        } else {
            build_talker_tools(computer_use_enabled)
                .into_iter()
                .map(|tool| tool.name)
                .collect()
        };
        LiveTalkerStatus {
            active: guard.active,
            session_id: guard.session_id.clone(),
            provider,
            thread_id: guard.thread_id.clone(),
            locale: guard.locale.clone(),
            tools,
            screen_frames_enabled: guard.active && guard.screen_frames_enabled,
            key_configured,
            muted: guard.active && self.muted.load(Ordering::Acquire),
            last_announcement: guard.last_announcement.clone(),
            error: guard.last_error.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_and_stop_before_start_cannot_replace_a_live_call() {
        let mut ids = CallIds::default();
        let active = "voice-0123456789abcdef0123456789abcdef";
        let cancelled = "voice-0123456789abcdef0123456789abcde0";
        assert!(ids.claim("voice-short").is_err());
        ids.claim(active).unwrap();
        assert!(ids.claim(active).is_err());
        ids.cancel(cancelled);
        assert!(ids.claim(cancelled).is_err());
        ids.claim("voice-0123456789abcdef0123456789abcde1").unwrap();
        assert!(ids.claim(active).is_err());
    }
}
