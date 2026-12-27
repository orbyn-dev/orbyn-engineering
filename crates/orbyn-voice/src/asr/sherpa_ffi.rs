//! Dynamic `dlopen`/`dlsym` FFI bindings for the Sherpa-ONNX Online Transducer C API.

use std::ffi::c_char;
#[cfg(unix)]
use std::ffi::c_void;
use std::path::Path;

use crate::error::{VoiceError, VoiceResult};
use crate::types::VoiceEngineKind;

/// Opaque Sherpa-ONNX online recognizer handle.
#[repr(C)]
pub struct SherpaOnnxOnlineRecognizer {
    _private: [u8; 0],
}

/// Opaque Sherpa-ONNX online stream handle.
#[repr(C)]
pub struct SherpaOnnxOnlineStream {
    _private: [u8; 0],
}

#[repr(C)]
pub struct SherpaOnnxOnlineTransducerModelConfig {
    pub encoder: *const c_char,
    pub decoder: *const c_char,
    pub joiner: *const c_char,
}

#[repr(C)]
pub struct SherpaOnnxOnlineParaformerModelConfig {
    pub encoder: *const c_char,
    pub decoder: *const c_char,
}

#[repr(C)]
pub struct SherpaOnnxOnlineZipformer2CtcModelConfig {
    pub model: *const c_char,
}

#[repr(C)]
pub struct SherpaOnnxOnlineNemoCtcModelConfig {
    pub model: *const c_char,
}

#[repr(C)]
pub struct SherpaOnnxOnlineToneCtcModelConfig {
    pub model: *const c_char,
}

#[repr(C)]
pub(crate) struct SherpaOnnxKaldiModelConfig {
    pub model_dir: *const c_char,
}

#[repr(C)]
pub struct SherpaOnnxOnlineModelConfig {
    pub transducer: SherpaOnnxOnlineTransducerModelConfig,
    pub paraformer: SherpaOnnxOnlineParaformerModelConfig,
    pub zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig,
    pub tokens: *const c_char,
    pub num_threads: i32,
    pub provider: *const c_char,
    pub debug: i32,
    pub model_type: *const c_char,
    pub modeling_unit: *const c_char,
    pub bpe_vocab: *const c_char,
    pub tokens_buf: *const c_char,
    pub tokens_buf_size: i32,
    pub nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig,
    pub t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig,
    pub kaldi: SherpaOnnxKaldiModelConfig,
}

#[repr(C)]
pub struct SherpaOnnxFeatureConfig {
    pub sample_rate: i32,
    pub feature_dim: i32,
}

#[repr(C)]
pub struct SherpaOnnxOnlineCtcFstDecoderConfig {
    pub graph: *const c_char,
    pub max_active: i32,
}

#[repr(C)]
pub struct SherpaOnnxHomophoneReplacerConfig {
    pub dict_dir: *const c_char,
    pub lexicon: *const c_char,
    pub rule_fsts: *const c_char,
}

#[repr(C)]
pub struct SherpaOnnxOnlineRecognizerConfig {
    pub feat_config: SherpaOnnxFeatureConfig,
    pub model_config: SherpaOnnxOnlineModelConfig,
    pub decoding_method: *const c_char,
    pub max_active_paths: i32,
    pub enable_endpoint: i32,
    pub rule1_min_trailing_silence: f32,
    pub rule2_min_trailing_silence: f32,
    pub rule3_min_utterance_length: f32,
    pub hotwords_file: *const c_char,
    pub hotwords_score: f32,
    pub ctc_fst_decoder_config: SherpaOnnxOnlineCtcFstDecoderConfig,
    pub rule_fsts: *const c_char,
    pub rule_fars: *const c_char,
    pub blank_penalty: f32,
    pub hotwords_buf: *const c_char,
    pub hotwords_buf_size: i32,
    pub hr: SherpaOnnxHomophoneReplacerConfig,
}

#[repr(C)]
pub struct SherpaOnnxOnlineRecognizerResult {
    pub text: *const c_char,
    pub tokens: *const c_char,
    pub tokens_arr: *const *const c_char,
    pub timestamps: *mut f32,
    pub count: i32,
    pub json: *const c_char,
}

