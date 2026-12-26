//! The worker owns device setup. Dropping the pending sender on Stop, Cancel or
//! replacement wakes the IPC immediately, even inside an OS permission prompt.
use super::*;

pub(super) const CANCELLED: &str = "Voice startup cancelled.";
pub(super) type Reply = Result<VoiceEngineKind, String>;
pub(super) type PendingSession = (
    String,
    Arc<AtomicBool>,
    Arc<AtomicBool>,
    std::sync::mpsc::Receiver<Reply>,
);

pub(super) fn resolve(
    requested_engine: VoiceEngineKind,
    locale: &str,
    resolver: &ModelDirResolver,
    resource_dir: Option<&Path>,
) -> Reply {
    let resolution = resolve_voice_engine(requested_engine, locale, resolver, resource_dir);
    if let Some(reason) = desktop_stream_error(resolution.engine) {
        return Err(reason.to_owned());
    }
    if !resolution.ready {
        return Err(resolution
            .error
            .unwrap_or_else(|| "No speech recognition engine is ready.".to_owned()));
    }
    Ok(resolution.engine)
}

// One monotonic watermark covers both command orderings without storing
// cancelled IDs. The active ID also scopes cancellation after readiness.
#[derive(Default)]
pub(super) struct RequestIds {
    latest: u64,
    active: Option<u64>,
}

impl RequestIds {
    pub(super) fn register(&mut self, id: Option<u64>) -> Result<(), String> {
        if let Some(id) = id {
            if id <= self.latest {
                return Err(CANCELLED.into());
            }
            self.latest = id;
        }
        self.active = id;
        Ok(())
    }
}

impl DesktopVoiceState {
    pub(super) fn cancel_request(
        &self,
        id: Option<u64>,
        arb: Option<&AudioArbiter>,
    ) -> Result<DesktopVoiceStopResult, String> {
        let mut guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
        if let Some(id) = id {
            guard.requests.latest = guard.requests.latest.max(id);
            if guard.requests.active != Some(id) {
                return Ok(DesktopVoiceStopResult::default());
            }
        }
        Ok(Self::cancel_locked(&mut guard, arb))
    }

    pub(super) fn await_startup(
        &self,
        id: &str,
        arb: Option<&AudioArbiter>,
        ready: std::sync::mpsc::Receiver<Reply>,
        timeout: Duration,
    ) -> Reply {
        use std::sync::mpsc::RecvTimeoutError;
        let reply = ready.recv_timeout(timeout);
        let mut guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
        if guard.session_id.as_deref() != Some(id) {
            return Err(CANCELLED.into());
        }
        match reply {
            Ok(Err(message)) => Err(message),
            Ok(Ok(engine)) if guard.listening => Ok(engine),
            Err(RecvTimeoutError::Timeout) if guard.cancel_flag.is_some() => {
                Self::cancel_locked(&mut guard, arb);
                let message =
                    "Voice startup timed out. Check microphone and speech recognition permissions.";
                guard.last_error = Some(message.into());
                Err(message.into())
            }
            _ => Err(CANCELLED.into()),
        }
    }

    pub(super) fn cancel_locked(
        guard: &mut VoiceRuntimeState,
        a: Option<&AudioArbiter>,
    ) -> DesktopVoiceStopResult {
        let was_listening = guard.startup.take().is_some() || guard.listening;
        let session_id = guard.session_id.clone();
        guard.finish_flag = None;
        if let Some(cancel) = guard.cancel_flag.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        if let Some(done) = guard.done_signal.take() {
            wake_done_signal(&done);
        }
        if let (Some(arb), Some(lease)) = (a, guard.audio_lease.take()) {
            arb.release_lease(&lease);
        }
        guard.listening = false;
        DesktopVoiceStopResult {
            stopped: was_listening,
            session_id,
            last_transcript: None,
            routed_prompt: None,
            utterance_seq: None,
        }
    }

    // Check both before opening the microphone and after device initialization:
    // either OS call can outlive this session.
    pub(super) fn startup_current(
        inner: &Mutex<VoiceRuntimeState>,
        id: &str,
        arb: Option<&AudioArbiter>,
        ready: Option<VoiceEngineKind>,
    ) -> bool {
        let Ok(mut guard) = inner.lock() else {
            return false;
        };
        if guard.session_id.as_deref() != Some(id)
            || guard.startup.is_none()
            || matches!((arb, guard.audio_lease.as_ref()), (Some(a), Some(lease)) if !a.is_current(lease))
        {
            return false;
        }
        if let Some(engine) = ready {
            let Some(sender) = guard.startup.take() else {
                return false;
            };
            if sender.try_send(Ok(engine)).is_err() {
                return false;
            }
            guard.listening = true;
        }
        true
    }
}
