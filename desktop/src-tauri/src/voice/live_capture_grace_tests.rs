use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use orbyn_contracts::LiveTalkerProvider;
use orbyn_voice::asr::VoiceEngine;
use orbyn_voice::{
    AudioFrame, AudioSource, FakeAudioSource, LiveTurnEagerness, VoiceResult, pcm16_le_to_f32,
};

use super::super::live_capture::{
    DEFAULT_LIVE_GRACE_MS, LIVE_MIC_FRAME_SAMPLES, LiveCaptureLoopParams, StopSignal,
    TURN_RESUME_GRACE_MS, run_live_capture_loop,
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
        turn_eagerness: LiveTurnEagerness::Auto,
        grace_ms: 0,
        source: Box::new(ZeroRateSource(false)),
        asr: None,
        transport: zero_tr.clone(),
        stop: Arc::new(StopSignal::default()),
        muted: Arc::new(AtomicBool::new(false)),
        assistant_speaking: Arc::new(AtomicBool::new(false)),
        app_resources_dir: None,
        fast_for_test: true,
    });
    assert!(
        zero_tr.at("/api/voice/live/audio").is_empty(),
        "empty resampled PCM from sample_rate_hz=0 must never POST /audio"
    );
}

fn run_hybrid(
    samples: Vec<f32>,
    turns: &[(&'static str, &'static str)],
    speaking_init: bool,
    mute_at: Option<usize>,
) -> (Arc<FakeTransport>, usize, bool) {
    struct MuteAt(FakeAudioSource, Option<usize>, usize, Arc<AtomicBool>);
    impl AudioSource for MuteAt {
        fn sample_rate_hz(&self) -> u32 {
            16_000
        }
        fn read_chunk(&mut self, max: usize) -> VoiceResult<Option<AudioFrame>> {
            if self.1 == Some(self.2) {
                self.3.store(true, Ordering::Release);
            }
            self.2 += 1;
            self.0.read_chunk(max)
        }
        fn stop(&mut self) {
            self.0.stop();
        }
    }
    let starts = Arc::new(AtomicUsize::new(0));
    let q: VecDeque<_> = turns
        .iter()
        .map(|&(p, f)| Ok((if p.is_empty() { vec![] } else { vec![p] }, f)))
        .collect();
    let eng = Box::new(MultiTurnAsr(Mutex::new(q), Arc::clone(&starts)));
    let init = eng.start_stream("lv", "en-US").unwrap();
    let tr = Arc::new(FakeTransport::default());
    let muted = Arc::new(AtomicBool::new(false));
    let speaking = Arc::new(AtomicBool::new(speaking_init));
    run_live_capture_loop(LiveCaptureLoopParams {
        session_id: "lv-v2a".into(),
        provider: LiveTalkerProvider::LocalHybrid,
        locale: "en-US".into(),
        turn_end_silence_ms: 640,
        turn_eagerness: LiveTurnEagerness::Auto,
        grace_ms: DEFAULT_LIVE_GRACE_MS,
        source: Box::new(MuteAt(
            FakeAudioSource::from_16k_samples(samples),
            mute_at,
            0,
            Arc::clone(&muted),
        )),
        asr: Some((eng, init)),
        transport: tr.clone(),
        stop: Arc::new(StopSignal::default()),
        muted,
        assistant_speaking: Arc::clone(&speaking),
        app_resources_dir: None,
        fast_for_test: true,
    });
    (
        tr,
        starts.load(Ordering::Acquire),
        speaking.load(Ordering::Acquire),
    )
}

fn burst(s: u32, q: u32) -> Vec<f32> {
    let mut pcm = FakeAudioSource::sine_wave_ms(440.0, 0.25, s);
    pcm.extend(FakeAudioSource::silence_ms(q));
    pcm
}

