use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use orbyn_contracts::LiveTalkerProvider;
use orbyn_voice::asr::{AsrStream, FakeAsrBackend, VoiceEngine};
use orbyn_voice::{
    AsrCapabilities, AudioFrame, AudioSource, FakeAudioSource, LiveTurnEagerness,
    TARGET_SAMPLE_RATE_HZ, VoiceEngineKind, VoiceError, VoiceResult,
};
use serde_json::Value;

use super::live_capture::{
    ActiveLiveCapture, DaemonEndpoint, HttpDaemonTransport, LIVE_MIC_FRAME_SAMPLES,
    LiveCaptureLeaseGuard, LiveCaptureLoopParams, LiveCaptureRuntime, LiveDaemonTransport,
    OPENAI_REALTIME_SAMPLE_RATE_HZ, PostOutcome, StopSignal, run_live_capture_loop,
};
use super::types::DesktopLiveCaptureOptions;
use crate::desktop_coord::{AudioArbiter, AudioOwner};

type ScriptedTurn = Result<(Vec<&'static str>, &'static str), &'static str>;

#[derive(Default)]
struct FakeTransport(
    Mutex<Vec<(String, Value)>>,
    Mutex<VecDeque<PostOutcome>>,
    Option<Arc<AtomicBool>>,
);

impl FakeTransport {
    fn at(&self, path: &str) -> Vec<Value> {
        let g = self.0.lock().unwrap();
        g.iter()
            .filter(|(p, _)| p == path)
            .map(|(_, v)| v.clone())
            .collect()
    }
}

impl LiveDaemonTransport for FakeTransport {
    fn post_json(&self, path: &str, body: &str) -> PostOutcome {
        if path == "/api/voice/live/tts-pause"
            && let Some(speaking) = &self.2
        {
            // Simulate Listening arriving over SSE before the next microphone frame.
            speaking.store(false, Ordering::Release);
        }
        let v = serde_json::from_str(body).unwrap();
        self.0.lock().unwrap().push((path.into(), v));
        let mut q = self.1.lock().unwrap();
        q.pop_front().unwrap_or(PostOutcome::Ok)
    }
}

struct MultiTurnAsr(Mutex<VecDeque<ScriptedTurn>>, Arc<AtomicUsize>);

impl VoiceEngine for MultiTurnAsr {
    fn kind(&self) -> VoiceEngineKind {
        VoiceEngineKind::Fake
    }
    fn capabilities(&self) -> AsrCapabilities {
        FakeAsrBackend::with_transcript("").capabilities()
    }
    fn is_available(&self) -> bool {
        true
    }
    fn start_stream(&self, sid: &str, locale: &str) -> VoiceResult<Box<dyn AsrStream>> {
        self.1.fetch_add(1, Ordering::AcqRel);
        let next = self
            .0
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Ok((vec![], "")));
        match next {
            Ok((p, f)) => {
                let parts = p.into_iter().map(str::to_owned).collect();
                FakeAsrBackend::new(parts, f).start_stream(sid, locale)
            }
            Err(m) => Err(VoiceError::Asr(m.into())),
        }
    }
}

struct AecAudio(
    FakeAudioSource,
    bool,
    Arc<AtomicBool>,
    Option<(usize, Arc<AtomicBool>)>,
    usize,
);

impl AudioSource for AecAudio {
    fn sample_rate_hz(&self) -> u32 {
        TARGET_SAMPLE_RATE_HZ
    }
    fn has_hardware_aec(&self) -> bool {
        self.1
    }
    fn read_chunk(&mut self, max: usize) -> VoiceResult<Option<AudioFrame>> {
        if let Some((at, ref m)) = self.3
            && self.4 == at
        {
            m.store(false, Ordering::Release);
        }
        self.4 += 1;
        self.0.read_chunk(max)
    }
    fn stop(&mut self) {
        self.2.store(true, Ordering::Release);
        self.0.stop();
    }
}

