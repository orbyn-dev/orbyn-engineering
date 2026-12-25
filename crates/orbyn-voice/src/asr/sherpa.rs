use std::collections::HashSet;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};

use crate::asr::sherpa_ffi::{
    SherpaDynamicLibrary, SherpaOnnxOnlineRecognizer, SherpaOnnxOnlineRecognizerConfig,
    SherpaOnnxOnlineStream,
};
use crate::asr::{AsrStream, VoiceEngine};
use crate::error::{VoiceError, VoiceResult};
use crate::models::{
    ModelDirResolver, SHERPA_BILINGUAL_PACK_ID, SHERPA_EN_PACK_ID, VerifiedPack, VoiceModelManifest,
};
use crate::types::{
    AsrCapabilities, FinalTranscript, PartialTranscript, TARGET_SAMPLE_RATE_HZ, VoiceEngineKind,
};

/// Environment variable pointing directly to `libsherpa-onnx-c-api.{dylib,so,dll}`.
pub const SHERPA_LIB_ENV_VAR: &str = "ORBYN_SHERPA_ONNX_LIB";

/// Platform-specific shared library filename for the Sherpa-ONNX C API.
#[cfg(target_os = "macos")]
pub const SHERPA_LIB_FILENAME: &str = "libsherpa-onnx-c-api.dylib";
#[cfg(target_os = "linux")]
pub const SHERPA_LIB_FILENAME: &str = "libsherpa-onnx-c-api.so";
#[cfg(windows)]
pub const SHERPA_LIB_FILENAME: &str = "sherpa-onnx-c-api.dll";
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
pub const SHERPA_LIB_FILENAME: &str = "libsherpa-onnx-c-api.so";

/// Normalizes 16-bit signed PCM samples into floating-point samples in `[-1.0, 1.0)`.
pub fn pcm16_to_f32(samples: &[i16]) -> Vec<f32> {
    samples
        .iter()
        .map(|&sample| f32::from(sample) / 32_768.0)
        .collect()
}

/// Verified on-disk paths for a Sherpa-ONNX streaming transducer pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSherpaModelPaths {
    pub pack_id: String,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub joiner: PathBuf,
    pub tokens: PathBuf,
}

impl ResolvedSherpaModelPaths {
    fn from_verified_pack(pack: VerifiedPack) -> VoiceResult<Self> {
        let missing_role = |role: &str| {
            VoiceError::Manifest(format!(
                "pack '{}' is missing required '{}' file entry",
                pack.pack_id, role
            ))
        };

        let encoder = pack
            .file_by_role("encoder")
            .ok_or_else(|| missing_role("encoder"))?
            .to_path_buf();
        let decoder = pack
            .file_by_role("decoder")
            .ok_or_else(|| missing_role("decoder"))?
            .to_path_buf();
        let joiner = pack
            .file_by_role("joiner")
            .ok_or_else(|| missing_role("joiner"))?
            .to_path_buf();
        let tokens = pack
            .file_by_role("tokens")
            .ok_or_else(|| missing_role("tokens"))?
            .to_path_buf();

        Ok(Self {
            pack_id: pack.pack_id,
            encoder,
            decoder,
            joiner,
            tokens,
        })
    }
}

/// Built-in offline streaming ASR backend backed by Sherpa-ONNX transducer models.
///
/// Model files are located through [`ModelDirResolver`] and strictly SHA-256 verified
/// against [`VoiceModelManifest`]. The native `libsherpa-onnx-c-api` shared library is
/// discovered dynamically at runtime so `cargo build` and `cargo test` never require
/// external C libraries or pre-downloaded `.onnx` weights.
#[derive(Debug, Clone)]
pub struct BuiltinSherpaBackend {
    manifest: VoiceModelManifest,
    resolver: ModelDirResolver,
    app_resources_dir: Option<PathBuf>,
}

impl BuiltinSherpaBackend {
    /// Creates a backend using the embedded manifest and the supplied model resolver.
    pub fn new(
        resolver: ModelDirResolver,
        app_resources_dir: Option<PathBuf>,
    ) -> VoiceResult<Self> {
        let manifest = VoiceModelManifest::load_embedded()?;
        Ok(Self {
            manifest,
            resolver,
            app_resources_dir,
        })
    }

