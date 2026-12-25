//! In-process macOS `SFSpeechRecognizer` FFI bridge (`src/asr/macos_speech_bridge.m`).

use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::ptr::NonNull;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::asr::AsrStream;
use crate::asr::macos_speech_analyzer::{self, MacosSpeechBackendKind};
use crate::asr::os_native::{
    OsNativeBridgeEvent, TaskRestartPolicy, TranscriptAccumulator, is_recoverable_no_speech_error,
};
use crate::error::{VoiceError, VoiceResult};
use crate::types::{FinalTranscript, PartialTranscript, TARGET_SAMPLE_RATE_HZ, VoiceEngineKind};

const SPEECH_FRAMEWORK_PATH: &str = "/System/Library/Frameworks/Speech.framework";
const FINISH_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_COOLDOWN_PCM_SAMPLES: usize = 8_000; // <= 500 ms at 16 kHz mono
const SPEECH_WAKE_RMS: f32 = 0.015;
const ERR_BUF_LEN: usize = 512;

const EVENT_PARTIAL: i32 = 0;
const EVENT_FINAL: i32 = 1;
const EVENT_ERROR: i32 = 2;
const EVENT_NO_SPEECH: i32 = 3;
const EVENT_RETRY: i32 = 4;

type SpeechCallback = unsafe extern "C" fn(kind: i32, text: *const c_char, ctx: *mut c_void);

unsafe extern "C" {
    fn orbyn_macos_speech_availability(
        locale_utf8: *const c_char,
        err_buf: *mut c_char,
        err_len: usize,
    ) -> i32;
    fn orbyn_macos_speech_start(
        locale_utf8: *const c_char,
        cb: SpeechCallback,
        ctx: *mut c_void,
        err_buf: *mut c_char,
        err_len: usize,
    ) -> *mut c_void;
    fn orbyn_macos_speech_push_pcm16(
        handle: *mut c_void,
        samples: *const i16,
        count: usize,
    ) -> bool;
    fn orbyn_macos_speech_end_audio(handle: *mut c_void);
    fn orbyn_macos_speech_cancel(handle: *mut c_void);
    fn orbyn_macos_speech_destroy(handle: *mut c_void);
}

struct CallbackContext {
    tx: Sender<OsNativeBridgeEvent>,
}

unsafe extern "C" fn speech_event_trampoline(kind: i32, text: *const c_char, ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    // SAFETY: `ctx` is a valid `Box<CallbackContext>` pointer for the entire time the ObjC
    // session holds it; `orbyn_macos_speech_destroy` detaches under its lock before Rust drops it.
    let context = unsafe { &*(ctx as *const CallbackContext) };
    let message = if text.is_null() {
        String::new()
    } else {
        // SAFETY: ObjC bridge passes a valid NUL-terminated UTF-8 C string.
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    };

    let event = match kind {
        EVENT_PARTIAL => OsNativeBridgeEvent::Partial { text: message },
        EVENT_FINAL => OsNativeBridgeEvent::Final { text: message },
        EVENT_ERROR => OsNativeBridgeEvent::Error { message },
        EVENT_NO_SPEECH => OsNativeBridgeEvent::NoSpeech,
        EVENT_RETRY => OsNativeBridgeEvent::Retry { message },
        _ => return,
    };
    let _ = context.tx.send(event);
}

fn c_err_string(buf: &[c_char]) -> String {
    // SAFETY: `buf` is zero-initialized and NUL-terminated by the ObjC bridge.
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .trim()
        .to_owned()
}

pub(super) fn f32_to_pcm16_samples(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&sample| (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16)
        .collect()
}

pub(super) fn has_speech_framework() -> bool {
    Path::new(SPEECH_FRAMEWORK_PATH).exists()
}

pub(super) fn active_backend_name(locale: &str) -> &'static str {
    macos_speech_analyzer::active_backend_name(locale)
}