fn run_test(
    provider: LiveTalkerProvider,
    samples: Vec<f32>,
    hw_aec: bool,
    unmute_at: Option<usize>,
    speaking: Arc<AtomicBool>,
    asr: Option<(Box<dyn VoiceEngine>, Box<dyn AsrStream>)>,
    transport: Arc<FakeTransport>,
) -> bool {
    run_test_with_grace(
        provider, samples, hw_aec, unmute_at, speaking, asr, transport, 0,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_test_with_grace(
    provider: LiveTalkerProvider,
    samples: Vec<f32>,
    hw_aec: bool,
    unmute_at: Option<usize>,
    speaking: Arc<AtomicBool>,
    asr: Option<(Box<dyn VoiceEngine>, Box<dyn AsrStream>)>,
    transport: Arc<FakeTransport>,
    grace_ms: u64,
) -> bool {
    let stopped = Arc::new(AtomicBool::new(false));
    let muted = Arc::new(AtomicBool::new(unmute_at.is_some()));
    let unmute = unmute_at.map(|n| (n, Arc::clone(&muted)));
    let src = FakeAudioSource::from_16k_samples(samples);
    let source = Box::new(AecAudio(src, hw_aec, Arc::clone(&stopped), unmute, 0));
    run_live_capture_loop(LiveCaptureLoopParams {
        session_id: "lv-test".into(),
        provider,
        locale: "en-US".into(),
        turn_end_silence_ms: 450,
        turn_eagerness: LiveTurnEagerness::Auto,
        grace_ms,
        source,
        asr,
        transport,
        stop: Arc::new(StopSignal::default()),
        muted,
        assistant_speaking: speaking,
        app_resources_dir: None,
        fast_for_test: true,
    });
    stopped.load(Ordering::Acquire)
}

#[test]
fn http_daemon_transport_sends_bearer_and_person_key_and_handles_status_codes() {
    let remote = url::Url::parse("http://example.com:8080/?token=abc").unwrap();
    assert!(DaemonEndpoint::from_url_and_person_key(&remote, None).is_err());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let captured = Arc::new(Mutex::new(Vec::<String>::new()));
    let cap_srv = Arc::clone(&captured);
    let srv = std::thread::spawn(move || {
        for status in ["200 OK", "200 OK", "400 Bad Request"] {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = conn.read(&mut buf).unwrap();
            cap_srv
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&buf[..n]).into_owned());
            let r =
                format!("HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
            let _ = conn.write_all(r.as_bytes());
        }
    });

    let url = url::Url::parse(&format!("http://{addr}/?token=secret-tok")).unwrap();
    let ep = DaemonEndpoint::from_url_and_person_key(&url, Some("person-k".into())).unwrap();
    let t = HttpDaemonTransport::new(ep);
    let r1 = t.post_json(
        "/api/voice/live/transcript",
        r#"{"text":"hi","is_final":true}"#,
    );
    let r2 = t.post_json(
        "/api/voice/live/audio",
        r#"{"pcm16_base64":"AA==","sample_rate_hz":16000}"#,
    );
    let r3 = t.post_json("/api/voice/live/interrupt", "{}");
    assert_eq!(
        (r1, r2, r3),
        (PostOutcome::Ok, PostOutcome::Ok, PostOutcome::SessionEnded)
    );
    srv.join().unwrap();

    let reqs = captured.lock().unwrap();
    assert!(reqs[0].starts_with("POST /api/voice/live/transcript HTTP/1.1"));
    assert!(reqs[0].contains("Authorization: Bearer secret-tok\r\n"));
    assert!(reqs[0].contains("x-orbyn-person: person-k\r\n"));
    assert!(reqs[1].starts_with("POST /api/voice/live/audio HTTP/1.1"));
    assert!(reqs[2].starts_with("POST /api/voice/live/interrupt HTTP/1.1"));
}

#[test]
fn local_hybrid_idle_turns_emit_zero_interrupts_and_recover_from_asr_errors() {
    let mut samples = FakeAudioSource::silence_ms(64);
    for _ in 0..2 {
        samples.extend(FakeAudioSource::sine_wave_ms(440.0, 0.25, 160));
        samples.extend(FakeAudioSource::silence_ms(520));
    }
    let starts = Arc::new(AtomicUsize::new(0));
    let turns = VecDeque::from([
        Ok((vec!["Check", "Check CI"], "Check CI now")),
        Err("transient speech hiccup"),
        Ok((vec!["Deploy"], "Deploy staging")),
    ]);
    let eng = Box::new(MultiTurnAsr(Mutex::new(turns), Arc::clone(&starts)));
    let init = eng.start_stream("lv", "en-US").unwrap();
    let tr = Arc::new(FakeTransport::default());
    let speaking = Arc::new(AtomicBool::new(false));
    let ok = run_test(
        LiveTalkerProvider::LocalHybrid,
        samples,
        true,
        None,
        speaking,
        Some((eng, init)),
        tr.clone(),
    );
    assert!(ok && starts.load(Ordering::Acquire) >= 3);
    assert_eq!(
        tr.at("/api/voice/live/interrupt").len(),
        0,
        "idle user speech must never fire spurious /interrupt"
    );
    let trs = tr.at("/api/voice/live/transcript");
    assert!(trs.iter().all(|v| v["session_id"] == "lv-test"));
    let ids: Vec<_> = trs
        .iter()
        .filter(|v| v["is_final"] == true)
        .map(|v| v["request_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    let has = |t, f| trs.iter().any(|v| v["text"] == t && v["is_final"] == f);
    assert!(has("Check", false) && has("Check CI now", true) && has("Deploy staging", true));
}

#[test]
fn barge_in_gates_on_assistant_speaking_and_suppresses_software_aec_echo_bleed() {
    // 1. Soft speaker echo bleed (amp 0.055 -> RMS ~0.039: above 0.025 base threshold, below
    // 0.0625 BARGE_IN_THRESHOLD_MULTIPLIER) must NOT trigger /interrupt under SoftwareAdaptive AEC.
    let echo = FakeAudioSource::sine_wave_ms(440.0, 0.055, 256);
    let tr_echo = Arc::new(FakeTransport::default());
    let speaking_echo = Arc::new(AtomicBool::new(true));
    assert!(run_test(
        LiveTalkerProvider::OpenAiRealtime,
        echo,
        false,
        None,
        Arc::clone(&speaking_echo),
        None,
        tr_echo.clone(),
    ));
    assert_eq!(
        tr_echo.at("/api/voice/live/interrupt").len(),
        0,
        "software AEC barge-in multiplier must suppress soft speaker echo"
    );
    assert!(speaking_echo.load(Ordering::Acquire));

    // 2. Loud human speech (amp 0.25 -> RMS ~0.177) while assistant_speaking == true triggers
    // exactly ONE /interrupt and clears assistant_speaking locally so subsequent frames don't spam.
    let barge = FakeAudioSource::sine_wave_ms(440.0, 0.25, 320);
    let tr_barge = Arc::new(FakeTransport::default());
    let speaking_barge = Arc::new(AtomicBool::new(true));
    assert!(run_test(
        LiveTalkerProvider::OpenAiRealtime,
        barge,
        false,
        None,
        Arc::clone(&speaking_barge),
        None,
        tr_barge.clone(),
    ));
    assert_eq!(tr_barge.at("/api/voice/live/interrupt").len(), 1);
    assert!(!speaking_barge.load(Ordering::Acquire));
}

#[test]
fn cloud_mute_exhausted_asr_stop_lease_preemption_and_options_work_cleanly() {
    // Cloud mute gate + PCM16 frame delivery + SessionEnded teardown (idle -> 0 interrupts).
    let ctr = Arc::new(FakeTransport::default());
    ctr.1
        .lock()
        .unwrap()
        .extend([PostOutcome::Ok, PostOutcome::Ok, PostOutcome::SessionEnded]);
    let tone = FakeAudioSource::sine_wave_ms(440.0, 0.25, 320);
    let ok = run_test(
        LiveTalkerProvider::OpenAiRealtime,
        tone,
        false,
        Some(3),
        Arc::new(AtomicBool::new(false)),
        None,
        ctr.clone(),
    );
    let aud = ctr.at("/api/voice/live/audio");
    let pcm = B64
        .decode(aud[0]["pcm16_base64"].as_str().unwrap())
        .unwrap();
    // Frames 0..=2 are muted (dropped); frames 3..=5 post to /audio (0 /interrupt since idle),
    // and frame 5's SessionEnded stops the loop before remaining frames.
    assert!(ok && aud.len() == 3 && ctr.at("/api/voice/live/interrupt").is_empty());
    assert_eq!(pcm.len(), LIVE_MIC_FRAME_SAMPLES * 3);
    assert_eq!(
        aud[0]["sample_rate_hz"].as_u64(),
        Some(OPENAI_REALTIME_SAMPLE_RATE_HZ as u64)
    );

    // Exhausted ASR restart policy notifies /api/voice/live/stop-session so daemon doesn't hang active.
    let mut exhausted_samples = FakeAudioSource::sine_wave_ms(440.0, 0.25, 160);
    exhausted_samples.extend(FakeAudioSource::silence_ms(520));
    let fail_starts = Arc::new(AtomicUsize::new(0));
    let mut fail_turns = VecDeque::new();
    fail_turns.push_back(Ok((vec!["One"], "One")));
    for _ in 0..8 {
        fail_turns.push_back(Err("fatal speech recognizer crash"));
    }
    let fail_eng = Box::new(MultiTurnAsr(Mutex::new(fail_turns), fail_starts));
    let fail_init = fail_eng.start_stream("lv", "en-US").unwrap();
    let fail_tr = Arc::new(FakeTransport::default());
    assert!(run_test(
        LiveTalkerProvider::LocalHybrid,
        exhausted_samples,
        true,
        None,
        Arc::new(AtomicBool::new(false)),
        Some((fail_eng, fail_init)),
        fail_tr.clone(),
    ));
    assert_eq!(fail_tr.at("/api/voice/live/stop-session").len(), 1);

    // Dual-mic race guard: install_checked rejects installation if Dictation preempted lease.
    let arb = Arc::new(AudioArbiter::new());
    let live_lease = arb
        .acquire_lease(AudioOwner::LiveVoice {
            session_id: "lv-race".into(),
        })
        .lease;
    let _dict_grant = arb.acquire_lease(AudioOwner::Dictation {
        session_id: "dict-1".into(),
    });
    let rt = LiveCaptureRuntime::default();
    let spawned = Arc::new(AtomicBool::new(false));
    let spawned_flag = Arc::clone(&spawned);
    let err = rt.install_checked(Some(&arb), Some(&live_lease), move || {
        spawned_flag.store(true, Ordering::Release);
        Ok(ActiveLiveCapture {
            stop: Arc::new(StopSignal::default()),
            muted: Arc::new(AtomicBool::new(false)),
            assistant_speaking: Arc::new(AtomicBool::new(false)),
            worker: None,
        })
    });
    assert!(err.is_err() && !spawned.load(Ordering::Acquire));

    // Panic-safe RAII AudioArbiter lease release.
    let arb2 = Arc::new(AudioArbiter::new());
    let lease2 = arb2
        .acquire_lease(AudioOwner::LiveVoice {
            session_id: "lv-p".into(),
        })
        .lease;
    let arb_drop = Arc::clone(&arb2);
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let drop_fn = move || {
            let _ = arb_drop.release_lease(&lease2);
        };
        let _g = LiveCaptureLeaseGuard(Some(Box::new(drop_fn)));
        panic!("simulated panic");
    }));
    assert!(res.is_err() && arb2.current() == AudioOwner::Idle);

    // CamelCase serde parsing for DesktopLiveCaptureOptions.
    let json = r#"{"sessionId":"s-1","provider":"openai_realtime","engine":"os_native","locale":"vi-VN","turnEndSilenceMs":720}"#;
    let p: DesktopLiveCaptureOptions = serde_json::from_str(json).unwrap();
    assert!(p.session_id == "s-1" && p.provider == LiveTalkerProvider::OpenAiRealtime);
    assert!(p.engine == Some(VoiceEngineKind::OsNative) && p.locale.as_deref() == Some("vi-VN"));
    assert_eq!(p.turn_end_silence_ms, Some(720));
}

