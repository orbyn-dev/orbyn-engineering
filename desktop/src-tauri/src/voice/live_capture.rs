//! In-app signed desktop live microphone capture & local ASR bridge for full-duplex Live Voice.
//! Runs mic capture inside signed `Orbyn Engineering.app` (never `orbynd`) so macOS hardened-runtime
//! `com.apple.security.device.audio-input` stays strictly on the main app bundle.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use orbyn_contracts::LiveTalkerProvider;
use orbyn_voice::asr::os_native::{TaskRestartPolicy, is_recoverable_no_speech_error};
use orbyn_voice::{
    AdaptiveBargeInGate, AdaptiveSpeechVad, AecMode, AsrStream, AudioSource, BargeInAction,
    LiveTurnEagerness, TURN_END_SILENCE_DEFAULT_MS, VadDetector, VoiceEngine, VoiceEngineKind,
    VoiceResult, clamp_turn_end_silence_ms, f32_to_pcm16_le, open_default_live_input,
    resample_mono, resolve_voice_engine,
};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

pub(super) use super::live_transport::{
    DaemonEndpoint, HttpDaemonTransport, LiveDaemonTransport, PostOutcome,
};
use super::turn_engine::{LiveTurnEngine, TurnBuf};
pub(super) use super::types::{ActiveLiveCapture, LiveCaptureRuntime};
use super::types::{DesktopLiveCaptureOptions, DesktopLiveCaptureStartResult};
use super::worker::build_engine;
use super::{DesktopVoiceState, build_resolver};
use crate::desktop_coord::{AudioArbiter, AudioOwner};