impl SherpaOnnxOnlineRecognizerConfig {
    /// Builds a standard 16 kHz greedy-search Zipformer transducer recognizer config.
    #[allow(clippy::too_many_arguments)]
    pub fn transducer(
        sample_rate: i32,
        encoder: *const c_char,
        decoder: *const c_char,
        joiner: *const c_char,
        tokens: *const c_char,
        provider: *const c_char,
        decoding_method: *const c_char,
        empty: *const c_char,
    ) -> Self {
        Self {
            feat_config: SherpaOnnxFeatureConfig {
                sample_rate,
                feature_dim: 80,
            },
            model_config: SherpaOnnxOnlineModelConfig {
                transducer: SherpaOnnxOnlineTransducerModelConfig {
                    encoder,
                    decoder,
                    joiner,
                },
                paraformer: SherpaOnnxOnlineParaformerModelConfig {
                    encoder: std::ptr::null(),
                    decoder: std::ptr::null(),
                },
                zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig {
                    model: std::ptr::null(),
                },
                tokens,
                num_threads: 2,
                provider,
                debug: 0,
                model_type: empty,
                modeling_unit: empty,
                bpe_vocab: empty,
                tokens_buf: std::ptr::null(),
                tokens_buf_size: 0,
                nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig {
                    model: std::ptr::null(),
                },
                t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig {
                    model: std::ptr::null(),
                },
                kaldi: SherpaOnnxKaldiModelConfig {
                    model_dir: std::ptr::null(),
                },
            },
            decoding_method,
            max_active_paths: 4,
            enable_endpoint: 1,
            rule1_min_trailing_silence: 2.4,
            rule2_min_trailing_silence: 1.2,
            rule3_min_utterance_length: 20.0,
            hotwords_file: empty,
            hotwords_score: 1.5,
            ctc_fst_decoder_config: SherpaOnnxOnlineCtcFstDecoderConfig {
                graph: empty,
                max_active: 3000,
            },
            rule_fsts: empty,
            rule_fars: empty,
            blank_penalty: 0.0,
            hotwords_buf: std::ptr::null(),
            hotwords_buf_size: 0,
            hr: SherpaOnnxHomophoneReplacerConfig {
                dict_dir: empty,
                lexicon: empty,
                rule_fsts: empty,
            },
        }
    }
}

#[cfg(unix)]
pub type GetVersionStrFn = unsafe extern "C" fn() -> *const c_char;
pub type CreateOnlineRecognizerFn = unsafe extern "C" fn(
    *const SherpaOnnxOnlineRecognizerConfig,
) -> *const SherpaOnnxOnlineRecognizer;
pub type DestroyOnlineRecognizerFn = unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizer);
pub type CreateOnlineStreamFn =
    unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizer) -> *const SherpaOnnxOnlineStream;
pub type DestroyOnlineStreamFn = unsafe extern "C" fn(*const SherpaOnnxOnlineStream);
pub type OnlineStreamAcceptWaveformFn =
    unsafe extern "C" fn(*const SherpaOnnxOnlineStream, i32, *const f32, i32);
pub type IsOnlineStreamReadyFn =
    unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizer, *const SherpaOnnxOnlineStream) -> i32;
pub type DecodeOnlineStreamFn =
    unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizer, *const SherpaOnnxOnlineStream);
pub type GetOnlineStreamResultFn = unsafe extern "C" fn(
    *const SherpaOnnxOnlineRecognizer,
    *const SherpaOnnxOnlineStream,
) -> *const SherpaOnnxOnlineRecognizerResult;
pub type DestroyOnlineRecognizerResultFn =
    unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizerResult);
pub type OnlineStreamInputFinishedFn = unsafe extern "C" fn(*const SherpaOnnxOnlineStream);
pub type OnlineStreamIsEndpointFn =
    unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizer, *const SherpaOnnxOnlineStream) -> i32;
pub type OnlineStreamResetFn =
    unsafe extern "C" fn(*const SherpaOnnxOnlineRecognizer, *const SherpaOnnxOnlineStream);

