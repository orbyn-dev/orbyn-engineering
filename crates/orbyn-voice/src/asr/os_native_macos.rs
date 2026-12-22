//! In-process macOS `SFSpeechRecognizer` FFI bridge (`src/asr/macos_speech_bridge.m`).

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::ptr::NonNull;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use crate::asr::AsrStream;
use crate::asr::os_native::OsNativeBridgeEvent;
use crate::error::{VoiceError, VoiceResult};
use crate::types::{FinalTranscript, PartialTranscript, VoiceEngineKind};

const SPEECH_FRAMEWORK_PATH: &str = "/System/Library/Frameworks/Speech.framework";
const FINISH_TIMEOUT: Duration = Duration::from_secs(3);
const ERR_BUF_LEN: usize = 512;

const EVENT_PARTIAL: i32 = 0;
const EVENT_FINAL: i32 = 1;
const EVENT_ERROR: i32 = 2;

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

pub(super) fn availability_error(locale: &str) -> Option<String> {
    if !has_speech_framework() {
        return Some(
            VoiceError::RuntimeUnavailable {
                engine: VoiceEngineKind::OsNative.to_string(),
                detail: "macOS Speech.framework was not found on this system".to_string(),
            }
            .to_string(),
        );
    }

    let c_locale = match CString::new(locale) {
        Ok(val) => val,
        Err(_) => {
            return Some(
                VoiceError::RuntimeUnavailable {
                    engine: VoiceEngineKind::OsNative.to_string(),
                    detail: format!("invalid locale '{locale}' contains an interior NUL byte"),
                }
                .to_string(),
            );
        }
    };
    let mut err_buf = [0 as c_char; ERR_BUF_LEN];
    // SAFETY: `c_locale` is NUL-terminated and `err_buf` has `ERR_BUF_LEN` writable bytes.
    let code = unsafe {
        orbyn_macos_speech_availability(c_locale.as_ptr(), err_buf.as_mut_ptr(), err_buf.len())
    };
    if code == 0 {
        return None;
    }

    let detail = c_err_string(&err_buf);
    let detail = if detail.is_empty() {
        format!("macOS SFSpeechRecognizer is unavailable (status {code})")
    } else {
        detail
    };
    Some(
        VoiceError::RuntimeUnavailable {
            engine: VoiceEngineKind::OsNative.to_string(),
            detail,
        }
        .to_string(),
    )
}

pub(super) struct OsNativeStream {
    session_id: String,
    locale: String,
    sequence: u64,
    last_timestamp_ms: u64,
    last_partial: String,
    final_text: Option<String>,
    bridge_error: Option<String>,
    cancelled: bool,
    handle: Option<NonNull<c_void>>,
    cb_ctx: Option<NonNull<CallbackContext>>,
    rx: Receiver<OsNativeBridgeEvent>,
}

// SAFETY: The ObjC `OrbynMacosSpeechSession` synchronizes callback detachment with `NSLock`,
// and `OsNativeStream` owns the unique handle and `CallbackContext` pointer exclusively.
unsafe impl Send for OsNativeStream {}

impl OsNativeStream {
    pub(super) fn spawn(session_id: &str, locale: &str) -> VoiceResult<Self> {
        let c_locale = CString::new(locale)
            .map_err(|_| VoiceError::Asr(format!("invalid locale '{locale}'")))?;
        let (tx, rx) = mpsc::channel();
        let cb_ctx_raw = Box::into_raw(Box::new(CallbackContext { tx }));
        let mut err_buf = [0 as c_char; ERR_BUF_LEN];

        // SAFETY: `c_locale` is valid UTF-8 C string, `speech_event_trampoline` matches the C ABI,
        // `cb_ctx_raw` stays valid until after `orbyn_macos_speech_destroy` returns, and `err_buf`
        // has `ERR_BUF_LEN` bytes.
        let raw_handle = unsafe {
            orbyn_macos_speech_start(
                c_locale.as_ptr(),
                speech_event_trampoline,
                cb_ctx_raw as *mut c_void,
                err_buf.as_mut_ptr(),
                err_buf.len(),
            )
        };

        let Some(handle) = NonNull::new(raw_handle) else {
            // SAFETY: `orbyn_macos_speech_start` failed and retained no reference to `cb_ctx_raw`.
            unsafe {
                drop(Box::from_raw(cb_ctx_raw));
            }
            let detail = c_err_string(&err_buf);
            let message = if detail.is_empty() {
                format!("Failed to start macOS SFSpeechRecognizer for locale '{locale}'.")
            } else {
                detail
            };
            return Err(VoiceError::Asr(message));
        };

        Ok(Self {
            session_id: session_id.to_owned(),
            locale: locale.to_owned(),
            sequence: 0,
            last_timestamp_ms: 0,
            last_partial: String::new(),
            final_text: None,
            bridge_error: None,
            cancelled: false,
            handle: Some(handle),
            cb_ctx: NonNull::new(cb_ctx_raw),
            rx,
        })
    }

