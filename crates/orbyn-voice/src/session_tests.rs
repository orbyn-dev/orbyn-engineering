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
