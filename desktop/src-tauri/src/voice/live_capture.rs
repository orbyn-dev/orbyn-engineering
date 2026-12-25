//! In-app signed desktop live microphone capture & local ASR bridge for full-duplex Live Voice.
//! Runs mic capture inside signed `Orbyn Engineering.app` (never `orbynd`) so macOS hardened-runtime
//! `com.apple.security.device.audio-input` stays strictly on the main app bundle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use orbyn_contracts::LiveTalkerProvider;
use orbyn_voice::asr::os_native::{TaskRestartPolicy, is_recoverable_no_speech_error};
use orbyn_voice::{
    AdaptiveSpeechVad, AecMode, AsrStream, AudioSource, TURN_END_SILENCE_DEFAULT_MS, VadDetector,
    VadState, VoiceEngine, VoiceEngineKind, VoiceResult, clamp_turn_end_silence_ms,
    f32_to_pcm16_le, open_default_live_input, resample_mono, resolve_voice_engine,
};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub(super) use super::live_transport::{
    DaemonEndpoint, HttpDaemonTransport, LiveDaemonTransport, PostOutcome,
};
use super::types::{DesktopLiveCaptureOptions, DesktopLiveCaptureStartResult};
use super::worker::build_engine;
use super::{DesktopVoiceState, build_resolver};
use crate::desktop_coord::{AudioArbiter, AudioLease, AudioOwner};

/// Live microphone capture frame size: 512 samples at 16 kHz = 32 ms.
pub(super) const LIVE_MIC_FRAME_SAMPLES: usize = 512;
/// Post-VAD commit grace window: keeps `AsrStream` open if the user resumes speaking mid-thought.
pub(super) const TURN_RESUME_GRACE_MS: u64 = 350;
/// OpenAI Realtime WebSocket PCM16 ingress rate.
pub(super) const OPENAI_REALTIME_SAMPLE_RATE_HZ: u32 = 24_000;

/// RAII guard releasing the desktop `AudioOwner::LiveVoice` lease on normal exit or panic.
pub(super) struct LiveCaptureLeaseGuard(pub(super) Option<Box<dyn FnOnce() + Send>>);
impl Drop for LiveCaptureLeaseGuard {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

#[derive(Default)]
pub(super) struct StopSignal(AtomicBool, Mutex<bool>, Condvar);

impl StopSignal {
    fn stopped(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    fn signal(&self) {
        self.0.store(true, Ordering::Release);
        if let Ok(mut g) = self.1.lock() {
            *g = true;
            self.2.notify_all();
        }
    }

    fn wait_backoff(&self, cd: Duration, fast: bool) -> bool {
        if self.stopped() || fast || cd.is_zero() {
            return self.stopped();
        }
        let deadline = Instant::now() + cd;
        if let Ok(mut g) = self.1.lock() {
            while !*g && !self.stopped() {
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    break;
                }
                match self.2.wait_timeout(g, rem) {
                    Ok((ng, r)) if !r.timed_out() => g = ng,
                    _ => break,
                }
            }
        }
        self.stopped()
    }
}

pub(super) struct ActiveLiveCapture {
    pub(super) stop: Arc<StopSignal>,
    pub(super) muted: Arc<AtomicBool>,
    pub(super) assistant_speaking: Arc<AtomicBool>,
    pub(super) worker: Option<std::thread::JoinHandle<()>>,
}

fn finish_capture(mut a: ActiveLiveCapture, join: bool) {
    a.assistant_speaking.store(false, Ordering::Release);
    a.stop.signal();
    if join && let Some(h) = a.worker.take() {
        let _ = h.join();
    }
}

#[derive(Default)]
pub(super) struct LiveCaptureRuntime(Mutex<Option<ActiveLiveCapture>>);

impl LiveCaptureRuntime {
    pub(super) fn set_muted(&self, muted: bool) -> bool {
        let g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.as_ref().is_some_and(|a| {
            a.muted.store(muted, Ordering::Release);
            if muted {
                a.assistant_speaking.store(false, Ordering::Release);
            }
            muted
        })
    }