#[test]
fn semantic_eot_and_adaptive_barge_in_flow() {
    let finals = |tr: &FakeTransport| -> Vec<String> {
        tr.at("/api/voice/live/transcript")
            .into_iter()
            .filter(|v| v["is_final"] == true)
            .map(|v| v["text"].as_str().unwrap().to_owned())
            .collect()
    };
    let (half, full) = (
        "Oh so I'm thinking about",
        "Oh so I'm thinking about upgrading the database",
    );
    let mut held = burst(160, 1_200);
    // The fake repeats the incomplete partial until finish. Supply silence
    // through its semantic deadline instead of relying on device EOF to submit.
    held.extend(burst(160, 2_600));
    assert_eq!(
        finals(&run_hybrid(held, &[(half, full), ("", "Unused")], false, None).0),
        vec![full]
    );

    let (ctr, cs, _) = run_hybrid(
        burst(160, 2_200),
        &[(half, half), ("", "Unused")],
        false,
        None,
    );
    assert_eq!((finals(&ctr), cs), (vec![half.into()], 2));

    let mut fast = burst(160, 700);
    fast.extend(burst(160, 700));
    let (ftr, fs, _) = run_hybrid(
        fast,
        &[
            ("Hello how are you doing", "Hello how are you doing"),
            ("Run tests", "Run tests"),
        ],
        false,
        None,
    );
    assert_eq!(
        (DEFAULT_LIVE_GRACE_MS, finals(&ftr)),
        (
            0,
            vec!["Hello how are you doing".into(), "Run tests".into()]
        )
    );
    assert!(
        fs >= 3,
        "complete turn must commit at ~640ms without 350ms stacked grace"
    );

    let cnt = |t: &FakeTransport| {
        (
            t.at("/api/voice/live/tts-pause").len(),
            t.at("/api/voice/live/tts-resume").len(),
            t.at("/api/voice/live/interrupt").len(),
        )
    };
    let (c, _, sp) = run_hybrid(burst(128, 544), &[("", ""), ("", "")], true, None);
    assert_eq!((cnt(&c), sp), ((1, 1, 0), true));

    let (n, _, _) = run_hybrid(
        burst(160, 544),
        &[("uh-huh", "uh-huh"), ("", "")],
        true,
        None,
    );
    assert_eq!((cnt(&n), finals(&n).is_empty()), ((1, 1, 0), true));

    let tone = |ms| FakeAudioSource::sine_wave_ms(440.0, 0.25, ms);
    let (s, _, ssp) = run_hybrid(tone(64), &[("Stop", "Stop")], true, None);
    assert_eq!((cnt(&s).2, ssp), (1, false));
    let (w, _, wsp) = run_hybrid(
        tone(96),
        &[("actually check", "actually check")],
        true,
        None,
    );
    assert_eq!((cnt(&w).2, wsp), (1, false));

    let (eof_tr, _, _) = run_hybrid(burst(96, 64), &[("uh-huh", "uh-huh")], true, None);
    assert_eq!(
        (cnt(&eof_tr), finals(&eof_tr).is_empty()),
        ((1, 0, 0), true)
    );

    let (mtr, _, _) = run_hybrid(burst(128, 128), &[("uh-huh", "uh-huh")], true, Some(2));
    assert_eq!((cnt(&mtr), finals(&mtr).is_empty()), ((1, 1, 0), true));
}

#[test]
fn listening_during_a_tentative_pause_still_resumes_after_brief_noise() {
    let speaking = Arc::new(AtomicBool::new(true));
    let tr = Arc::new(FakeTransport(
        Default::default(),
        Default::default(),
        Some(speaking.clone()),
    ));
    let starts = Arc::new(AtomicUsize::new(0));
    let eng = Box::new(MultiTurnAsr(Mutex::new(VecDeque::new()), starts.clone()));
    let init = eng.start_stream("lv", "en-US").unwrap();
    assert!(run_test(
        LiveTalkerProvider::LocalHybrid,
        burst(128, 544),
        false,
        None,
        speaking.clone(),
        Some((eng, init)),
        tr.clone(),
    ));
    assert!(!speaking.load(Ordering::Acquire));
    assert_eq!(tr.at("/api/voice/live/tts-pause").len(), 1);
    assert_eq!(tr.at("/api/voice/live/tts-resume").len(), 1);
    assert!(tr.at("/api/voice/live/interrupt").is_empty());
    assert!(tr.at("/api/voice/live/transcript").is_empty());
    assert_eq!(
        starts.load(Ordering::Acquire),
        2,
        "discard the noise and reopen ASR"
    );
}

#[test]
fn natural_pause_after_find_submits_one_request_and_keeps_explicit_interrupts() {
    let mut speech = burst(192, 1_344);
    speech.extend(burst(256, 2_304));
    let full = "Can you find performance issues";
    let (tr, streams, _) = run_hybrid(
        speech,
        &[("Can you find", full), ("", "Unexpected second submission")],
        false,
        None,
    );
    let finals: Vec<_> = tr
        .at("/api/voice/live/transcript")
        .into_iter()
        .filter(|body| body["is_final"] == true)
        .collect();
    assert_eq!(finals.len(), 1);
    assert_eq!(finals[0]["text"], full);
    assert_eq!(streams, 2, "one initial stream and one reopen");
    assert!(tr.at("/api/voice/live/interrupt").is_empty());

    let (stop, _, speaking) = run_hybrid(burst(96, 0), &[("Stop", "Stop")], true, None);
    assert_eq!(stop.at("/api/voice/live/interrupt").len(), 1);
    assert!(!speaking);
}

#[test]
fn microphone_eof_discards_partial_speech_and_stops_only_its_session() {
    let (tr, _, _) = run_hybrid(burst(160, 0), &[("Can you", "Can you")], false, None);
    assert!(
        !tr.at("/api/voice/live/transcript")
            .iter()
            .any(|v| v["is_final"] == true)
    );
    assert_eq!(
        tr.at("/api/voice/live/stop-session"),
        vec![serde_json::json!({"expected_session_id":"lv-v2a"})]
    );
    assert!(tr.at("/api/voice/live/stop").is_empty());
}

