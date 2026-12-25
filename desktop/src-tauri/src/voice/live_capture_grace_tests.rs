use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use orbyn_contracts::LiveTalkerProvider;
use orbyn_voice::asr::VoiceEngine;
use orbyn_voice::{AudioFrame, AudioSource, FakeAudioSource, VoiceResult, pcm16_le_to_f32};

use super::super::live_capture::{
    LIVE_MIC_FRAME_SAMPLES, LiveCaptureLoopParams, StopSignal, TURN_RESUME_GRACE_MS,
    run_live_capture_loop,
};
use super::{FakeTransport, MultiTurnAsr, run_test, run_test_with_grace};

#[test]
fn rolling_grace_window_resumes_mid_thought_and_commits_after_grace_expires() {
    // 1. Speech -> 640 ms silence (450 ms VAD + ~190 ms < 350 ms grace) -> resumed speech -> 900 ms silence.
    let mut resume_pcm = FakeAudioSource::sine_wave_ms(440.0, 0.25, 160);
    resume_pcm.extend(FakeAudioSource::silence_ms(640));
    resume_pcm.extend(FakeAudioSource::sine_wave_ms(440.0, 0.25, 160));
    resume_pcm.extend(FakeAudioSource::silence_ms(900));
    let starts = Arc::new(AtomicUsize::new(0));
    let turns = VecDeque::from([
        Ok((vec!["Ship"], "Ship the fix now")),
        Ok((vec![], "Unused")),
    ]);
    let eng = Box::new(MultiTurnAsr(Mutex::new(turns), Arc::clone(&starts)));
    let init = eng.start_stream("lv", "en-US").unwrap();
    let tr = Arc::new(FakeTransport::default());
    assert!(run_test_with_grace(
        LiveTalkerProvider::LocalHybrid,
        resume_pcm,
        true,
        None,
        Arc::new(AtomicBool::new(false)),
        Some((eng, init)),
        Arc::clone(&tr),
        TURN_RESUME_GRACE_MS,
    ));
    let finals: Vec<_> = tr
        .at("/api/voice/live/transcript")
        .into_iter()
        .filter(|v| v["is_final"] == true)
        .collect();
    assert_eq!(
        finals.len(),
        1,
        "resumed speech within grace must not chop turn"
    );
    assert_eq!(finals[0]["text"], "Ship the fix now");
    assert_eq!(
        starts.load(Ordering::Acquire),
        2,
        "only 1 initial + 1 post-commit reopen"
    );

    // 2. Pause >= 450 ms VAD + 350 ms grace (900 ms silence) commits turn 1 and reopens for turn 2.
    let mut split_pcm = FakeAudioSource::sine_wave_ms(440.0, 0.25, 160);
    split_pcm.extend(FakeAudioSource::silence_ms(900));
    split_pcm.extend(FakeAudioSource::sine_wave_ms(440.0, 0.25, 160));
    split_pcm.extend(FakeAudioSource::silence_ms(900));
    let s2 = Arc::new(AtomicUsize::new(0));
    let t2 = VecDeque::from([Ok((vec![], "First turn")), Ok((vec![], "Second turn"))]);
    let e2 = Box::new(MultiTurnAsr(Mutex::new(t2), Arc::clone(&s2)));
    let i2 = e2.start_stream("lv", "en-US").unwrap();
    let tr2 = Arc::new(FakeTransport::default());
    assert!(run_test_with_grace(
        LiveTalkerProvider::LocalHybrid,
        split_pcm,
        true,
        None,
        Arc::new(AtomicBool::new(false)),
        Some((e2, i2)),
        Arc::clone(&tr2),
        TURN_RESUME_GRACE_MS,
    ));
    let f2: Vec<_> = tr2
        .at("/api/voice/live/transcript")
        .into_iter()
        .filter(|v| v["is_final"] == true)
        .map(|v| v["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(f2, vec!["First turn", "Second turn"]);
    assert!(s2.load(Ordering::Acquire) >= 3);
}

#[test]
fn openai_resamples_16k_to_24k_smoothly_while_gemini_keeps_native_rate() {
    let ramp: Vec<f32> = (0..LIVE_MIC_FRAME_SAMPLES)
        .map(|i| -0.5 + (i as f32 / LIVE_MIC_FRAME_SAMPLES as f32))
        .collect();
    let oai_tr = Arc::new(FakeTransport::default());
    assert!(run_test(
        LiveTalkerProvider::OpenAiRealtime,
        ramp.clone(),
        false,
        None,
        Arc::new(AtomicBool::new(false)),
        None,
        Arc::clone(&oai_tr),
    ));
    let oai = oai_tr.at("/api/voice/live/audio");
    assert_eq!(oai.len(), 1);
    assert_eq!(oai[0]["sample_rate_hz"].as_u64(), Some(24_000));
    let pcm24 = pcm16_le_to_f32(
        &B64.decode(oai[0]["pcm16_base64"].as_str().unwrap())
            .unwrap(),
    );
    assert_eq!(pcm24.len(), 768);
    assert!((pcm24[0] - (-0.5)).abs() < 0.01 && (pcm24[384] - 0.0).abs() < 0.01);
    assert!(
        pcm24
            .windows(2)
            .all(|w| w[1] >= w[0] - 0.001 && (w[1] - w[0]) < 0.01)
    );

    let gem_tr = Arc::new(FakeTransport::default());
    assert!(run_test(
        LiveTalkerProvider::GeminiLive,
        ramp,
        false,
        None,
        Arc::new(AtomicBool::new(false)),
        None,
        Arc::clone(&gem_tr),
    ));
    let gem = gem_tr.at("/api/voice/live/audio");
    assert_eq!(gem.len(), 1);
    assert_eq!(gem[0]["sample_rate_hz"].as_u64(), Some(16_000));
    let pcm16 = pcm16_le_to_f32(
        &B64.decode(gem[0]["pcm16_base64"].as_str().unwrap())
            .unwrap(),
    );
    assert_eq!(pcm16.len(), LIVE_MIC_FRAME_SAMPLES);

    // Zero sample_rate_hz produces empty resampled PCM under OpenAiRealtime and must skip POST.
    struct ZeroRateSource(bool);
    impl AudioSource for ZeroRateSource {
        fn sample_rate_hz(&self) -> u32 {
            0
        }
        fn read_chunk(&mut self, _max: usize) -> VoiceResult<Option<AudioFrame>> {
            if self.0 {
                return Ok(None);
            }
            self.0 = true;
            Ok(Some(AudioFrame {
                samples: vec![0.1; 16],
                sample_rate_hz: 0,
                timestamp_ms: 0,
            }))
        }
        fn stop(&mut self) {}
    }
    let zero_tr = Arc::new(FakeTransport::default());
    run_live_capture_loop(LiveCaptureLoopParams {
        session_id: "lv-zero".into(),
        provider: LiveTalkerProvider::OpenAiRealtime,
        locale: "en-US".into(),
        turn_end_silence_ms: 450,
        grace_ms: 0,
        source: Box::new(ZeroRateSource(false)),
        asr: None,
        transport: zero_tr.clone(),
        stop: Arc::new(StopSignal::default()),
        muted: Arc::new(AtomicBool::new(false)),
        assistant_speaking: Arc::new(AtomicBool::new(false)),
        fast_for_test: true,
    });
    assert!(
        zero_tr.at("/api/voice/live/audio").is_empty(),
        "empty resampled PCM from sample_rate_hz=0 must never POST /audio"
    );
}