pub(super) fn availability_error(locale: &str) -> Option<String> {
    let unavail = |detail: String| {
        Some(
            VoiceError::RuntimeUnavailable {
                engine: VoiceEngineKind::OsNative.to_string(),
                detail,
            }
            .to_string(),
        )
    };
    if !has_speech_framework() {
        return unavail("macOS Speech.framework was not found on this system".into());
    }
    if macos_speech_analyzer::is_available(locale) {
        return None;
    }
    let Ok(c_locale) = CString::new(locale) else {
        return unavail(format!(
            "invalid locale '{locale}' contains an interior NUL byte"
        ));
    };
    let mut err_buf = [0 as c_char; ERR_BUF_LEN];
    let code = unsafe {
        orbyn_macos_speech_availability(c_locale.as_ptr(), err_buf.as_mut_ptr(), err_buf.len())
    };
    if code == 0 {
        return None;
    }
    let detail = c_err_string(&err_buf);
    unavail(if detail.is_empty() {
        format!("macOS SFSpeechRecognizer is unavailable (status {code})")
    } else {
        detail
    })
}

pub(super) struct OsNativeStream {
    session_id: String,
    locale: String,
    backend: MacosSpeechBackendKind,
    sequence: u64,
    last_timestamp_ms: u64,
    accumulator: TranscriptAccumulator,
    restart_policy: TaskRestartPolicy,
    bridge_error: Option<String>,
    cancelled: bool,
    restart_after: Option<Instant>,
    wake_on_speech: bool,
    cooldown_pcm: VecDeque<i16>,
    handle: Option<NonNull<c_void>>,
    cb_ctx: Option<NonNull<CallbackContext>>,
    rx: Receiver<OsNativeBridgeEvent>,
}

// SAFETY: The ObjC `OrbynMacosSpeechSession` synchronizes callback detachment with `NSLock`,
// and `OsNativeStream` owns the unique handle and `CallbackContext` pointer exclusively.
unsafe impl Send for OsNativeStream {}