#[test]
fn http_daemon_transport_reuses_keepalive_and_reconnects_when_dropped() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let accepts = Arc::new(AtomicUsize::new(0));
    let srv_accepts = Arc::clone(&accepts);
    let srv = std::thread::spawn(move || {
        let mut buf = [0u8; 2048];
        let (mut c1, _) = listener.accept().unwrap();
        srv_accepts.fetch_add(1, Ordering::SeqCst);
        for resp in [
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n",
            "HTTP/1.1 204 No Content\r\n\r\n",
        ] {
            let n = c1.read(&mut buf).unwrap();
            assert!(
                std::str::from_utf8(&buf[..n])
                    .unwrap()
                    .contains("Connection: keep-alive\r\n")
            );
            c1.write_all(resp.as_bytes()).unwrap();
        }
        drop(c1);
        let (mut c2, _) = listener.accept().unwrap();
        srv_accepts.fetch_add(1, Ordering::SeqCst);
        let _ = c2.read(&mut buf).unwrap();
        c2.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
            .unwrap();
    });
    let url = url::Url::parse(&format!("http://{addr}/?token=t")).unwrap();
    let t = HttpDaemonTransport::new(DaemonEndpoint::from_url_and_person_key(&url, None).unwrap());
    for _ in 0..4 {
        assert_eq!(t.post_json("/api/voice/live/audio", "{}"), PostOutcome::Ok);
    }
    srv.join().unwrap();
    assert_eq!(accepts.load(Ordering::SeqCst), 2);
}

