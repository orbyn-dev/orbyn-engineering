use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::broadcast;

use crate::asr::{AsrStream, VoiceEngine};
use crate::audio::AudioSource;
use crate::error::{VoiceError, VoiceResult};
use crate::types::{FinalTranscript, VoiceConfig, VoiceEvent, VoiceSessionState};
use crate::vad::VadDetector;

const EVENT_CHANNEL_CAPACITY: usize = 128;

/// Result of processing one audio chunk in [`VoiceSession::step_chunk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    /// Chunk processed; session remains in `Listening`.
    Continue,
    /// VAD detected speech-end after speech had started; ready to finalize.
    SpeechEnded,
    /// Underlying [`AudioSource`] reached EOF; ready to finalize.
    StreamEnded,
    /// Session was cancelled before or during the chunk.
    Cancelled,
}

/// Explicit state-machine driver for a single streaming voice utterance.
///
/// Enforces valid transitions (`Idle -> Listening -> Processing -> Idle`, with
/// any failure transitioning to `Error` until [`Self::reset`] is called), feeds
/// ~160 ms chunks into VAD and ASR, and broadcasts structured [`VoiceEvent`]s.
pub struct VoiceSession {
    session_id: String,
    config: VoiceConfig,
    state: VoiceSessionState,
    events_tx: broadcast::Sender<VoiceEvent>,
    cancelled: Arc<AtomicBool>,
    finish_requested: Arc<AtomicBool>,
    stream: Option<Box<dyn AsrStream>>,
    speech_seen: bool,
}