    /// Creates a backend with an explicit manifest (useful for tests and custom packs).
    pub fn with_manifest(
        manifest: VoiceModelManifest,
        resolver: ModelDirResolver,
        app_resources_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            manifest,
            resolver,
            app_resources_dir,
        }
    }

    /// Selects the Sherpa model pack identifier for the requested BCP-47 locale.
    pub fn pack_id_for_locale(locale: &str) -> &'static str {
        let normalized = locale.trim().to_ascii_lowercase();
        if normalized == "zh" || normalized.starts_with("zh-") || normalized.starts_with("zh_") {
            SHERPA_BILINGUAL_PACK_ID
        } else {
            SHERPA_EN_PACK_ID
        }
    }

    /// Resolves and SHA-256-verifies the transducer model files for `locale`.
    pub fn resolve_model_paths(&self, locale: &str) -> VoiceResult<ResolvedSherpaModelPaths> {
        let pack_id = Self::pack_id_for_locale(locale);
        let verified = self.manifest.resolve_pack(pack_id, &self.resolver)?;
        ResolvedSherpaModelPaths::from_verified_pack(verified)
    }

    /// Returns trusted candidate paths searched for the Sherpa-ONNX C API shared library.
    ///
    /// Never searches writable or user-supplied model directories (`resolver.candidate_dirs()`).
    pub fn candidate_library_paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        let mut seen = HashSet::new();
        let mut push_unique = |path: PathBuf| {
            if !path.as_os_str().is_empty() && seen.insert(path.clone()) {
                paths.push(path);
            }
        };

        if let Some(env_path) = std::env::var_os(SHERPA_LIB_ENV_VAR).filter(|v| !v.is_empty()) {
            push_unique(PathBuf::from(env_path));
        }

        if let Some(resources) = &self.app_resources_dir {
            push_unique(resources.join("lib").join(SHERPA_LIB_FILENAME));
        }

        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            push_unique(dir.join(SHERPA_LIB_FILENAME));
            push_unique(dir.join("lib").join(SHERPA_LIB_FILENAME));
        }

        push_unique(PathBuf::from(SHERPA_LIB_FILENAME));

        paths
    }

    /// Attempts to locate and verify the Sherpa-ONNX C API dynamic library and its symbols.
    pub fn probe_runtime_library(&self) -> VoiceResult<PathBuf> {
        let candidates = self.candidate_library_paths();
        let mut last_load_error: Option<VoiceError> = None;

        for candidate in &candidates {
            let is_bare_name = candidate.parent().is_none_or(|p| p.as_os_str().is_empty());
            if is_bare_name || candidate.is_file() {
                match SherpaDynamicLibrary::load(candidate) {
                    Ok(_lib) => return Ok(candidate.clone()),
                    Err(err) => {
                        if !is_bare_name {
                            last_load_error = Some(err);
                        }
                    }
                }
            }
        }

        if let Some(err) = last_load_error {
            return Err(err);
        }

        Err(VoiceError::RuntimeUnavailable {
            engine: VoiceEngineKind::BuiltinSherpa.to_string(),
            detail: format!(
                "shared library '{SHERPA_LIB_FILENAME}' was not found \
                 (checked {candidates:?}; set {SHERPA_LIB_ENV_VAR} or install the bundled runtime)"
            ),
        })
    }

    /// Returns `None` when verified model files and `libsherpa-onnx-c-api` (with required
    /// C-API symbols) are present for `locale`, or an actionable error message otherwise.
    pub fn availability_error(&self, locale: &str) -> Option<String> {
        if let Err(err) = self.resolve_model_paths(locale) {
            return Some(err.to_string());
        }
        if let Err(err) = self.probe_runtime_library() {
            return Some(err.to_string());
        }
        None
    }
}

impl VoiceEngine for BuiltinSherpaBackend {
    fn kind(&self) -> VoiceEngineKind {
        VoiceEngineKind::BuiltinSherpa
    }

    fn capabilities(&self) -> AsrCapabilities {
        AsrCapabilities {
            engine: VoiceEngineKind::BuiltinSherpa,
            streaming_partials: true,
            offline: true,
            requires_model_files: true,
            supported_locales: vec![
                "en-US".to_string(),
                "en-GB".to_string(),
                "en".to_string(),
                "zh-CN".to_string(),
                "zh-TW".to_string(),
                "zh".to_string(),
            ],
        }
    }

