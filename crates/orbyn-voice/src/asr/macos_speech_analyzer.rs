//! macOS 26+ `SpeechAnalyzer` / `SpeechTranscriber` FFI bridge bindings and backend selection.

#[cfg(target_os = "macos")]
use std::ffi::{CStr, CString, c_char, c_void};
#[cfg(target_os = "macos")]
use std::ptr::NonNull;

#[cfg(target_os = "macos")]
use crate::error::{VoiceError, VoiceResult};
#[cfg(target_os = "macos")]
use crate::types::TARGET_SAMPLE_RATE_HZ;

pub const DISABLE_SPEECH_ANALYZER_ENV: &str = "ORBYN_VOICE_DISABLE_SPEECH_ANALYZER";
pub const BACKEND_SPEECH_ANALYZER: &str = "macos_speech_analyzer";
pub const BACKEND_SF_SPEECH_RECOGNIZER: &str = "macos_sf_speech_recognizer";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacosSpeechBackendKind {
    SpeechAnalyzer,
    SfSpeechRecognizer,
}

impl MacosSpeechBackendKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SpeechAnalyzer => BACKEND_SPEECH_ANALYZER,
            Self::SfSpeechRecognizer => BACKEND_SF_SPEECH_RECOGNIZER,
        }
    }
}

pub fn is_disable_flag_set(v: Option<&str>) -> bool {
    v.is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

pub const fn select_backend(avail: bool, disabled: bool) -> MacosSpeechBackendKind {
    if avail && !disabled {
        MacosSpeechBackendKind::SpeechAnalyzer
    } else {
        MacosSpeechBackendKind::SfSpeechRecognizer
    }
}

#[cfg(target_os = "macos")]
pub(super) type SpeechCallback = unsafe extern "C" fn(i32, *const c_char, *mut c_void);
#[cfg(target_os = "macos")]
pub(super) type SfStartFn = unsafe extern "C" fn(
    *const c_char,
    SpeechCallback,
    *mut c_void,
    *mut c_char,
    usize,
) -> *mut c_void;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn orbyn_macos_speech_analyzer_is_available(locale_utf8: *const c_char) -> bool;
    fn orbyn_macos_speech_analyzer_start(
        locale: *const c_char,
        rate: u32,
        cb: SpeechCallback,
        ctx: *mut c_void,
        err: *mut c_char,
        n: usize,
    ) -> *mut c_void;
    fn orbyn_macos_speech_analyzer_push_pcm(h: *mut c_void, s: *const f32, n: usize) -> bool;
    fn orbyn_macos_speech_analyzer_finish(h: *mut c_void);
    fn orbyn_macos_speech_analyzer_cancel(h: *mut c_void);
    fn orbyn_macos_speech_analyzer_destroy(h: *mut c_void);
}

#[cfg(target_os = "macos")]
pub(super) fn is_available(locale: &str) -> bool {
    let off = is_disable_flag_set(std::env::var(DISABLE_SPEECH_ANALYZER_ENV).ok().as_deref());
    !off && CString::new(locale)
        .is_ok_and(|c| unsafe { orbyn_macos_speech_analyzer_is_available(c.as_ptr()) })
}

#[cfg(target_os = "macos")]
pub(super) fn active_backend_name(locale: &str) -> &'static str {
    select_backend(is_available(locale), false).as_str()
}

#[cfg(target_os = "macos")]
pub(super) fn start_backend_handle(
    locale: &str,
    cb: SpeechCallback,
    ctx: *mut c_void,
    sf_start: SfStartFn,
) -> VoiceResult<(MacosSpeechBackendKind, NonNull<c_void>)> {
    let c_loc =
        CString::new(locale).map_err(|_| VoiceError::Asr(format!("invalid locale '{locale}'")))?;
    let mut err = [0 as c_char; 512];
    let err_str = |b: &[c_char]| {
        unsafe { CStr::from_ptr(b.as_ptr()) }
            .to_string_lossy()
            .trim()
            .to_owned()
    };
    if is_available(locale) {
        let raw = unsafe {
            orbyn_macos_speech_analyzer_start(
                c_loc.as_ptr(),
                TARGET_SAMPLE_RATE_HZ,
                cb,
                ctx,
                err.as_mut_ptr(),
                err.len(),
            )
        };
        if let Some(h) = NonNull::new(raw) {
            return Ok((MacosSpeechBackendKind::SpeechAnalyzer, h));
        }
        tracing::warn!(locale, error = %err_str(&err), "SpeechAnalyzer start failed; falling back");
        err.fill(0);
    }
    let raw = unsafe { sf_start(c_loc.as_ptr(), cb, ctx, err.as_mut_ptr(), err.len()) };
    if let Some(h) = NonNull::new(raw) {
        return Ok((MacosSpeechBackendKind::SfSpeechRecognizer, h));
    }
    let d = err_str(&err);
    let fb = format!("Failed to start macOS SFSpeechRecognizer for locale '{locale}'.");
    Err(VoiceError::Asr(if d.is_empty() { fb } else { d }))
}

#[cfg(target_os = "macos")]
pub(super) fn push_pcm(h: NonNull<c_void>, s: &[f32]) -> bool {
    unsafe { orbyn_macos_speech_analyzer_push_pcm(h.as_ptr(), s.as_ptr(), s.len()) }
}
#[cfg(target_os = "macos")]
pub(super) fn push_pcm16(h: NonNull<c_void>, pcm16: &[i16]) -> bool {
    let f: Vec<f32> = pcm16.iter().map(|&s| f32::from(s) / 32_768.0).collect();
    push_pcm(h, &f)
}
#[cfg(target_os = "macos")]
pub(super) fn dispatch(
    b: MacosSpeechBackendKind,
    h: NonNull<c_void>,
    op: u8,
    sf: unsafe extern "C" fn(*mut c_void),
) {
    let p = h.as_ptr();
    unsafe {
        match (b, op) {
            (MacosSpeechBackendKind::SfSpeechRecognizer, _) => sf(p),
            (_, 0) => orbyn_macos_speech_analyzer_finish(p),
            (_, 1) => orbyn_macos_speech_analyzer_cancel(p),
            _ => orbyn_macos_speech_analyzer_destroy(p),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_selection_honors_availability_and_disable_env_override() {
        let (sa, sf) = (BACKEND_SPEECH_ANALYZER, BACKEND_SF_SPEECH_RECOGNIZER);
        assert_eq!(select_backend(true, false).as_str(), sa);
        assert_eq!(select_backend(true, true).as_str(), sf);
        assert_eq!(select_backend(false, false).as_str(), sf);
        for v in ["1", "true", " YES "] {
            assert!(is_disable_flag_set(Some(v)));
        }
        for v in [Some("0"), Some("false"), Some(""), None] {
            assert!(!is_disable_flag_set(v));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn null_handle_speech_analyzer_ffi_operations_are_safe_noops() {
        let p = std::ptr::null_mut();
        unsafe {
            assert!(!orbyn_macos_speech_analyzer_push_pcm(
                p,
                std::ptr::null(),
                0
            ));
            orbyn_macos_speech_analyzer_finish(p);
            orbyn_macos_speech_analyzer_cancel(p);
            orbyn_macos_speech_analyzer_destroy(p);
        }
    }
}