impl VoiceSession {
    /// Creates a new voice session in [`VoiceSessionState::Idle`].
    pub fn new(session_id: impl Into<String>, config: VoiceConfig) -> Self {
        let (events_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self {
            session_id: session_id.into(),
            config,
            state: VoiceSessionState::Idle,
            events_tx,
            cancelled: Arc::new(AtomicBool::new(false)),
            finish_requested: Arc::new(AtomicBool::new(false)),
            stream: None,
            speech_seen: false,
        }
    }

    /// Returns the unique session identifier.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Returns the current session lifecycle state.
    pub fn state(&self) -> VoiceSessionState {
        self.state
    }

    /// Subscribes to [`VoiceEvent`] updates emitted by this session.
    pub fn subscribe(&self) -> broadcast::Receiver<VoiceEvent> {
        self.events_tx.subscribe()
    }

    /// Returns a cloneable cancellation handle usable from another task/thread.
    pub fn cancel_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancelled)
    }

    /// Returns a cloneable graceful-finish handle usable from another task/thread.
    pub fn finish_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.finish_requested)
    }

    /// Requests graceful finalization of the active session (flushes ASR and emits `Final`).
    pub fn request_finish(&self) {
        self.finish_requested.store(true, Ordering::SeqCst);
    }

    /// Requests cancellation of the active session.
    pub fn cancel(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(mut stream) = self.stream.take() {
            stream.cancel();
        }
    }

    /// Resets the session back to [`VoiceSessionState::Idle`], clearing errors and cancellation.
    pub fn reset(&mut self) {
        self.cancelled.store(false, Ordering::SeqCst);
        self.finish_requested.store(false, Ordering::SeqCst);
        if let Some(mut stream) = self.stream.take() {
            stream.cancel();
        }
        self.speech_seen = false;
        if self.state != VoiceSessionState::Idle {
            self.set_state(VoiceSessionState::Idle);
        }
    }

    /// Transitions `Idle -> Listening` and opens a streaming ASR session.
    pub fn start(&mut self, engine: &dyn VoiceEngine) -> VoiceResult<()> {
        if self.state != VoiceSessionState::Idle {
            return Err(VoiceError::InvalidState {
                expected: "Idle",
                actual: self.state,
            });
        }

        self.speech_seen = false;

        match engine.start_stream(&self.session_id, &self.config.locale) {
            Ok(stream) => {
                self.stream = Some(stream);
                self.set_state(VoiceSessionState::Listening);
                Ok(())
            }
            Err(err) => {
                self.fail(err.to_string());
                Err(err)
            }
        }
    }

    /// Reads and processes one ~160 ms audio chunk while in `Listening`.
    pub fn step_chunk(
        &mut self,
        audio: &mut dyn AudioSource,
        vad: &mut dyn VadDetector,
    ) -> VoiceResult<StepOutcome> {
        if self.state != VoiceSessionState::Listening {
            return Err(VoiceError::InvalidState {
                expected: "Listening",
                actual: self.state,
            });
        }

        if self.cancelled.load(Ordering::SeqCst) {
            audio.stop();
            if let Some(mut stream) = self.stream.take() {
                stream.cancel();
            }
            self.set_state(VoiceSessionState::Idle);
            return Ok(StepOutcome::Cancelled);
        }

        if self.finish_requested.load(Ordering::SeqCst) {
            return Ok(StepOutcome::StreamEnded);
        }

        let chunk_samples = self.config.chunk_samples();
        let frame = match audio.read_chunk(chunk_samples) {
            Ok(Some(frame)) => frame,
            Ok(None) => return Ok(StepOutcome::StreamEnded),
            Err(err) => {
                audio.stop();
                self.fail(err.to_string());
                return Err(err);
            }
        };

        let decision = vad.process_frame(&frame.samples, frame.timestamp_ms);
        self.emit(VoiceEvent::Vad {
            state: decision.state,
            energy_rms: decision.energy_rms,
            timestamp_ms: frame.timestamp_ms,
        });

        if decision.speech_started {
            self.speech_seen = true;
        }

        let push_result = {
            let stream = self.stream.as_mut().ok_or(VoiceError::InvalidState {
                expected: "Listening (active ASR stream)",
                actual: self.state,
            })?;
            stream.push_audio(&frame.samples, frame.timestamp_ms)
        };

        match push_result {
            Ok(Some(partial)) => {
                self.emit(VoiceEvent::Partial(partial));
            }
            Ok(None) => {}
            Err(err) => {
                audio.stop();
                self.fail(err.to_string());
                return Err(err);
            }
        }

        if !self.config.manual_stop && decision.speech_ended && self.speech_seen {
            Ok(StepOutcome::SpeechEnded)
        } else {
            Ok(StepOutcome::Continue)
        }
    }

    /// Stops audio capture, transitions `Listening -> Processing -> Idle`, and finalizes ASR.
    pub fn stop(&mut self, audio: &mut dyn AudioSource) -> VoiceResult<Option<FinalTranscript>> {
        if self.state != VoiceSessionState::Listening {
            return Err(VoiceError::InvalidState {
                expected: "Listening",
                actual: self.state,
            });
        }

        audio.stop();
        self.set_state(VoiceSessionState::Processing);

        let mut stream = match self.stream.take() {
            Some(stream) => stream,
            None => {
                self.set_state(VoiceSessionState::Idle);
                return Ok(None);
            }
        };

        match stream.finish() {
            Ok(final_transcript) => {
                self.emit(VoiceEvent::Final(final_transcript.clone()));
                self.set_state(VoiceSessionState::Idle);
                Ok(Some(final_transcript))
            }
            Err(err) => {
                self.fail(err.to_string());
                Err(err)
            }
        }
    }

    /// Flushes the current utterance (`stream.finish()` -> `VoiceEvent::Final`), resets VAD,
    /// and opens a fresh ASR stream on the same open audio capture without stopping audio.
    ///
    /// Used in continuous hands-free mode after [`StepOutcome::SpeechEnded`].
    pub fn finish_utterance_and_continue(
        &mut self,
        engine: &dyn VoiceEngine,
        vad: &mut dyn VadDetector,
    ) -> VoiceResult<Option<FinalTranscript>> {
        if self.state != VoiceSessionState::Listening {
            return Err(VoiceError::InvalidState {
                expected: "Listening",
                actual: self.state,
            });
        }

        self.set_state(VoiceSessionState::Processing);
        vad.reset();
        self.speech_seen = false;

        let finalized = match self.stream.take() {
            Some(mut stream) => match stream.finish() {
                Ok(final_transcript) => {
                    if !final_transcript.text.trim().is_empty() {
                        self.emit(VoiceEvent::Final(final_transcript.clone()));
                        Some(final_transcript)
                    } else {
                        None
                    }
                }
                Err(err) => {
                    self.fail(err.to_string());
                    return Err(err);
                }
            },
            None => None,
        };

        if self.cancelled.load(Ordering::SeqCst) || self.finish_requested.load(Ordering::SeqCst) {
            self.set_state(VoiceSessionState::Idle);
            return Ok(finalized);
        }

        match engine.start_stream(&self.session_id, &self.config.locale) {
            Ok(next_stream) => {
                self.stream = Some(next_stream);
                self.set_state(VoiceSessionState::Listening);
                Ok(finalized)
            }
            Err(err) => {
                self.fail(err.to_string());
                Err(err)
            }
        }
    }

    /// Synchronously drives a full utterance (or continuous loop when `config.continuous` is true).
    ///
    /// Returns `Ok(None)` if cancelled before finalization.
    pub fn run_to_completion(
        &mut self,
        engine: &dyn VoiceEngine,
        audio: &mut dyn AudioSource,
        vad: &mut dyn VadDetector,
    ) -> VoiceResult<Option<FinalTranscript>> {
        self.start(engine)?;
        let mut last_final: Option<FinalTranscript> = None;

        loop {
            match self.step_chunk(audio, vad)? {
                StepOutcome::Continue => continue,
                StepOutcome::Cancelled => return Ok(None),
                StepOutcome::SpeechEnded if self.config.continuous => {
                    if let Some(finalized) = self.finish_utterance_and_continue(engine, vad)? {
                        last_final = Some(finalized);
                    }
                    if self.state != VoiceSessionState::Listening {
                        audio.stop();
                        return Ok(last_final);
                    }
                }
                StepOutcome::SpeechEnded | StepOutcome::StreamEnded => {
                    let finalized = self.stop(audio)?;
                    let non_empty = finalized
                        .as_ref()
                        .is_some_and(|t| !t.text.trim().is_empty());
                    return Ok(if non_empty {
                        finalized
                    } else {
                        last_final.or(finalized)
                    });
                }
            }
        }
    }

    fn set_state(&mut self, next: VoiceSessionState) {
        // The driver publishes the handles before its blocking worker starts.
        // Retire requests here so start cannot erase a pending cancel or finish.
        if next == VoiceSessionState::Idle {
            self.cancelled.store(false, Ordering::SeqCst);
            self.finish_requested.store(false, Ordering::SeqCst);
        }
        self.state = next;
        self.emit(VoiceEvent::StateChanged { state: next });
    }

    fn fail(&mut self, message: String) {
        if let Some(mut stream) = self.stream.take() {
            stream.cancel();
        }
        self.emit(VoiceEvent::Error { message });
        self.set_state(VoiceSessionState::Error);
    }

    fn emit(&self, event: VoiceEvent) {
        let _ = self.events_tx.send(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::FakeAsrBackend;
    use crate::audio::FakeAudioSource;
    use crate::vad::EnergyVad;

    #[test]
    fn session_runs_full_utterance_and_emits_ordered_events() {
        let config = VoiceConfig {
            silence_hangover_ms: 320,
            vad_threshold: 0.05,
            ..VoiceConfig::default()
        };
        let mut session = VoiceSession::new("sess-test-1", config.clone());
        let mut rx = session.subscribe();

        let engine = FakeAsrBackend::with_transcript("hello world from orbyn");
        let mut audio = FakeAudioSource::speech_with_silence(160, 480, 640);
        let mut vad = EnergyVad::from_config(&config);

        let final_tx = session
            .run_to_completion(&engine, &mut audio, &mut vad)
            .expect("run_to_completion")
            .expect("final transcript");

        assert_eq!(session.state(), VoiceSessionState::Idle);
        assert_eq!(final_tx.text, "hello world from orbyn");

        let mut states = Vec::new();
        let mut saw_partial = false;
        let mut saw_final = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                VoiceEvent::StateChanged { state } => states.push(state),
                VoiceEvent::Partial(_) => saw_partial = true,
                VoiceEvent::Final(_) => saw_final = true,
                _ => {}
            }
        }

        assert_eq!(
            states,
            vec![
                VoiceSessionState::Listening,
                VoiceSessionState::Processing,
                VoiceSessionState::Idle,
            ]
        );
        assert!(saw_partial);
        assert!(saw_final);
    }

    #[test]
    fn session_rejects_invalid_state_transitions_and_supports_cancel() {
        let config = VoiceConfig::default();
        let mut session = VoiceSession::new("sess-test-2", config.clone());
        let engine = FakeAsrBackend::with_transcript("cancelled");
        let mut audio = FakeAudioSource::speech_with_silence(0, 480, 320);
        let mut vad = EnergyVad::from_config(&config);

        // Cannot stop while Idle.
        let err = session.stop(&mut audio).expect_err("stop while idle");
        assert!(matches!(err, VoiceError::InvalidState { .. }));

        session.start(&engine).expect("start");
        assert_eq!(session.state(), VoiceSessionState::Listening);

        // Cannot start twice while Listening.
        let err = session.start(&engine).expect_err("double start");
        assert!(matches!(err, VoiceError::InvalidState { .. }));

        session.cancel_handle().store(true, Ordering::SeqCst);
        let outcome = session
            .step_chunk(&mut audio, &mut vad)
            .expect("cancelled step");
        assert_eq!(outcome, StepOutcome::Cancelled);
        assert_eq!(session.state(), VoiceSessionState::Idle);
    }

    #[test]
    fn requests_before_worker_start_survive_until_the_first_step() {
        let config = VoiceConfig::default();
        let mut session = VoiceSession::new("queued", config.clone());
        let engine = FakeAsrBackend::with_transcript("must not be sent on cancel");
        let mut vad = EnergyVad::from_config(&config);
        let mut audio = FakeAudioSource::speech_with_silence(0, 640, 640);
        session.cancel_handle().store(true, Ordering::SeqCst);
        let result = session.run_to_completion(&engine, &mut audio, &mut vad);
        assert!(result.unwrap().is_none());
        assert!(audio.is_stopped());
        assert_eq!(session.state(), VoiceSessionState::Idle);

        let mut audio = FakeAudioSource::speech_with_silence(0, 640, 640);
        session.finish_handle().store(true, Ordering::SeqCst);
        session.start(&engine).unwrap();
        let first = session.step_chunk(&mut audio, &mut vad).unwrap();
        assert_eq!(first, StepOutcome::StreamEnded);
        session.stop(&mut audio).unwrap();
        assert!(audio.is_stopped());

        let mut audio = FakeAudioSource::speech_with_silence(0, 640, 640);
        session.start(&engine).unwrap();
        assert_eq!(
            session.step_chunk(&mut audio, &mut vad).unwrap(),
            StepOutcome::Continue
        );
        session.stop(&mut audio).unwrap();
    }

    #[test]
    fn session_graceful_finish_flushes_final_transcript() {
        let config = VoiceConfig::default();
        let mut session = VoiceSession::new("sess-test-3", config.clone());
        let mut rx = session.subscribe();
        let engine = FakeAsrBackend::with_transcript("hello from finish");
        let mut audio = FakeAudioSource::speech_with_silence(0, 640, 640);
        let mut vad = EnergyVad::from_config(&config);

        session.start(&engine).expect("start");
        let first = session.step_chunk(&mut audio, &mut vad).expect("chunk 1");
        assert_eq!(first, StepOutcome::Continue);

        session.request_finish();
        let next = session
            .step_chunk(&mut audio, &mut vad)
            .expect("finish step");
        assert_eq!(next, StepOutcome::StreamEnded);

        let final_tx = session
            .stop(&mut audio)
            .expect("stop")
            .expect("final transcript");
        assert_eq!(final_tx.text, "hello from finish");
        assert_eq!(session.state(), VoiceSessionState::Idle);

        let mut saw_final = false;
        while let Ok(ev) = rx.try_recv() {
            if let VoiceEvent::Final(tx) = ev {
                assert_eq!(tx.text, "hello from finish");
                saw_final = true;
            }
        }
        assert!(saw_final);
    }

    #[test]
    fn continuous_session_emits_multiple_finals_on_same_audio_source() {
        let config = VoiceConfig {
            continuous: true,
            silence_hangover_ms: 320,
            vad_threshold: 0.05,
            ..VoiceConfig::default()
        };
        let mut session = VoiceSession::new("sess-cont-1", config.clone());
        let mut rx = session.subscribe();
        let engine = FakeAsrBackend::with_transcript("utterance text");

        // Build two back-to-back utterances separated by trailing silence on one open audio stream.
        let mut pcm = Vec::new();
        pcm.extend(FakeAudioSource::silence_ms(160));
        pcm.extend(FakeAudioSource::sine_wave_ms(440.0, 0.25, 320));
        pcm.extend(FakeAudioSource::silence_ms(480));
        pcm.extend(FakeAudioSource::sine_wave_ms(440.0, 0.25, 320));
        pcm.extend(FakeAudioSource::silence_ms(480));

        let mut audio = FakeAudioSource::from_16k_samples(pcm);
        let mut vad = EnergyVad::from_config(&config);

        let last = session
            .run_to_completion(&engine, &mut audio, &mut vad)
            .expect("continuous run")
            .expect("final transcript");
        assert_eq!(last.text, "utterance text");
        assert_eq!(session.state(), VoiceSessionState::Idle);

        let mut final_count = 0usize;
        let mut listening_count = 0usize;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                VoiceEvent::Final(tx) if !tx.text.is_empty() => final_count += 1,
                VoiceEvent::StateChanged {
                    state: VoiceSessionState::Listening,
                } => listening_count += 1,
                _ => {}
            }
        }
        // At least 2 Final utterances emitted on the single audio source, with Listening re-entered.
        assert!(final_count >= 2, "expected >= 2 finals, got {final_count}");
        assert!(
            listening_count >= 3,
            "expected Listening entered initially + after each utterance, got {listening_count}"
        );
    }

    #[test]
    fn manual_stop_never_triggers_speech_ended_across_extended_silence() {
        let cfg = VoiceConfig {
            manual_stop: true,
            silence_hangover_ms: 320,
            vad_threshold: 0.05,
            ..VoiceConfig::default()
        };
        let mut session = VoiceSession::new("sess-manual", cfg.clone());
        let mut rx = session.subscribe();
        let engine = FakeAsrBackend::with_transcript("first pause second");
        let mut audio = FakeAudioSource::speech_with_silence(0, 320, 5_600);
        let mut vad = EnergyVad::from_config(&cfg);
        session.start(&engine).unwrap();
        let mut chunks = 0usize;
        while let StepOutcome::Continue = session.step_chunk(&mut audio, &mut vad).unwrap() {
            chunks += 1;
        }
        assert!(
            chunks >= 35,
            "must keep listening across >5s silence, got {chunks}"
        );
        assert_eq!(
            session.stop(&mut audio).unwrap().unwrap().text,
            "first pause second"
        );
        let vads: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|e| match e {
                VoiceEvent::Vad { state, .. } => Some(state),
                _ => None,
            })
            .collect();
        assert!(
            vads.contains(&crate::types::VadState::Speech)
                && vads.contains(&crate::types::VadState::Silence)
        );
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tail_tests;
