use super::*;
use crate::audio::FakeAudioSource;
use crate::vad::EnergyVad;

#[test]
fn continuous_stream_ended_with_empty_tail_preserves_last_final() {
    struct SilenceEmptyEngine;
    struct SilenceEmptyStream {
        session_id: String,
        locale: String,
        saw_speech: bool,
    }
    impl crate::AsrStream for SilenceEmptyStream {
        fn push_audio(
            &mut self,
            samples: &[f32],
            _timestamp_ms: u64,
        ) -> VoiceResult<Option<crate::types::PartialTranscript>> {
            if samples.iter().any(|s| s.abs() > 0.05) {
                self.saw_speech = true;
            }
            Ok(None)
        }
        fn finish(&mut self) -> VoiceResult<FinalTranscript> {
            Ok(FinalTranscript {
                session_id: self.session_id.clone(),
                text: if self.saw_speech {
                    "first utterance".to_owned()
                } else {
                    String::new()
                },
                locale: self.locale.clone(),
                engine: crate::types::VoiceEngineKind::Fake,
                duration_ms: 0,
            })
        }
        fn cancel(&mut self) {}
    }
    impl VoiceEngine for SilenceEmptyEngine {
        fn kind(&self) -> crate::types::VoiceEngineKind {
            crate::types::VoiceEngineKind::Fake
        }
        fn capabilities(&self) -> crate::AsrCapabilities {
            crate::AsrCapabilities {
                engine: crate::types::VoiceEngineKind::Fake,
                streaming_partials: false,
                offline: true,
                requires_model_files: false,
                supported_locales: vec!["en-US".to_owned()],
            }
        }
        fn is_available(&self) -> bool {
            true
        }
        fn start_stream(
            &self,
            session_id: &str,
            locale: &str,
        ) -> VoiceResult<Box<dyn crate::AsrStream>> {
            Ok(Box::new(SilenceEmptyStream {
                session_id: session_id.to_owned(),
                locale: locale.to_owned(),
                saw_speech: false,
            }))
        }
    }

    let config = VoiceConfig {
        continuous: true,
        silence_hangover_ms: 320,
        vad_threshold: 0.05,
        ..VoiceConfig::default()
    };
    let mut session = VoiceSession::new("sess-cont-empty-tail", config.clone());
    let mut pcm = Vec::new();
    pcm.extend(FakeAudioSource::silence_ms(160));
    pcm.extend(FakeAudioSource::sine_wave_ms(440.0, 0.25, 320));
    pcm.extend(FakeAudioSource::silence_ms(640));
    let mut audio = FakeAudioSource::from_16k_samples(pcm);
    let mut vad = EnergyVad::from_config(&config);

    let last = session
        .run_to_completion(&SilenceEmptyEngine, &mut audio, &mut vad)
        .expect("continuous run")
        .expect("preserved final transcript");
    assert_eq!(last.text, "first utterance");
}

#[test]
fn requests_before_worker_start_survive_until_the_first_step() {
    let config = VoiceConfig::default();
    let mut session = VoiceSession::new("queued", config.clone());
    let engine = crate::asr::FakeAsrBackend::with_transcript("must not be sent on cancel");
    let mut vad = EnergyVad::from_config(&config);
    let mut audio = FakeAudioSource::speech_with_silence(0, 640, 640);
    let mut events = session.subscribe();
    session.cancel_handle().store(true, Ordering::SeqCst);
    let result = session.run_to_completion(&engine, &mut audio, &mut vad);
    assert!(result.unwrap().is_none());
    assert!(audio.is_stopped());
    assert_eq!(session.state(), VoiceSessionState::Idle);
    assert!(matches!(
        events.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    ));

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
fn missing_dictation_input_skips_recognition_then_cancels_without_finalizing() {
    #[derive(Default)]
    struct Input {
        samples: Vec<f32>,
        stopped: bool,
    }
    impl AudioSource for Input {
        fn sample_rate_hz(&self) -> u32 {
            16_000
        }
        fn read_chunk(&mut self, _: usize) -> VoiceResult<Option<crate::AudioFrame>> {
            Ok(Some(crate::AudioFrame {
                samples: std::mem::take(&mut self.samples),
                sample_rate_hz: self.sample_rate_hz(),
                timestamp_ms: 0,
            }))
        }
        fn stop(&mut self) {
            self.stopped = true;
        }
    }

    let config = VoiceConfig {
        manual_stop: true,
        ..Default::default()
    };
    let mut vad = EnergyVad::from_config(&config);
    let engine = crate::asr::FakeAsrBackend::with_transcript("unfinished phrase");
    let mut session = VoiceSession::new("input-loss", config);
    let mut audio = Input::default();
    session.start(&engine).unwrap();
    let mut events = session.subscribe();

    let before = Instant::now();
    assert_eq!(
        session.step_chunk(&mut audio, &mut vad).unwrap(),
        StepOutcome::Continue
    );
    let deadline = session.input_deadline.unwrap();
    assert!(deadline >= before + Duration::from_secs(5));
    assert!(deadline <= Instant::now() + Duration::from_secs(5));
    assert!(events.try_recv().is_err());
    assert_eq!(
        session.step_chunk(&mut audio, &mut vad).unwrap(),
        StepOutcome::Continue
    );
    assert_eq!(session.input_deadline, Some(deadline));

    // Real zero-valued samples are valid silence and clear the previous deadline.
    audio.samples = FakeAudioSource::silence_ms(160);
    assert_eq!(
        session.step_chunk(&mut audio, &mut vad).unwrap(),
        StepOutcome::Continue
    );
    assert!(session.input_deadline.is_none());
    assert!(matches!(events.try_recv(), Ok(VoiceEvent::Vad { .. })));
    assert!(matches!(events.try_recv(), Ok(VoiceEvent::Partial(_))));

    // Exercise expiry without sleeping or relying on the device's timestamp.
    session.input_deadline = Some(Instant::now());
    assert!(matches!(
        session.step_chunk(&mut audio, &mut vad),
        Err(VoiceError::Audio(_))
    ));
    assert!(audio.stopped && session.stream.is_none());
    assert_eq!(session.state(), VoiceSessionState::Error);
    assert!(matches!(events.try_recv(), Ok(VoiceEvent::Error { .. })));
    assert!(matches!(
        events.try_recv(),
        Ok(VoiceEvent::StateChanged {
            state: VoiceSessionState::Error
        })
    ));
    assert!(events.try_recv().is_err());

    session.reset();
    session.start(&engine).unwrap();
    let mut replacement = Input::default();
    assert_eq!(
        session.step_chunk(&mut replacement, &mut vad).unwrap(),
        StepOutcome::Continue
    );
    assert!(!replacement.stopped);
    assert_eq!(session.state(), VoiceSessionState::Listening);
}
