//! macOS 26+ `SpeechAnalyzer` / `SpeechTranscriber` FFI bridge bindings and backend selection.

#[cfg(target_os = "macos")]
use std::ffi::{CStr, CString, c_char, c_void};
#[cfg(target_os = "macos")]
use std::ptr::NonNull;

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

pub fn is_disable_flag_set(value: Option<&str>) -> bool {
    value.is_some_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes"
        )
    })
}

pub const fn select_backend(
    analyzer_available: bool,
    disabled_by_env: bool,
) -> MacosSpeechBackendKind {
    if analyzer_available && !disabled_by_env {
        MacosSpeechBackendKind::SpeechAnalyzer
    } else {
        MacosSpeechBackendKind::SfSpeechRecognizer
    }
}

#[cfg(target_os = "macos")]
pub(super) type SpeechCallback = unsafe extern "C" fn(i32, *const c_char, *mut c_void);

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn orbyn_macos_speech_analyzer_is_available(locale_utf8: *const c_char) -> bool;
    fn orbyn_macos_speech_analyzer_start(
        locale_utf8: *const c_char,
        sample_rate_hz: u32,
        cb: SpeechCallback,
        ctx: *mut c_void,
        err_buf: *mut c_char,
        err_len: usize,
    ) -> *mut c_void;
    fn orbyn_macos_speech_analyzer_push_pcm(h: *mut c_void, s: *const f32, n: usize) -> bool;
    fn orbyn_macos_speech_analyzer_finish(h: *mut c_void);
    fn orbyn_macos_speech_analyzer_cancel(h: *mut c_void);
    fn orbyn_macos_speech_analyzer_destroy(h: *mut c_void);
}

#[cfg(target_os = "macos")]
pub(super) fn is_available(locale: &str) -> bool {
    let disabled = is_disable_flag_set(std::env::var(DISABLE_SPEECH_ANALYZER_ENV).ok().as_deref());
    !disabled
        && CString::new(locale)
            .is_ok_and(|c| unsafe { orbyn_macos_speech_analyzer_is_available(c.as_ptr()) })
}

#[cfg(target_os = "macos")]
pub(super) fn active_backend_name(locale: &str) -> &'static str {
    select_backend(is_available(locale), false).as_str()
}

#[cfg(target_os = "macos")]
pub(super) fn try_start_preferred(
    locale: &str,
    sample_rate_hz: u32,
    cb: SpeechCallback,
    ctx: *mut c_void,
) -> Option<NonNull<c_void>> {
    if !is_available(locale) {
        return None;
    }
    let c_locale = CString::new(locale).ok()?;
    let mut err_buf = [0 as c_char; 512];
    let raw = unsafe {
        orbyn_macos_speech_analyzer_start(
            c_locale.as_ptr(),
            sample_rate_hz,
            cb,
            ctx,
            err_buf.as_mut_ptr(),
            err_buf.len(),
        )
    };
    if let Some(handle) = NonNull::new(raw) {
        return Some(handle);
    }
    let detail = unsafe { CStr::from_ptr(err_buf.as_ptr()) }.to_string_lossy();
    tracing::warn!(locale, error = %detail.trim(), "macOS SpeechAnalyzer start failed; falling back to SFSpeechRecognizer");
    None
}

#[cfg(target_os = "macos")]
pub(super) fn push_pcm(h: NonNull<c_void>, samples: &[f32]) -> bool {
    unsafe { orbyn_macos_speech_analyzer_push_pcm(h.as_ptr(), samples.as_ptr(), samples.len()) }
}
#[cfg(target_os = "macos")]
pub(super) fn finish(h: NonNull<c_void>) {
    unsafe { orbyn_macos_speech_analyzer_finish(h.as_ptr()) };
}
#[cfg(target_os = "macos")]
pub(super) fn cancel(h: NonNull<c_void>) {
    unsafe { orbyn_macos_speech_analyzer_cancel(h.as_ptr()) };
}
#[cfg(target_os = "macos")]
pub(super) fn destroy(h: NonNull<c_void>) {
    unsafe { orbyn_macos_speech_analyzer_destroy(h.as_ptr()) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_selection_honors_availability_and_disable_env_override() {
        assert_eq!(
            select_backend(true, false).as_str(),
            BACKEND_SPEECH_ANALYZER
        );
        assert_eq!(
            select_backend(true, true).as_str(),
            BACKEND_SF_SPEECH_RECOGNIZER
        );
        assert_eq!(
            select_backend(false, false).as_str(),
            BACKEND_SF_SPEECH_RECOGNIZER
        );
        for on in ["1", "true", " YES "] {
            assert!(is_disable_flag_set(Some(on)));
        }
        for off in [Some("0"), Some("false"), Some(""), None] {
            assert!(!is_disable_flag_set(off));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn null_handle_speech_analyzer_ffi_operations_are_safe_noops() {
        unsafe {
            assert!(!orbyn_macos_speech_analyzer_push_pcm(
                std::ptr::null_mut(),
                std::ptr::null(),
                0
            ));
            orbyn_macos_speech_analyzer_finish(std::ptr::null_mut());
            orbyn_macos_speech_analyzer_cancel(std::ptr::null_mut());
            orbyn_macos_speech_analyzer_destroy(std::ptr::null_mut());
        }
    }
}