#[test]
fn http_daemon_transport_does_not_retry_timeout_on_reused_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let accepts = Arc::new(AtomicUsize::new(0));
    let reqs = Arc::new(AtomicUsize::new(0));
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let (srv_accepts, srv_reqs) = (Arc::clone(&accepts), Arc::clone(&reqs));
    let srv = std::thread::spawn(move || {
        let mut buf = [0u8; 2048];
        let (mut c1, _) = listener.accept().unwrap();
        srv_accepts.fetch_add(1, Ordering::SeqCst);
        assert!(c1.read(&mut buf).unwrap() > 0);
        srv_reqs.fetch_add(1, Ordering::SeqCst);
        c1.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
            .unwrap();
        assert!(c1.read(&mut buf).unwrap() > 0);
        srv_reqs.fetch_add(1, Ordering::SeqCst);
        let _ = done_rx.recv();
    });
    let url = url::Url::parse(&format!("http://{addr}/?token=t")).unwrap();
    let t = HttpDaemonTransport::new(DaemonEndpoint::from_url_and_person_key(&url, None).unwrap());
    assert_eq!(t.post_json("/api/voice/live/audio", "{}"), PostOutcome::Ok);
    assert_eq!(
        t.post_json("/api/voice/live/audio", "{}"),
        PostOutcome::TransientError
    );
    let _ = done_tx.send(());
    srv.join().unwrap();
    assert_eq!(accepts.load(Ordering::SeqCst), 1);
    assert_eq!(reqs.load(Ordering::SeqCst), 2);
}

