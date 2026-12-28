use super::super::{
    Ordering, VoiceRuntimeState, VoiceService, VoiceStopRequest, VoiceStopResponse,
};

impl VoiceRuntimeState {
    // Check ownership and signal the worker under the same lock as prepare_session.
    fn request_stop(&mut self, req: VoiceStopRequest) -> VoiceStopResponse {
        if req.session_id.is_some() && req.session_id != self.session_id {
            return VoiceStopResponse::default();
        }

        let response = VoiceStopResponse {
            stopped: self.listening || self.session_id.is_some(),
            session_id: self.session_id.clone(),
            last_transcript: self.last_transcript.clone(),
            routed_turn_id: self.last_routed_turn_id.clone(),
        };
        self.listening = false;
        if req.cancel {
            self.finish_flag = None;
            if let Some(flag) = self.cancel_flag.take() {
                flag.store(true, Ordering::SeqCst);
            }
            self.session_id = None;
            self.result_session_id = None;
            if let Some(notify) = self.done_notify.take() {
                notify.notify_waiters();
            }
        } else if let Some(flag) = self.finish_flag.take() {
            flag.store(true, Ordering::SeqCst);
        }
        response
    }
}

impl VoiceService {
    /// Requests graceful finalization of the active session (flushes ASR and emits Final).
    pub fn stop(&self) -> VoiceStopResponse {
        self.stop_with_options(VoiceStopRequest::default())
    }

    /// Immediately cancels the active session without emitting a final transcript.
    pub fn cancel(&self) -> VoiceStopResponse {
        self.stop_with_options(VoiceStopRequest {
            cancel: true,
            ..Default::default()
        })
    }

    /// Signals the matching session without waiting for the worker.
    pub fn stop_with_options(&self, req: VoiceStopRequest) -> VoiceStopResponse {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .request_stop(req)
    }

    /// Waits up to 3.5 seconds for a graceful stop to flush its final transcript.
    pub async fn stop_with_options_async(&self, req: VoiceStopRequest) -> VoiceStopResponse {
        let (mut response, finished) = {
            let mut state = self
                .inner
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let response = state.request_stop(req);
            if !response.stopped {
                return response;
            }
            // Cancellation has already removed the notification. For a graceful stop,
            // register before unlocking so a fast final cannot wake us too early.
            let Some(notify) = state.done_notify.clone() else {
                return response;
            };
            (response, notify.notified_owned())
        };
        let _ = tokio::time::timeout(std::time::Duration::from_millis(3500), finished).await;
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // The replacement may itself have finished while this request was waiting.
        if state.result_session_id != response.session_id {
            return VoiceStopResponse::default();
        }
        response.last_transcript.clone_from(&state.last_transcript);
        response
            .routed_turn_id
            .clone_from(&state.last_routed_turn_id);
        response
    }
}