/// Live microphone capture frame size: 512 samples at 16 kHz = 32 ms.
pub(super) const LIVE_MIC_FRAME_SAMPLES: usize = 512;
/// Default live post-EOT grace window: `0` because `HeuristicTurnDetector` owns dynamic `[400..2500 ms]` hold-open.
pub(super) const DEFAULT_LIVE_GRACE_MS: u64 = 0;
/// Explicit grace window preserved for callers/tests opting into extra post-VAD resume grace.
#[cfg(test)]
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

    pub(super) fn signal(&self) {
        self.signal_once();
    }

    pub(super) fn signal_once(&self) -> bool {
        if self.0.swap(true, Ordering::AcqRel) {
            return false;
        }
        if let Ok(mut g) = self.1.lock() {
            *g = true;
            self.2.notify_all();
        }
        true
    }

    pub(super) fn wait_backoff(&self, cd: Duration, fast: bool) -> bool {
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
    pub turn_eagerness: LiveTurnEagerness,
    pub grace_ms: u64,
    pub source: Box<dyn AudioSource>,
    pub asr: Option<(Box<dyn VoiceEngine>, Box<dyn AsrStream>)>,
    pub transport: Arc<dyn LiveDaemonTransport>,
    pub stop: Arc<StopSignal>,
    pub muted: Arc<AtomicBool>,
    pub assistant_speaking: Arc<AtomicBool>,
    pub app_resources_dir: Option<PathBuf>,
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
    let cd = match finish_turn(stream, p.transport.as_ref(), &p.session_id) {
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
    reopen_stream(stream, eng, p, policy, cd, fatal)
}

fn finish_turn(
    stream: &mut Option<Box<dyn AsrStream>>,
    transport: &dyn LiveDaemonTransport,
    session_id: &str,
) -> VoiceResult<Option<PostOutcome>> {
    let Some(mut active) = stream.take() else {
        return Ok(None);
    };
    let ftx = active.finish()?;
    let text = ftx.text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    transport.send_final(session_id, text).map(Some)
}

fn apply_barge_action(
    act: BargeInAction,
    speaking: &AtomicBool,
    tx: &dyn LiveDaemonTransport,
) -> bool {
    let path = match act {
        BargeInAction::None => return false,
        BargeInAction::PauseTtsTentative => "/api/voice/live/tts-pause",
        BargeInAction::ResumeTtsFalseInterrupt => "/api/voice/live/tts-resume",
        BargeInAction::ConfirmInterrupt | BargeInAction::StopNow => {
            speaking.store(false, Ordering::Release);
            "/api/voice/live/interrupt"
        }
    };
    tx.post_json(path, "{}") == PostOutcome::SessionEnded
}

pub(super) fn run_live_capture_loop(mut p: LiveCaptureLoopParams) {
    let aec = if p.source.has_hardware_aec() {
        AecMode::HardwareVoiceProcessing
    } else {
        AecMode::SoftwareAdaptive
    };
    let throttle = if p.fast_for_test {
        Duration::ZERO
    } else {
        Duration::from_millis(120)
    };
    let base_ms = clamp_turn_end_silence_ms(p.turn_end_silence_ms);
    let mut turn_engine =
        LiveTurnEngine::for_live_loop(p.fast_for_test, p.app_resources_dir.clone());
    let mut gate = AdaptiveBargeInGate::default();
    let mut vad = AdaptiveSpeechVad::with_turn_end_silence(0.025, base_ms);
    let (mut was_muted, mut fatal) = (false, false);
    let mut tb = TurnBuf::default();
    let mut policy = TaskRestartPolicy::default();
    let (asr_eng, mut stream) = p
        .asr
        .take()
        .map_or((None, None), |(e, s)| (Some(e), Some(s)));
    let ended =
        |path, v: Value| p.transport.post_json(path, &v.to_string()) == PostOutcome::SessionEnded;

    let mut input = super::types::LiveInputWatchdog::default();
    while !p.stop.stopped() {
        let Ok(Some(frame)) = p.source.read_chunk(LIVE_MIC_FRAME_SAMPLES) else {
            fatal = true;
            break;
        };
        if p.stop.stopped() {
            break;
        }
        if input.stalled(frame.samples.is_empty(), Instant::now()) {
            fatal = true;
            break;
        }
        if p.muted.load(Ordering::Acquire) {
            if !was_muted {
                was_muted = true;
                let resume_on_mute = gate.is_tentatively_paused();
                gate.reset();
                p.assistant_speaking.store(false, Ordering::Release);
                tb.clear(&mut vad, &mut turn_engine, false);
                if let Some(mut s) = stream.take() {
                    s.cancel();
                }
                if resume_on_mute
                    && p.transport.post_json("/api/voice/live/tts-resume", "{}")
                        == PostOutcome::SessionEnded
                {
                    break;
                }
            }
            continue;
        }
        if was_muted {
            was_muted = false;
            if p.provider == LiveTalkerProvider::LocalHybrid
                && stream.is_none()
                && !reopen_stream(
                    &mut stream,
                    asr_eng.as_deref(),
                    &p,
                    &mut policy,
                    Duration::ZERO,
                    &mut fatal,
                )
            {
                break;
            }
        }
        if frame.samples.is_empty() {
            continue;
        }

        let dec = vad.process_frame(&frame.samples, frame.timestamp_ms);
        let speaking = p.assistant_speaking.load(Ordering::Acquire);
        let (aec_speech, _, _) = vad.classify_speech_with_aec(&frame.samples, speaking, aec);
        let frame_ms =
            ((frame.samples.len() as u64) * 1_000) / u64::from(frame.sample_rate_hz.max(1));
        tb.0 |= aec_speech;
        // A tentative pause reports Listening, but the gate still owes a resume or interrupt.
        if speaking || gate.is_tentatively_paused() {
            let act = gate.on_audio_frame(aec_speech, frame.timestamp_ms, frame_ms, &tb.2);
            if apply_barge_action(act, &p.assistant_speaking, p.transport.as_ref()) {
                break;
            }
            if act == BargeInAction::ResumeTtsFalseInterrupt {
                tb.clear(&mut vad, &mut turn_engine, false);
                if p.provider == LiveTalkerProvider::LocalHybrid {
                    if let Some(mut s) = stream.take() {
                        s.cancel();
                    }
                    if !reopen_stream(
                        &mut stream,
                        asr_eng.as_deref(),
                        &p,
                        &mut policy,
                        Duration::ZERO,
                        &mut fatal,
                    ) {
                        break;
                    }
                }
            }
        } else {
            gate.reset();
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
            let body = json!({ "session_id": p.session_id, "pcm16_base64": BASE64_STANDARD.encode(pcm16), "sample_rate_hz": out_rate_hz });
            if ended("/api/voice/live/audio", body) {
                break;
            }
            if dec.speech_ended {
                tb.0 = false;
                vad.reset();
            }
            continue;
        }

        if let Some(since) = tb.1 {
            if frame.timestamp_ms.saturating_sub(since) >= p.grace_ms {
                tb.clear(&mut vad, &mut turn_engine, aec_speech);
                if !commit_turn_and_reopen(
                    &mut stream,
                    asr_eng.as_deref(),
                    &p,
                    &mut policy,
                    &mut fatal,
                ) {
                    break;
                }
            } else if aec_speech {
                tb.1 = None;
            }
        }

        if aec_speech {
            turn_engine.on_speech();
        }
        turn_engine.push_audio(&frame.samples);
        if let Some(active) = stream.as_mut() {
            match active.push_audio(&frame.samples, frame.timestamp_ms) {
                Ok(Some(partial)) => {
                    policy.on_progress();
                    let text = partial.text.trim();
                    if !text.is_empty() {
                        tb.2 = text.into();
                        if (p.assistant_speaking.load(Ordering::Acquire)
                            || gate.is_tentatively_paused())
                            && apply_barge_action(
                                gate.on_partial_transcript(text),
                                &p.assistant_speaking,
                                p.transport.as_ref(),
                            )
                        {
                            break;
                        }
                        if text != tb.3 && !tb.4.is_some_and(|t| t.elapsed() < throttle) {
                            let body = json!({ "text": text, "is_final": false, "session_id": p.session_id });
                            if ended("/api/voice/live/transcript", body) {
                                break;
                            }
                            tb.3 = text.into();
                            tb.4 = Some(Instant::now());
                        }
                    }
                }
                Ok(None) => {}
                Err(err) => {
                    if let Some(mut failed) = stream.take() {
                        failed.cancel();
                    }
                    tb.clear(&mut vad, &mut turn_engine, false);
                    let Some(cd) = error_cooldown(&mut policy, &err.to_string()) else {
                        fatal = true;
                        break;
                    };
                    let ok = reopen_stream(
                        &mut stream,
                        asr_eng.as_deref(),
                        &p,
                        &mut policy,
                        cd,
                        &mut fatal,
                    );
                    if !ok {
                        break;
                    }
                }
            }
        }

        if !aec_speech
            && tb.0
            && tb.1.is_none()
            && !gate.is_tentatively_paused()
            && turn_engine.is_finished(
                &tb.2,
                dec.silence_ms,
                p.turn_eagerness,
                base_ms,
                dec.energy_slope,
            )
        {
            if p.grace_ms == 0 {
                tb.clear(&mut vad, &mut turn_engine, false);
                if !commit_turn_and_reopen(
                    &mut stream,
                    asr_eng.as_deref(),
                    &p,
                    &mut policy,
                    &mut fatal,
                ) {
                    break;
                }
            } else {
                tb.1 = Some(frame.timestamp_ms);
            }
        }
    }

    // A failed input may leave an incomplete phrase. Cancel before IPC.
    p.source.stop();
    if let Some(mut active) = stream.take() {
        active.cancel();
    }
    if fatal && p.stop.signal_once() {
        p.transport.stop_session(&p.session_id);
    }
}

fn reopen_stream(
    stream: &mut Option<Box<dyn AsrStream>>,
    engine: Option<&dyn VoiceEngine>,
    p: &LiveCaptureLoopParams,
    policy: &mut TaskRestartPolicy,
    wait: Duration,
    fatal: &mut bool,
) -> bool {
    *stream = (|| {
        let eng = engine?;
        if p.stop.wait_backoff(wait, p.fast_for_test) {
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
    })();
    *fatal = stream.is_none() && !p.stop.stopped();
    stream.is_some()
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
    let turn_eagerness = options.turn_eagerness.unwrap_or_default();
    let res_dir = app.path().resource_dir().ok();
    let asr = if options.provider == LiveTalkerProvider::LocalHybrid {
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
        let eng = build_engine(res.engine, resolver, res_dir.clone())?;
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
    let installed =
        voice_state
            .live_capture
            .install_checked(arbiter.as_deref(), lease_check.as_ref(), || {
                let monitor = super::types::SessionMonitor::start(
                    endpoint.clone(),
                    session_id.clone(),
                    stop.clone(),
                )?;
                let params = LiveCaptureLoopParams {
                    session_id: session_id.clone(),
                    provider: options.provider,
                    locale,
                    turn_end_silence_ms,
                    turn_eagerness,
                    grace_ms: DEFAULT_LIVE_GRACE_MS,
                    source: source_slot.take().ok_or("Live microphone missing.")?,
                    asr,
                    transport: Arc::new(HttpDaemonTransport::new(endpoint)),
                    stop: Arc::clone(&stop),
                    muted: Arc::clone(&muted),
                    assistant_speaking: Arc::clone(&assistant_speaking),
                    app_resources_dir: res_dir,
                    fast_for_test: false,
                };
                let worker = std::thread::Builder::new()
                    .name("orbyn-live-voice-capture".into())
                    .spawn(move || {
                        let _lease = lease_guard;
                        let _monitor = monitor;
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