#[test]
fn http_daemon_transport_drops_socket_on_malformed_headers_and_chunked_trailers() {
    let oversized_header = format!("HTTP/1.1 200 OK\r\nX-Pad: {}\r\n\r\n", "a".repeat(17_000));
    let oversized_trailer = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{{}}\r\n0\r\nX-Tr: {}\r\n\r\n",
        "b".repeat(4200)
    );
    let bad_responses: Vec<(&[u8], PostOutcome)> = vec![
        (
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nX-Truncated",
            PostOutcome::TransientError,
        ),
        (oversized_header.as_bytes(), PostOutcome::TransientError),
        (
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}XX0\r\n\r\n",
            PostOutcome::Ok,
        ),
        (
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\nX-Bad",
            PostOutcome::Ok,
        ),
        (oversized_trailer.as_bytes(), PostOutcome::Ok),
    ];
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let accepts = Arc::new(AtomicUsize::new(0));
    let srv_accepts = Arc::clone(&accepts);
    let srv_resps: Vec<Vec<u8>> = bad_responses.iter().map(|(b, _)| b.to_vec()).collect();
    let srv = std::thread::spawn(move || {
        let mut buf = [0u8; 2048];
        for resp in srv_resps {
            let (mut conn, _) = listener.accept().unwrap();
            srv_accepts.fetch_add(1, Ordering::SeqCst);
            let _ = conn.read(&mut buf);
            let _ = conn.write_all(&resp);
            drop(conn);
        }
        let (mut ok_conn, _) = listener.accept().unwrap();
        srv_accepts.fetch_add(1, Ordering::SeqCst);
        let _ = ok_conn.read(&mut buf);
        ok_conn
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
            .unwrap();
    });
    let url = url::Url::parse(&format!("http://{addr}/?token=t")).unwrap();
    let t = HttpDaemonTransport::new(DaemonEndpoint::from_url_and_person_key(&url, None).unwrap());
    for (_, expected) in &bad_responses {
        assert_eq!(t.post_json("/api/voice/live/audio", "{}"), *expected);
    }
    assert_eq!(t.post_json("/api/voice/live/audio", "{}"), PostOutcome::Ok);
    srv.join().unwrap();
    assert_eq!(accepts.load(Ordering::SeqCst), bad_responses.len() + 1);
}