    pub(super) fn set_speaking(&self, speaking: bool) -> bool {
        let g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.as_ref().is_some_and(|a| {
            let effective = speaking && !a.muted.load(Ordering::Acquire);
            a.assistant_speaking.store(effective, Ordering::Release);
            effective
        })
    }

    pub(super) fn stop(&self, join: bool) -> bool {
        let Some(a) = self.0.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return false;
        };
        finish_capture(a, join);
        true
    }

    /// Installs a new live capture only while `lease` is still current on `arbiter`, preventing
    /// concurrent dual-mic open races with Dictation `voice_start`.
    pub(super) fn install_checked(
        &self,
        arbiter: Option<&AudioArbiter>,
        lease: Option<&AudioLease>,
        spawn: impl FnOnce() -> Result<ActiveLiveCapture, String>,
    ) -> Result<(), String> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let (Some(arb), Some(expected)) = (arbiter, lease)
            && !arb.is_current(expected)
        {
            return Err("Live voice capture was preempted by another audio session.".into());
        }
        let next = spawn()?;
        if let Some(old) = guard.replace(next) {
            drop(guard);
            finish_capture(old, true);
        }
        Ok(())
    }
}

fn normalize_locale(raw: Option<&str>) -> String {
    let t = raw.map(str::trim).unwrap_or("");
    if t.is_empty() || t.eq_ignore_ascii_case("auto") {
        return "en-US".into();
    }
    "en:en-US vi:vi-VN ja:ja-JP es:es-ES fr:fr-FR de:de-DE ko:ko-KR zh:zh-CN"
        .split(' ')
        .find_map(|p| {
            p.split_once(':')
                .filter(|(k, _)| k.eq_ignore_ascii_case(t))
                .map(|(_, v)| v)
        })
        .unwrap_or(t)
        .into()
}

pub(super) struct LiveCaptureLoopParams {
    pub session_id: String,
    pub provider: LiveTalkerProvider,
    pub locale: String,
    pub turn_end_silence_ms: u32,
    pub grace_ms: u64,
    pub source: Box<dyn AudioSource>,
    pub asr: Option<(Box<dyn VoiceEngine>, Box<dyn AsrStream>)>,
    pub transport: Arc<dyn LiveDaemonTransport>,
    pub stop: Arc<StopSignal>,
    pub muted: Arc<AtomicBool>,
    pub assistant_speaking: Arc<AtomicBool>,
    pub fast_for_test: bool,
}

fn error_cooldown(policy: &mut TaskRestartPolicy, msg: &str) -> Option<Duration> {
    if is_recoverable_no_speech_error(msg) {
        Some(policy.on_no_speech())
    } else {
        policy.on_transient_failure(msg).ok()
    }
}

fn commit_turn_and_reopen(
    stream: &mut Option<Box<dyn AsrStream>>,
    eng: Option<&dyn VoiceEngine>,
    p: &LiveCaptureLoopParams,
    policy: &mut TaskRestartPolicy,
    fatal: &mut bool,
) -> bool {
    let cd = match finish_turn(stream, p.transport.as_ref()) {
        Ok(Some(PostOutcome::Ok)) => {
            policy.on_progress();
            Duration::ZERO
        }
        Ok(Some(PostOutcome::SessionEnded)) => return false,
        Ok(Some(PostOutcome::TransientError) | None) => Duration::ZERO,
        Err(err) => {
            let msg = err.to_string();
            tracing::warn!(target: "voice::live_capture", error = %msg, "ASR finish failed");
            let Some(w) = error_cooldown(policy, &msg) else {
                *fatal = true;
                return false;
            };
            w
        }
    };
    *stream = reopen_asr(eng, p, policy, cd);
    *fatal = stream.is_none() && !p.stop.stopped();
    stream.is_some()
}

fn finish_turn(
    stream: &mut Option<Box<dyn AsrStream>>,
    transport: &dyn LiveDaemonTransport,
) -> VoiceResult<Option<PostOutcome>> {
    let Some(mut active) = stream.take() else {
        return Ok(None);
    };
    let ftx = active.finish()?;
    let text = ftx.text.trim();
    Ok((!text.is_empty()).then(|| {
        let body = json!({ "text": text, "is_final": true }).to_string();
        transport.post_json("/api/voice/live/transcript", &body)
    }))
}