    fn is_available(&self) -> bool {
        self.availability_error("en-US").is_none()
    }

    fn start_stream(&self, session_id: &str, locale: &str) -> VoiceResult<Box<dyn AsrStream>> {
        let models = self.resolve_model_paths(locale)?;
        let lib_path = self.probe_runtime_library()?;
        let lib = SherpaDynamicLibrary::load(&lib_path)?;
        let stream = BuiltinSherpaStream::new(session_id, locale, &models, lib)?;
        Ok(Box::new(stream))
    }
}

/// Live Sherpa-ONNX streaming recognizer session backed by `libsherpa-onnx-c-api`.
pub struct BuiltinSherpaStream {
    session_id: String,
    locale: String,
    sequence: u64,
    last_timestamp_ms: u64,
    last_text: String,
    committed_segments: Vec<String>,
    cancelled: bool,
    stream: *const SherpaOnnxOnlineStream,
    recognizer: *const SherpaOnnxOnlineRecognizer,
    lib: SherpaDynamicLibrary,
}

// SAFETY: `BuiltinSherpaStream` owns its recognizer, stream, and library handle exclusively
// and is only accessed through `&mut self` across thread boundaries.
unsafe impl Send for BuiltinSherpaStream {}

impl BuiltinSherpaStream {
    fn new(
        session_id: &str,
        locale: &str,
        models: &ResolvedSherpaModelPaths,
        lib: SherpaDynamicLibrary,
    ) -> VoiceResult<Self> {
        let encoder = path_to_cstring(&models.encoder)?;
        let decoder = path_to_cstring(&models.decoder)?;
        let joiner = path_to_cstring(&models.joiner)?;
        let tokens = path_to_cstring(&models.tokens)?;
        let provider = CString::new("cpu").expect("static cstring");
        let decoding_method = CString::new("greedy_search").expect("static cstring");
        let empty = CString::new("").expect("static cstring");

        let config = SherpaOnnxOnlineRecognizerConfig::transducer(
            TARGET_SAMPLE_RATE_HZ as i32,
            encoder.as_ptr(),
            decoder.as_ptr(),
            joiner.as_ptr(),
            tokens.as_ptr(),
            provider.as_ptr(),
            decoding_method.as_ptr(),
            empty.as_ptr(),
        );

        // SAFETY: All `CString` pointers in `config` live across `create_recognizer`.
        let recognizer = unsafe { (lib.create_recognizer)(&config) };
        if recognizer.is_null() {
            return Err(VoiceError::Asr(format!(
                "Sherpa-ONNX failed to initialize recognizer for pack '{}'",
                models.pack_id
            )));
        }

        // SAFETY: `recognizer` is non-null and valid.
        let stream = unsafe { (lib.create_stream)(recognizer) };
        if stream.is_null() {
            // SAFETY: Clean up `recognizer` before returning so nothing leaks.
            unsafe { (lib.destroy_recognizer)(recognizer) };
            return Err(VoiceError::Asr(format!(
                "Sherpa-ONNX failed to allocate online stream for pack '{}'",
                models.pack_id
            )));
        }

        Ok(Self {
            session_id: session_id.to_owned(),
            locale: locale.to_owned(),
            sequence: 0,
            last_timestamp_ms: 0,
            last_text: String::new(),
            committed_segments: Vec::new(),
            cancelled: false,
            stream,
            recognizer,
            lib,
        })
    }

    /// Feeds 16 kHz mono signed 16-bit PCM frames by normalizing to `f32` first.
    pub fn push_pcm16(
        &mut self,
        samples: &[i16],
        timestamp_ms: u64,
    ) -> VoiceResult<Option<PartialTranscript>> {
        let normalized = pcm16_to_f32(samples);
        self.push_audio(&normalized, timestamp_ms)
    }

    fn decode_ready_frames(&self) {
        // SAFETY: `self.recognizer` and `self.stream` are non-null until `Drop`.
        while unsafe { (self.lib.is_stream_ready)(self.recognizer, self.stream) } != 0 {
            unsafe { (self.lib.decode_stream)(self.recognizer, self.stream) };
        }
    }