#[test]
fn stalled_input_recovers_on_silent_samples_and_status_tolerates_one_miss() {
    use super::super::types::{LiveInputWatchdog, SessionMonitor};
    use std::time::{Duration, Instant};
    let mut input = LiveInputWatchdog::default();
    let start = Instant::now();
    let at = |s| start + Duration::from_secs(s);
    assert!(!input.stalled(true, start));
    assert!(!input.stalled(false, at(4)));
    assert!(!input.stalled(true, at(5)));
    assert!(!input.stalled(true, at(9)));
    assert!(input.stalled(true, at(10)));
    let mut misses = 0;
    assert!(!SessionMonitor::expired(&mut misses, None));
    assert!(!SessionMonitor::expired(&mut misses, Some(true)));
    assert!(!SessionMonitor::expired(&mut misses, None));
    assert!(SessionMonitor::expired(&mut misses, None));
    assert!(SessionMonitor::expired(&mut misses, Some(false)));
}

#[test]
fn failed_read_releases_muted_input_and_respects_intentional_stop() {
    struct Broken(Arc<AtomicBool>, Option<Arc<StopSignal>>);
    impl AudioSource for Broken {
        fn sample_rate_hz(&self) -> u32 {
            16_000
        }
        fn read_chunk(&mut self, _: usize) -> VoiceResult<Option<AudioFrame>> {
            if let Some(stop) = &self.1 {
                stop.signal();
            }
            Err(orbyn_voice::VoiceError::Audio("device lost".into()))
        }
        fn stop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    for intentional in [false, true] {
        let released = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(StopSignal::default());
        let tr = Arc::new(FakeTransport::default());
        run_live_capture_loop(LiveCaptureLoopParams {
            session_id: "lost".into(),
            provider: LiveTalkerProvider::OpenAiRealtime,
            locale: "en-US".into(),
            turn_end_silence_ms: 450,
            turn_eagerness: LiveTurnEagerness::Auto,
            grace_ms: 0,
            source: Box::new(Broken(released.clone(), intentional.then(|| stop.clone()))),
            asr: None,
            transport: tr.clone(),
            stop,
            muted: Arc::new(AtomicBool::new(true)),
            assistant_speaking: Arc::new(AtomicBool::new(false)),
            app_resources_dir: None,
            fast_for_test: true,
        });
        assert!(released.load(Ordering::Acquire));
        assert_eq!(
            tr.at("/api/voice/live/stop-session").len(),
            usize::from(!intentional)
        );
        assert!(tr.at("/api/voice/live/stop").is_empty());
    }
}

#[test]
fn status_probe_authenticates_and_rejects_inactive_or_replaced_session() {
    use super::{DaemonEndpoint, HttpDaemonTransport};
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = url::Url::parse(&format!(
        "http://{}/?token=demo",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let endpoint =
        DaemonEndpoint::from_url_and_person_key(&url, Some("test-person".into())).unwrap();
    let transport = HttpDaemonTransport::new(endpoint);
    let server = std::thread::spawn(move || {
        for body in [
            r#"{"active":true,"session_id":"old","provider":"local_hybrid","locale":"en-US","tools":[],"screen_frames_enabled":false,"key_configured":true,"muted":true}"#,
            r#"{"active":true,"session_id":"new"}"#,
            r#"{"active":false}"#,
            "{}",
        ] {
            let (mut conn, _) = listener.accept().unwrap();
            let lines: Vec<_> = BufReader::new(&conn)
                .lines()
                .map(Result::unwrap)
                .take_while(|s| !s.is_empty())
                .collect();
            assert_eq!(lines[0], "GET /api/voice/live/status HTTP/1.1");
            assert!(lines.iter().any(|s| s == "Authorization: Bearer demo"));
            assert!(lines.iter().any(|s| s == "x-orbyn-person: test-person"));
            write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    for value in [Some(true), Some(false), Some(false), None] {
        assert_eq!(transport.session_active("old"), value);
    }
    server.join().unwrap();
}

#[test]
fn monitor_only_requests_matching_stop_on_unreachable_status() {
    use super::super::types::SessionMonitor;
    let tr = FakeTransport::default();
    let replaced = StopSignal::default();
    SessionMonitor::stop_capture(&replaced, Some(false), &tr, "old");
    assert!(replaced.wait_backoff(std::time::Duration::ZERO, true));
    assert!(tr.at("/api/voice/live/stop-session").is_empty());
    let lost = StopSignal::default();
    SessionMonitor::stop_capture(&lost, None, &tr, "lost");
    assert!(lost.wait_backoff(std::time::Duration::ZERO, true));
    SessionMonitor::stop_capture(&lost, None, &tr, "lost");
    assert_eq!(
        tr.at("/api/voice/live/stop-session"),
        vec![serde_json::json!({"expected_session_id":"lost"})]
    );
}