/// Dynamically loaded handle to `libsherpa-onnx-c-api` with all required streaming symbols.
pub struct SherpaDynamicLibrary {
    #[cfg(unix)]
    handle: *mut c_void,
    pub create_recognizer: CreateOnlineRecognizerFn,
    pub destroy_recognizer: DestroyOnlineRecognizerFn,
    pub create_stream: CreateOnlineStreamFn,
    pub destroy_stream: DestroyOnlineStreamFn,
    pub accept_waveform: OnlineStreamAcceptWaveformFn,
    pub is_stream_ready: IsOnlineStreamReadyFn,
    pub decode_stream: DecodeOnlineStreamFn,
    pub get_result: GetOnlineStreamResultFn,
    pub destroy_result: DestroyOnlineRecognizerResultFn,
    pub input_finished: OnlineStreamInputFinishedFn,
    pub is_endpoint: OnlineStreamIsEndpointFn,
    pub reset: OnlineStreamResetFn,
}

// SAFETY: `SherpaDynamicLibrary` owns its `dlopen` handle and resolved read-only function
// pointers exclusively; no mutable aliasing occurs across threads.
unsafe impl Send for SherpaDynamicLibrary {}

#[cfg(unix)]
impl Drop for SherpaDynamicLibrary {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: `self.handle` was returned by `libc::dlopen` and is closed once here.
            unsafe {
                libc::dlclose(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

#[cfg(unix)]
struct DlHandleGuard(*mut c_void);

#[cfg(unix)]
impl DlHandleGuard {
    fn into_raw(mut self) -> *mut c_void {
        let raw = self.0;
        self.0 = std::ptr::null_mut();
        raw
    }
}

#[cfg(unix)]
impl Drop for DlHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Guard closes the handle if symbol resolution fails mid-way.
            unsafe {
                libc::dlclose(self.0);
            }
        }
    }
}

#[cfg(unix)]
unsafe fn resolve_symbol<T: Copy>(
    handle: *mut c_void,
    path: &Path,
    name: &'static [u8],
) -> VoiceResult<T> {
    // SAFETY: `handle` is a valid `dlopen` handle and `name` is NUL-terminated.
    let ptr = unsafe { libc::dlsym(handle, name.as_ptr().cast()) };
    if ptr.is_null() {
        let sym = std::str::from_utf8(&name[..name.len().saturating_sub(1)]).unwrap_or("unknown");
        return Err(VoiceError::RuntimeUnavailable {
            engine: VoiceEngineKind::BuiltinSherpa.to_string(),
            detail: format!(
                "shared library '{}' is missing required Sherpa-ONNX C-API symbol '{sym}'",
                path.display()
            ),
        });
    }
    // SAFETY: POSIX guarantees `dlsym` returns a function pointer convertible to `T`
    // matching the documented Sherpa-ONNX C-API signature.
    Ok(unsafe { std::mem::transmute_copy(&ptr) })
}