pub(super) fn run_live_capture_loop(mut p: LiveCaptureLoopParams) {
    let hw_aec = p.source.has_hardware_aec();
    let aec = if hw_aec {
        AecMode::HardwareVoiceProcessing
    } else {
        AecMode::SoftwareAdaptive
    };
    let barge_req: u32 = if hw_aec { 1 } else { 2 };
    let throttle = if p.fast_for_test {
        Duration::ZERO
    } else {
        Duration::from_millis(120)
    };
    let mut vad = AdaptiveSpeechVad::with_turn_end_silence(
        0.025,
        clamp_turn_end_silence_ms(p.turn_end_silence_ms),
    );
    let (mut speech_seen, mut barge_sent, mut was_muted) = (false, false, false);
    let (mut speech_frames, mut last_partial, mut last_at) = (0u32, String::new(), None::<Instant>);
    let mut pending_commit_since: Option<u64> = None;
    let mut policy = TaskRestartPolicy::default();
    let (asr_eng, mut stream) = p
        .asr
        .take()
        .map_or((None, None), |(e, s)| (Some(e), Some(s)));
    let ended =
        |path, v: Value| p.transport.post_json(path, &v.to_string()) == PostOutcome::SessionEnded;
    let mut fatal = false;

    while !p.stop.stopped() {
        let Ok(Some(frame)) = p.source.read_chunk(LIVE_MIC_FRAME_SAMPLES) else {
            break;
        };
        if p.stop.stopped() {
            break;
        }
        if p.muted.load(Ordering::Acquire) {
            if !was_muted {
                vad.reset();
                p.assistant_speaking.store(false, Ordering::Release);
                (speech_seen, speech_frames, barge_sent, was_muted) = (false, 0, false, true);
                pending_commit_since = None;
                last_partial.clear();
                last_at = None;
                if let Some(mut s) = stream.take() {
                    s.cancel();
                }
            }
            continue;
        }
        if was_muted {
            was_muted = false;
            if p.provider == LiveTalkerProvider::LocalHybrid && stream.is_none() {
                stream = reopen_asr(asr_eng.as_deref(), &p, &mut policy, Duration::ZERO);
                if stream.is_none() {
                    fatal = !p.stop.stopped();
                    break;
                }
            }
        }
        if frame.samples.is_empty() {
            continue;
        }

        let dec = vad.process_frame(&frame.samples, frame.timestamp_ms);
        let speaking = p.assistant_speaking.load(Ordering::Acquire);
        let (aec_speech, _, _) = vad.classify_speech_with_aec(&frame.samples, speaking, aec);
        let human_speech = if speaking {
            aec_speech
        } else {
            dec.state == VadState::Speech
        };
        speech_seen |= human_speech;
        if speaking {
            if aec_speech {
                speech_frames = speech_frames.saturating_add(1);
                if !barge_sent && speech_frames >= barge_req {
                    barge_sent = true;
                    p.assistant_speaking.store(false, Ordering::Release);
                    if ended("/api/voice/live/interrupt", json!({})) {
                        break;
                    }
                }
            } else {
                speech_frames = 0;
            }
        } else {
            speech_frames = 0;
            barge_sent = false;
        }

        if p.provider != LiveTalkerProvider::LocalHybrid {
            let rate = frame.sample_rate_hz;
            let (pcm16, out_rate_hz) = if p.provider == LiveTalkerProvider::OpenAiRealtime
                && rate != OPENAI_REALTIME_SAMPLE_RATE_HZ
            {
                let resampled = resample_mono(&frame.samples, rate, OPENAI_REALTIME_SAMPLE_RATE_HZ);
                (f32_to_pcm16_le(&resampled), OPENAI_REALTIME_SAMPLE_RATE_HZ)
            } else {
                (f32_to_pcm16_le(&frame.samples), rate)
            };
            if pcm16.is_empty() {
                continue;
            }
            let b64 = BASE64_STANDARD.encode(pcm16);
            let body = json!({ "pcm16_base64": b64, "sample_rate_hz": out_rate_hz });
            if ended("/api/voice/live/audio", body) {
                break;
            }
            if dec.speech_ended {
                (speech_seen, speech_frames, barge_sent) = (false, 0, false);
                vad.reset();
            }
            continue;
        }

        if let Some(since) = pending_commit_since {
            if frame.timestamp_ms.saturating_sub(since) >= p.grace_ms {
                pending_commit_since = None;
                (speech_seen, speech_frames, barge_sent) = (human_speech, 0, false);
                if !human_speech {
                    vad.reset();
                }
                last_partial.clear();
                last_at = None;
                let eng = asr_eng.as_deref();
                if !commit_turn_and_reopen(&mut stream, eng, &p, &mut policy, &mut fatal) {
                    break;
                }
            } else if human_speech {
                pending_commit_since = None;
                tracing::debug!(target: "voice::live_capture", "TurnResumed within grace window");
            }
        }

        if let Some(active) = stream.as_mut() {
            match active.push_audio(&frame.samples, frame.timestamp_ms) {
                Ok(Some(partial)) => {
                    policy.on_progress();
                    let text = partial.text.trim();
                    let due = !last_at.is_some_and(|t| t.elapsed() < throttle);
                    if !text.is_empty() && text != last_partial && due {
                        let body = json!({ "text": text, "is_final": false });
                        if ended("/api/voice/live/transcript", body) {
                            break;
                        }
                        last_partial = text.into();
                        last_at = Some(Instant::now());
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    if let Some(mut failed) = stream.take() {
                        failed.cancel();
                    }
                    pending_commit_since = None;
                    speech_seen = false;
                    vad.reset();
                    last_partial.clear();
                    last_at = None;
                    let Some(cd) = error_cooldown(&mut policy, &err.to_string()) else {
                        fatal = true;
                        break;
                    };
                    stream = reopen_asr(asr_eng.as_deref(), &p, &mut policy, cd);
                    if stream.is_none() {
                        fatal = !p.stop.stopped();
                        break;
                    }
                    continue;
                }
            }
        }

        if dec.speech_ended && speech_seen && pending_commit_since.is_none() {
            if p.grace_ms == 0 {
                (speech_seen, speech_frames, barge_sent) = (false, 0, false);
                vad.reset();
                last_partial.clear();
                last_at = None;
                let eng = asr_eng.as_deref();
                if !commit_turn_and_reopen(&mut stream, eng, &p, &mut policy, &mut fatal) {
                    break;
                }
            } else {
                pending_commit_since = Some(frame.timestamp_ms);
            }
        }
    }

    if fatal {
        if let Some(mut active) = stream.take() {
            active.cancel();
        }
        let _ = p.transport.post_json("/api/voice/live/stop", "{}");
    } else if p.provider == LiveTalkerProvider::LocalHybrid
        && !p.stop.stopped()
        && !p.muted.load(Ordering::Acquire)
        && speech_seen
    {
        if let Err(err) = finish_turn(&mut stream, p.transport.as_ref()) {
            tracing::warn!(
                target: "voice::live_capture",
                error = %err,
                "ASR stream finish failed on capture exit"
            );
        }
    } else if let Some(mut active) = stream.take() {
        active.cancel();
    }
    p.source.stop();
}

fn reopen_asr(
    engine: Option<&dyn VoiceEngine>,
    p: &LiveCaptureLoopParams,
    policy: &mut TaskRestartPolicy,
    initial_wait: Duration,
) -> Option<Box<dyn AsrStream>> {
    let eng = engine?;
    if p.stop.wait_backoff(initial_wait, p.fast_for_test) {
        return None;
    }
    while !p.stop.stopped() {
        match eng.start_stream(&p.session_id, &p.locale) {
            Ok(s) => return Some(s),
            Err(err) => {
                let cd = policy.on_transient_failure(&err.to_string()).ok()?;
                if p.stop.wait_backoff(cd, p.fast_for_test) {
                    return None;
                }
            }
        }
    }
    None
}

pub(super) fn start_live_capture_blocking(
    app: AppHandle,
    options: DesktopLiveCaptureOptions,
) -> Result<DesktopLiveCaptureStartResult, String> {
    let session_id = options.session_id.trim().to_owned();
    if session_id.is_empty() {
        return Err("Live voice session_id is required.".into());
    }
    let endpoint = DaemonEndpoint::from_app(&app)?;
    let voice_state = app.state::<DesktopVoiceState>();
    let arbiter = app.try_state::<AudioArbiter>();
    let _ = voice_state.cancel_session(arbiter.as_deref());
    let _ = voice_state.live_capture.stop(true);

    let (lease_check, lease_guard) = match arbiter.as_deref() {
        Some(arb) => {
            let owner = AudioOwner::LiveVoice {
                session_id: session_id.clone(),
            };
            let lease = arb.acquire_lease(owner).lease;
            let check = lease.clone();
            let app_drop = app.clone();
            let guard = LiveCaptureLeaseGuard(Some(Box::new(move || {
                if let Some(a) = app_drop.try_state::<AudioArbiter>() {
                    a.release_lease(&lease);
                }
            })));
            (Some(check), Some(guard))
        }
        None => (None, None),
    };

    let locale = normalize_locale(options.locale.as_deref());
    let turn_end_silence_ms = options
        .turn_end_silence_ms
        .map_or(TURN_END_SILENCE_DEFAULT_MS, clamp_turn_end_silence_ms);
    let asr = if options.provider == LiveTalkerProvider::LocalHybrid {
        let res_dir = app.path().resource_dir().ok();
        let resolver = build_resolver(None, res_dir.as_deref());
        let kind = options.engine.unwrap_or(VoiceEngineKind::OsNative);
        let res = resolve_voice_engine(kind, &locale, &resolver, res_dir.as_deref());
        if !res.ready {
            return Err(res
                .error
                .unwrap_or_else(|| "No speech recognition engine is ready.".into()));
        }
        if res.engine == VoiceEngineKind::Fake {
            return Err("The test recognizer cannot capture live speech.".into());
        }
        let eng = build_engine(res.engine, resolver, res_dir)?;
        let st = eng
            .start_stream(&session_id, &locale)
            .map_err(|e| format!("Speech recognition unavailable: {e}"))?;
        Some((eng, st))
    } else {
        None
    };

    if let (Some(arb), Some(expected)) = (arbiter.as_deref(), lease_check.as_ref())
        && !arb.is_current(expected)
    {
        return Err("Live voice capture was preempted by another audio session.".into());
    }

    let source =
        open_default_live_input().map_err(|e| format!("Live microphone unavailable: {e}"))?;
    let hardware_aec = source.has_hardware_aec();
    let stop = Arc::new(StopSignal::default());
    let muted = Arc::new(AtomicBool::new(false));
    let assistant_speaking = Arc::new(AtomicBool::new(false));
    let mut source_slot = Some(source);
    let mut lease_slot = lease_guard;
    let params_sid = session_id.clone();

    let installed =
        voice_state
            .live_capture
            .install_checked(arbiter.as_deref(), lease_check.as_ref(), || {
                let source = source_slot.take().ok_or("Live microphone missing.")?;
                let guard = lease_slot.take();
                let params = LiveCaptureLoopParams {
                    session_id: params_sid,
                    provider: options.provider,
                    locale,
                    turn_end_silence_ms,
                    grace_ms: TURN_RESUME_GRACE_MS,
                    source,
                    asr,
                    transport: Arc::new(HttpDaemonTransport::new(endpoint)),
                    stop: Arc::clone(&stop),
                    muted: Arc::clone(&muted),
                    assistant_speaking: Arc::clone(&assistant_speaking),
                    fast_for_test: false,
                };
                let worker = std::thread::Builder::new()
                    .name("orbyn-live-voice-capture".into())
                    .spawn(move || {
                        let _lease = guard;
                        run_live_capture_loop(params);
                    })
                    .map_err(|e| format!("Failed to start live voice capture thread: {e}"))?;
                Ok(ActiveLiveCapture {
                    stop,
                    muted,
                    assistant_speaking,
                    worker: Some(worker),
                })
            });
    if let Err(err) = installed {
        if let Some(mut s) = source_slot.take() {
            s.stop();
        }
        return Err(err);
    }

    Ok(DesktopLiveCaptureStartResult {
        active: true,
        session_id,
        hardware_aec,
    })
}