impl OsNativeStream {
    pub(super) fn active_backend_name(&self) -> &'static str {
        self.backend.as_str()
    }

    pub(super) fn spawn(session_id: &str, locale: &str) -> VoiceResult<Self> {
        let c_locale = CString::new(locale)
            .map_err(|_| VoiceError::Asr(format!("invalid locale '{locale}'")))?;
        let (tx, rx) = mpsc::channel();
        let cb_ctx_raw = Box::into_raw(Box::new(CallbackContext { tx }));
        let (backend, handle) = if let Some(h) = macos_speech_analyzer::try_start_preferred(
            locale,
            TARGET_SAMPLE_RATE_HZ,
            speech_event_trampoline,
            cb_ctx_raw as *mut c_void,
        ) {
            (MacosSpeechBackendKind::SpeechAnalyzer, h)
        } else {
            let mut err_buf = [0 as c_char; ERR_BUF_LEN];
            let raw = unsafe {
                orbyn_macos_speech_start(
                    c_locale.as_ptr(),
                    speech_event_trampoline,
                    cb_ctx_raw as *mut c_void,
                    err_buf.as_mut_ptr(),
                    err_buf.len(),
                )
            };
            let Some(h) = NonNull::new(raw) else {
                unsafe { drop(Box::from_raw(cb_ctx_raw)) };
                let detail = c_err_string(&err_buf);
                return Err(VoiceError::Asr(if detail.is_empty() {
                    format!("Failed to start macOS SFSpeechRecognizer for locale '{locale}'.")
                } else {
                    detail
                }));
            };
            (MacosSpeechBackendKind::SfSpeechRecognizer, h)
        };
        Ok(Self {
            session_id: session_id.to_owned(),
            locale: locale.to_owned(),
            backend,
            sequence: 0,
            last_timestamp_ms: 0,
            accumulator: TranscriptAccumulator::default(),
            restart_policy: TaskRestartPolicy::default(),
            bridge_error: None,
            cancelled: false,
            restart_after: None,
            wake_on_speech: false,
            cooldown_pcm: VecDeque::new(),
            handle: Some(handle),
            cb_ctx: NonNull::new(cb_ctx_raw),
            rx,
        })
    }

    fn drain_events(&mut self) -> VoiceResult<Option<(String, bool)>> {
        if let Some(err) = self.bridge_error.clone() {
            return Err(VoiceError::Asr(err));
        }
        let (mut latest, mut restart) = (None, None);
        while let Ok(event) = self.rx.try_recv() {
            match event {
                OsNativeBridgeEvent::Partial { text } => {
                    if !text.trim().is_empty() {
                        self.restart_policy.on_progress();
                    }
                    if let Some(t) = self.accumulator.on_partial(&text) {
                        latest = Some((t, false));
                    }
                }
                OsNativeBridgeEvent::Final { text } => {
                    let had_progress =
                        !text.trim().is_empty() || self.accumulator.has_pending_partial();
                    if let Some(t) = self.accumulator.on_segment_final(&text) {
                        latest = Some((t, true));
                    }
                    if self.backend == MacosSpeechBackendKind::SpeechAnalyzer {
                        if had_progress {
                            self.restart_policy.on_progress();
                        }
                    } else if had_progress {
                        self.restart_policy.on_progress();
                        restart = Some((Duration::ZERO, false));
                    } else {
                        match self
                            .restart_policy
                            .on_transient_failure("Empty speech recognition segment")
                        {
                            Ok(delay) => restart = Some((delay, false)),
                            Err(msg) => {
                                self.bridge_error = Some(msg.clone());
                                self.destroy_handle();
                                return Err(VoiceError::Asr(msg));
                            }
                        }
                    }
                }
                OsNativeBridgeEvent::NoSpeech => {
                    self.accumulator.on_recoverable_no_speech();
                    restart = Some((self.restart_policy.on_no_speech(), true));
                }
                OsNativeBridgeEvent::Retry { message } => {
                    self.accumulator.on_recoverable_no_speech();
                    match self.restart_policy.on_transient_failure(&message) {
                        Ok(delay) => restart = Some((delay, false)),
                        Err(msg) => {
                            self.bridge_error = Some(msg.clone());
                            self.destroy_handle();
                            return Err(VoiceError::Asr(msg));
                        }
                    }
                }
                OsNativeBridgeEvent::Error { message }
                    if is_recoverable_no_speech_error(&message) =>
                {
                    self.accumulator.on_recoverable_no_speech();
                    restart = Some((self.restart_policy.on_no_speech(), true));
                }
                OsNativeBridgeEvent::Error { message } => {
                    self.bridge_error = Some(message.clone());
                    self.destroy_handle();
                    return Err(VoiceError::Asr(message));
                }
            }
        }
        if let Some((delay, wake_on_speech)) = restart {
            self.destroy_handle();
            self.restart_after = Some(Instant::now() + delay);
            self.wake_on_speech = wake_on_speech;
        }
        Ok(latest)
    }

    fn buffer_cooldown_pcm(&mut self, pcm16: &[i16]) {
        self.cooldown_pcm.extend(pcm16.iter().copied());
        if self.cooldown_pcm.len() > MAX_COOLDOWN_PCM_SAMPLES {
            let excess = self.cooldown_pcm.len() - MAX_COOLDOWN_PCM_SAMPLES;
            self.cooldown_pcm.drain(..excess);
        }
    }

    fn ensure_active_task(&mut self, speech_energy: bool) -> VoiceResult<bool> {
        if self.handle.is_some() {
            return Ok(true);
        }
        if !(self.wake_on_speech && speech_energy)
            && self.restart_after.is_some_and(|when| Instant::now() < when)
        {
            return Ok(false);
        }
        let mut fresh = Self::spawn(&self.session_id, &self.locale)?;
        self.backend = fresh.backend;
        self.handle = fresh.handle.take();
        self.cb_ctx = fresh.cb_ctx.take();
        std::mem::swap(&mut self.rx, &mut fresh.rx);
        self.restart_after = None;
        self.wake_on_speech = false;
        if !self.cooldown_pcm.is_empty() {
            let buffered: Vec<i16> = self.cooldown_pcm.drain(..).collect();
            let _ = self.push_pcm16(&buffered);
        }
        Ok(true)
    }

    fn push_pcm16(&self, pcm16: &[i16]) -> bool {
        // SAFETY: `handle` is live and `pcm16` points to `pcm16.len()` valid `i16` samples.
        self.handle.is_some_and(|h| unsafe {
            orbyn_macos_speech_push_pcm16(h.as_ptr(), pcm16.as_ptr(), pcm16.len())
        })
    }

    fn destroy_handle(&mut self) {
        if let Some(handle) = self.handle.take() {
            match self.backend {
                MacosSpeechBackendKind::SpeechAnalyzer => macos_speech_analyzer::destroy(handle),
                MacosSpeechBackendKind::SfSpeechRecognizer => unsafe {
                    orbyn_macos_speech_destroy(handle.as_ptr())
                },
            }
        }
        if let Some(ctx) = self.cb_ctx.take() {
            // SAFETY: The ObjC session is detached and destroyed above, so no callback can run.
            unsafe {
                drop(Box::from_raw(ctx.as_ptr()));
            }
        }
    }
}