    fn read_stream_text(&self) -> String {
        // SAFETY: `self.recognizer` and `self.stream` are valid; result is freed below.
        let result_ptr = unsafe { (self.lib.get_result)(self.recognizer, self.stream) };
        if result_ptr.is_null() {
            return String::new();
        }
        let text = unsafe {
            let text_ptr = (*result_ptr).text;
            if text_ptr.is_null() {
                String::new()
            } else {
                CStr::from_ptr(text_ptr).to_string_lossy().trim().to_owned()
            }
        };
        unsafe { (self.lib.destroy_result)(result_ptr) };
        text
    }

    fn combine_text(&self, active_segment: &str) -> String {
        let mut parts: Vec<&str> = self
            .committed_segments
            .iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .collect();
        if !active_segment.is_empty() {
            parts.push(active_segment);
        }
        parts.join(" ")
    }
}

impl Drop for BuiltinSherpaStream {
    fn drop(&mut self) {
        // SAFETY: Destroy stream before recognizer, and both before `self.lib` drops (`dlclose`).
        unsafe {
            if !self.stream.is_null() {
                (self.lib.destroy_stream)(self.stream);
                self.stream = std::ptr::null();
            }
            if !self.recognizer.is_null() {
                (self.lib.destroy_recognizer)(self.recognizer);
                self.recognizer = std::ptr::null();
            }
        }
    }
}

impl AsrStream for BuiltinSherpaStream {
    fn push_audio(
        &mut self,
        samples: &[f32],
        timestamp_ms: u64,
    ) -> VoiceResult<Option<PartialTranscript>> {
        if self.cancelled || samples.is_empty() {
            return Ok(None);
        }
        let count = i32::try_from(samples.len())
            .map_err(|_| VoiceError::Asr("audio chunk exceeds Sherpa-ONNX frame limit".into()))?;
        self.last_timestamp_ms = timestamp_ms;

        // SAFETY: `samples` is valid for `count` `f32` elements and `self.stream` is live.
        unsafe {
            (self.lib.accept_waveform)(
                self.stream,
                TARGET_SAMPLE_RATE_HZ as i32,
                samples.as_ptr(),
                count,
            );
        }
        self.decode_ready_frames();

        let segment = self.read_stream_text();
        let is_endpoint = unsafe { (self.lib.is_endpoint)(self.recognizer, self.stream) } != 0;
        let combined = if is_endpoint {
            if !segment.is_empty() {
                self.committed_segments.push(segment);
            }
            unsafe { (self.lib.reset)(self.recognizer, self.stream) };
            self.combine_text("")
        } else {
            self.combine_text(&segment)
        };

        if combined.is_empty() || (combined == self.last_text && !is_endpoint) {
            return Ok(None);
        }
        self.last_text = combined.clone();
        self.sequence += 1;
        Ok(Some(PartialTranscript {
            session_id: self.session_id.clone(),
            sequence: self.sequence,
            text: combined,
            is_stable: is_endpoint,
            elapsed_ms: timestamp_ms,
        }))
    }

    fn finish(&mut self) -> VoiceResult<FinalTranscript> {
        let text = if self.cancelled {
            String::new()
        } else {
            // SAFETY: `self.stream` and `self.recognizer` are live until `Drop`.
            unsafe { (self.lib.input_finished)(self.stream) };
            self.decode_ready_frames();
            let tail = self.read_stream_text();
            self.combine_text(&tail)
        };
        Ok(FinalTranscript {
            session_id: self.session_id.clone(),
            text,
            duration_ms: self.last_timestamp_ms,
            engine: VoiceEngineKind::BuiltinSherpa,
            locale: self.locale.clone(),
        })
    }

    fn cancel(&mut self) {
        self.cancelled = true;
        if !self.stream.is_null() && !self.recognizer.is_null() {
            // SAFETY: Both handles are valid until `Drop`.
            unsafe { (self.lib.reset)(self.recognizer, self.stream) };
        }
    }
}

fn path_to_cstring(path: &Path) -> VoiceResult<CString> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        CString::new(path.as_os_str().as_bytes())
            .map_err(|_| VoiceError::Asr(format!("path '{}' contains a NUL byte", path.display())))
    }
    #[cfg(not(unix))]
    {
        CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| VoiceError::Asr(format!("path '{}' contains a NUL byte", path.display())))
    }
}

#[cfg(test)]
#[path = "sherpa_tests.rs"]
mod tests;