    fn drain_events(&mut self) -> VoiceResult<Option<String>> {
        if let Some(err) = self.bridge_error.clone() {
            return Err(VoiceError::Asr(err));
        }
        let mut latest_partial: Option<String> = None;
        while let Ok(event) = self.rx.try_recv() {
            match event {
                OsNativeBridgeEvent::Partial { text } if !text.is_empty() => {
                    latest_partial = Some(text);
                }
                OsNativeBridgeEvent::Partial { .. } => {}
                OsNativeBridgeEvent::Final { text } => self.final_text = Some(text),
                OsNativeBridgeEvent::Error { message } => {
                    self.bridge_error = Some(message.clone());
                    return Err(VoiceError::Asr(message));
                }
            }
        }
        Ok(latest_partial)
    }

    fn destroy_handle(&mut self) {
        if let Some(handle) = self.handle.take() {
            // SAFETY: `handle` was returned by `orbyn_macos_speech_start` and is destroyed once.
            // `orbyn_macos_speech_destroy` detaches the callback under lock before returning.
            unsafe {
                orbyn_macos_speech_destroy(handle.as_ptr());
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
        let mut latest_partial = self.drain_events()?;

        if let Some(handle) = self.handle {
            let pcm16 = f32_to_pcm16_samples(samples);
            // SAFETY: `handle` is live and `pcm16` points to `pcm16.len()` valid `i16` samples.
            let ok = unsafe {
                orbyn_macos_speech_push_pcm16(handle.as_ptr(), pcm16.as_ptr(), pcm16.len())
            };
            if !ok {
                let _ = self.drain_events()?;
                return Err(VoiceError::Asr(
                    "macOS SFSpeechRecognizer rejected audio buffer".to_string(),
                ));
            }
        }

        if let Some(newer) = self.drain_events()? {
            latest_partial = Some(newer);
        }

        if let Some(text) = latest_partial
            && text != self.last_partial
        {
            self.last_partial = text.clone();
            self.sequence += 1;
            return Ok(Some(PartialTranscript {
                session_id: self.session_id.clone(),
                sequence: self.sequence,
                text,
                is_stable: false,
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

        if let Some(handle) = self.handle {
            // SAFETY: `handle` is live until `destroy_handle` below.
            unsafe {
                orbyn_macos_speech_end_audio(handle.as_ptr());
            }
        }

        let deadline = Instant::now() + FINISH_TIMEOUT;
        while self.final_text.is_none() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match self.rx.recv_timeout(remaining) {
                Ok(OsNativeBridgeEvent::Partial { text }) if !text.is_empty() => {
                    self.last_partial = text;
                }
                Ok(OsNativeBridgeEvent::Partial { .. }) => {}
                Ok(OsNativeBridgeEvent::Final { text }) => self.final_text = Some(text),
                Ok(OsNativeBridgeEvent::Error { message }) => {
                    self.bridge_error = Some(message.clone());
                    self.destroy_handle();
                    return Err(VoiceError::Asr(message));
                }
                Err(RecvTimeoutError::Disconnected | RecvTimeoutError::Timeout) => break,
            }
        }

        self.destroy_handle();
        if let Some(err) = self.bridge_error.clone() {
            return Err(VoiceError::Asr(err));
        }

        let text = self
            .final_text
            .take()
            .unwrap_or_else(|| self.last_partial.clone());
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
        if let Some(handle) = self.handle {
            // SAFETY: `handle` is live until `destroy_handle` immediately after.
            unsafe {
                orbyn_macos_speech_cancel(handle.as_ptr());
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
        let partial = CString::new("hello").unwrap();
        let final_txt = CString::new("hello world").unwrap();
        let err_txt = CString::new("permission denied").unwrap();

        unsafe {
            speech_event_trampoline(EVENT_PARTIAL, partial.as_ptr(), ctx as *mut c_void);
            speech_event_trampoline(EVENT_FINAL, final_txt.as_ptr(), ctx as *mut c_void);
            speech_event_trampoline(EVENT_ERROR, err_txt.as_ptr(), ctx as *mut c_void);
            speech_event_trampoline(EVENT_PARTIAL, partial.as_ptr(), std::ptr::null_mut());
            drop(Box::from_raw(ctx));
        }

        assert_eq!(
            rx.try_recv().unwrap(),
            OsNativeBridgeEvent::Partial {
                text: "hello".to_string()
            }
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            OsNativeBridgeEvent::Final {
                text: "hello world".to_string()
            }
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            OsNativeBridgeEvent::Error {
                message: "permission denied".to_string()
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