impl Drop for OsNativeStream {
    fn drop(&mut self) {
        self.destroy_handle();
    }
}

impl AsrStream for OsNativeStream {
    fn push_audio(
        &mut self,
        samples: &[f32],
        timestamp_ms: u64,
    ) -> VoiceResult<Option<PartialTranscript>> {
        if self.cancelled || samples.is_empty() {
            return Ok(None);
        }
        self.last_timestamp_ms = timestamp_ms;
        let mut latest = self.drain_events()?;
        if self.backend == MacosSpeechBackendKind::SpeechAnalyzer {
            if !self
                .handle
                .is_some_and(|h| macos_speech_analyzer::push_pcm(h, samples))
            {
                return Err(VoiceError::Asr(
                    "macOS SpeechAnalyzer rejected audio buffer".into(),
                ));
            }
            return Ok(self.drain_events()?.or(latest).map(|(text, is_stable)| {
                self.sequence += 1;
                PartialTranscript {
                    session_id: self.session_id.clone(),
                    sequence: self.sequence,
                    text,
                    is_stable,
                    elapsed_ms: timestamp_ms,
                }
            }));
        }
        let rms = (samples.iter().map(|&s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
        let speech_energy = rms >= SPEECH_WAKE_RMS;
        let pcm16 = f32_to_pcm16_samples(samples);
        if self.ensure_active_task(speech_energy)? {
            if !self.push_pcm16(&pcm16) {
                latest = self.drain_events()?.or(latest);
                if self.handle.is_some() {
                    return Err(VoiceError::Asr(
                        "macOS SFSpeechRecognizer rejected audio buffer".to_string(),
                    ));
                }
                if self.ensure_active_task(speech_energy)? {
                    if !self.push_pcm16(&pcm16) {
                        return Err(VoiceError::Asr(
                            "macOS SFSpeechRecognizer rejected audio buffer".to_string(),
                        ));
                    }
                } else {
                    self.buffer_cooldown_pcm(&pcm16);
                }
            }
            latest = self.drain_events()?.or(latest);
        } else {
            self.buffer_cooldown_pcm(&pcm16);
        }
        if let Some((text, is_stable)) = latest {
            self.sequence += 1;
            return Ok(Some(PartialTranscript {
                session_id: self.session_id.clone(),
                sequence: self.sequence,
                text,
                is_stable,
                elapsed_ms: timestamp_ms,
            }));
        }
        Ok(None)
    }

    fn finish(&mut self) -> VoiceResult<FinalTranscript> {
        if self.cancelled {
            self.destroy_handle();
            return Ok(FinalTranscript {
                session_id: self.session_id.clone(),
                text: String::new(),
                duration_ms: self.last_timestamp_ms,
                engine: VoiceEngineKind::OsNative,
                locale: self.locale.clone(),
            });
        }

        self.cooldown_pcm.clear();
        let _ = self.drain_events()?;
        let mut trailing_final = None;
        if let Some(handle) = self.handle {
            match self.backend {
                MacosSpeechBackendKind::SpeechAnalyzer => macos_speech_analyzer::finish(handle),
                MacosSpeechBackendKind::SfSpeechRecognizer => unsafe {
                    orbyn_macos_speech_end_audio(handle.as_ptr())
                },
            }
            let deadline = Instant::now() + FINISH_TIMEOUT;
            while trailing_final.is_none() {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match self.rx.recv_timeout(remaining) {
                    Ok(OsNativeBridgeEvent::Partial { text }) => {
                        let _ = self.accumulator.on_partial(&text);
                    }
                    Ok(OsNativeBridgeEvent::Final { text }) => trailing_final = Some(text),
                    Ok(OsNativeBridgeEvent::NoSpeech) => break,
                    Ok(OsNativeBridgeEvent::Retry { message }) => {
                        if !self.accumulator.combined().is_empty() {
                            break;
                        }
                        self.bridge_error = Some(message.clone());
                        self.destroy_handle();
                        return Err(VoiceError::Asr(message));
                    }
                    Ok(OsNativeBridgeEvent::Error { message })
                        if is_recoverable_no_speech_error(&message) =>
                    {
                        break;
                    }
                    Ok(OsNativeBridgeEvent::Error { message }) => {
                        self.bridge_error = Some(message.clone());
                        self.destroy_handle();
                        return Err(VoiceError::Asr(message));
                    }
                    Err(RecvTimeoutError::Disconnected | RecvTimeoutError::Timeout) => break,
                }
            }
        }

        self.destroy_handle();
        if let Some(err) = self.bridge_error.clone() {
            return Err(VoiceError::Asr(err));
        }

        let text = self.accumulator.finish(trailing_final.as_deref());
        Ok(FinalTranscript {
            session_id: self.session_id.clone(),
            text,
            duration_ms: self.last_timestamp_ms,
            engine: VoiceEngineKind::OsNative,
            locale: self.locale.clone(),
        })
    }

    fn cancel(&mut self) {
        self.cancelled = true;
        self.cooldown_pcm.clear();
        if let Some(handle) = self.handle {
            match self.backend {
                MacosSpeechBackendKind::SpeechAnalyzer => macos_speech_analyzer::cancel(handle),
                MacosSpeechBackendKind::SfSpeechRecognizer => unsafe {
                    orbyn_macos_speech_cancel(handle.as_ptr())
                },
            }
        }
        self.destroy_handle();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f32_to_pcm16_samples_clamps_and_scales() {
        assert_eq!(
            f32_to_pcm16_samples(&[-2.0, -1.0, 0.0, 0.5, 1.0, 2.0]),
            vec![-32_767, -32_767, 0, 16_384, 32_767, 32_767]
        );
    }

    #[test]
    fn speech_availability_ffi_does_not_crash_and_handles_invalid_locale() {
        let _ = availability_error("en-US");
        let _ = availability_error("xx-INVALID-LOCALE");
    }

    #[test]
    fn speech_trampoline_delivers_partial_final_and_error_events() {
        let (tx, rx) = mpsc::channel();
        let ctx = Box::into_raw(Box::new(CallbackContext { tx }));
        let (partial, final_txt, err_txt, retry_txt) = (
            CString::new("hello").unwrap(),
            CString::new("hello world").unwrap(),
            CString::new("permission denied").unwrap(),
            CString::new("Retry").unwrap(),
        );
        unsafe {
            speech_event_trampoline(EVENT_PARTIAL, partial.as_ptr(), ctx as *mut c_void);
            speech_event_trampoline(EVENT_FINAL, final_txt.as_ptr(), ctx as *mut c_void);
            speech_event_trampoline(EVENT_NO_SPEECH, std::ptr::null(), ctx as *mut c_void);
            speech_event_trampoline(EVENT_RETRY, retry_txt.as_ptr(), ctx as *mut c_void);
            speech_event_trampoline(EVENT_ERROR, err_txt.as_ptr(), ctx as *mut c_void);
            speech_event_trampoline(EVENT_PARTIAL, partial.as_ptr(), std::ptr::null_mut());
            drop(Box::from_raw(ctx));
        }
        assert_eq!(
            rx.try_recv().unwrap(),
            OsNativeBridgeEvent::Partial {
                text: "hello".into()
            }
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            OsNativeBridgeEvent::Final {
                text: "hello world".into()
            }
        );
        assert_eq!(rx.try_recv().unwrap(), OsNativeBridgeEvent::NoSpeech);
        assert_eq!(
            rx.try_recv().unwrap(),
            OsNativeBridgeEvent::Retry {
                message: "Retry".into()
            }
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            OsNativeBridgeEvent::Error {
                message: "permission denied".into()
            }
        );
    }

    #[test]
    fn null_handle_ffi_operations_are_safe_noops() {
        unsafe {
            assert!(!orbyn_macos_speech_push_pcm16(
                std::ptr::null_mut(),
                std::ptr::null(),
                0
            ));
            orbyn_macos_speech_end_audio(std::ptr::null_mut());
            orbyn_macos_speech_cancel(std::ptr::null_mut());
            orbyn_macos_speech_destroy(std::ptr::null_mut());
        }
    }
}