#[test]
fn repeated_finish_turn_errors_trigger_fatal_stop() {
    use orbyn_voice::{FinalTranscript, PartialTranscript};

    struct FailingFinishStream(Arc<AtomicUsize>);
    impl AsrStream for FailingFinishStream {
        fn push_audio(
            &mut self,
            _samples: &[f32],
            _timestamp_ms: u64,
        ) -> VoiceResult<Option<PartialTranscript>> {
            Ok(None)
        }
        fn finish(&mut self) -> VoiceResult<FinalTranscript> {
            self.0.fetch_add(1, Ordering::AcqRel);
            Err(VoiceError::Asr("end-of-turn recognizer failure".into()))
        }
        fn cancel(&mut self) {}
    }

    struct FailingFinishEngine(Arc<AtomicUsize>);
    impl VoiceEngine for FailingFinishEngine {
        fn kind(&self) -> VoiceEngineKind {
            VoiceEngineKind::Fake
        }
        fn capabilities(&self) -> AsrCapabilities {
            FakeAsrBackend::with_transcript("").capabilities()
        }
        fn is_available(&self) -> bool {
            true
        }
        fn start_stream(&self, _sid: &str, _locale: &str) -> VoiceResult<Box<dyn AsrStream>> {
            Ok(Box::new(FailingFinishStream(Arc::clone(&self.0))))
        }
    }

    let mut samples = FakeAudioSource::silence_ms(64);
    for _ in 0..7 {
        samples.extend(FakeAudioSource::sine_wave_ms(440.0, 0.25, 160));
        samples.extend(FakeAudioSource::silence_ms(520));
    }
    let finish_calls = Arc::new(AtomicUsize::new(0));
    let engine = FailingFinishEngine(Arc::clone(&finish_calls));
    let first = engine.start_stream("lv-test", "en-US").unwrap();
    let transport = Arc::new(FakeTransport::default());
    let stopped = run_test(
        LiveTalkerProvider::LocalHybrid,
        samples,
        false,
        None,
        Arc::new(AtomicBool::new(false)),
        Some((Box::new(engine), first)),
        Arc::clone(&transport),
    );
    assert!(stopped);
    assert_eq!(finish_calls.load(Ordering::Acquire), 5);
    assert_eq!(transport.at("/api/voice/live/stop-session").len(), 1);
}

#[path = "live_capture_grace_tests.rs"]
mod grace_tests;