/// Validates that a Sherpa-ONNX C-API version string is compatible with our `v2.0.4+` ABI
/// (`>= 2.0.4` and `< 3.0.0`).
#[cfg(any(unix, test))]
pub(crate) fn is_supported_sherpa_version(version: &str) -> bool {
    let core = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    let mut parts = core.split('.');
    let (Some(maj), Some(min), Some(pat)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let (Ok(major), Ok(minor), Ok(patch)) =
        (maj.parse::<u32>(), min.parse::<u32>(), pat.parse::<u32>())
    else {
        return false;
    };
    major == 2 && (minor > 0 || patch >= 4)
}

impl SherpaDynamicLibrary {
    /// Opens `path` and verifies that all required Sherpa-ONNX streaming C-API symbols exist
    /// and that the loaded library reports a compatible ABI version (`>= 2.0.4`, `< 3.0.0`).
    #[cfg(unix)]
    pub fn load(path: &Path) -> VoiceResult<Self> {
        use std::ffi::{CStr, CString};
        use std::os::unix::ffi::OsStrExt;

        let c_path = CString::new(path.as_os_str().as_bytes()).map_err(|_| {
            VoiceError::RuntimeUnavailable {
                engine: VoiceEngineKind::BuiltinSherpa.to_string(),
                detail: format!("library path '{}' contains a NUL byte", path.display()),
            }
        })?;

        // SAFETY: `c_path` is a valid NUL-terminated path passed to POSIX `dlopen`.
        let raw_handle =
            unsafe { libc::dlopen(c_path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if raw_handle.is_null() {
            return Err(VoiceError::RuntimeUnavailable {
                engine: VoiceEngineKind::BuiltinSherpa.to_string(),
                detail: format!("failed to load shared library '{}'", path.display()),
            });
        }
        let guard = DlHandleGuard(raw_handle);

        // SAFETY: `guard.0` is a valid `dlopen` handle; verify ABI version before using structs.
        let get_version: GetVersionStrFn =
            unsafe { resolve_symbol(guard.0, path, b"SherpaOnnxGetVersionStr\0")? };
        let version_ptr = unsafe { get_version() };
        let version_str = if version_ptr.is_null() {
            ""
        } else {
            unsafe { CStr::from_ptr(version_ptr) }
                .to_str()
                .unwrap_or("")
        };
        if !is_supported_sherpa_version(version_str) {
            return Err(VoiceError::RuntimeUnavailable {
                engine: VoiceEngineKind::BuiltinSherpa.to_string(),
                detail: format!(
                    "shared library '{}' reports unsupported Sherpa-ONNX C-API version '{}' \
                     (requires >= 2.0.4 and < 3.0.0)",
                    path.display(),
                    version_str
                ),
            });
        }

        // SAFETY: `guard.0` is a valid `dlopen` handle; every symbol name is NUL-terminated.
        let lib = unsafe {
            Self {
                handle: std::ptr::null_mut(),
                create_recognizer: resolve_symbol(
                    guard.0,
                    path,
                    b"SherpaOnnxCreateOnlineRecognizer\0",
                )?,
                destroy_recognizer: resolve_symbol(
                    guard.0,
                    path,
                    b"SherpaOnnxDestroyOnlineRecognizer\0",
                )?,
                create_stream: resolve_symbol(guard.0, path, b"SherpaOnnxCreateOnlineStream\0")?,
                destroy_stream: resolve_symbol(guard.0, path, b"SherpaOnnxDestroyOnlineStream\0")?,
                accept_waveform: resolve_symbol(
                    guard.0,
                    path,
                    b"SherpaOnnxOnlineStreamAcceptWaveform\0",
                )?,
                is_stream_ready: resolve_symbol(guard.0, path, b"SherpaOnnxIsOnlineStreamReady\0")?,
                decode_stream: resolve_symbol(guard.0, path, b"SherpaOnnxDecodeOnlineStream\0")?,
                get_result: resolve_symbol(guard.0, path, b"SherpaOnnxGetOnlineStreamResult\0")?,
                destroy_result: resolve_symbol(
                    guard.0,
                    path,
                    b"SherpaOnnxDestroyOnlineRecognizerResult\0",
                )?,
                input_finished: resolve_symbol(
                    guard.0,
                    path,
                    b"SherpaOnnxOnlineStreamInputFinished\0",
                )?,
                is_endpoint: resolve_symbol(guard.0, path, b"SherpaOnnxOnlineStreamIsEndpoint\0")?,
                reset: resolve_symbol(guard.0, path, b"SherpaOnnxOnlineStreamReset\0")?,
            }
        };

        Ok(Self {
            handle: guard.into_raw(),
            ..lib
        })
    }

    /// Unsupported on non-Unix targets until a Windows `LoadLibraryW` loader is added.
    #[cfg(not(unix))]
    pub fn load(path: &Path) -> VoiceResult<Self> {
        Err(VoiceError::RuntimeUnavailable {
            engine: VoiceEngineKind::BuiltinSherpa.to_string(),
            detail: format!(
                "dynamic loading of '{}' is not supported on '{}'",
                path.display(),
                std::env::consts::OS
            ),
        })
    }
}
