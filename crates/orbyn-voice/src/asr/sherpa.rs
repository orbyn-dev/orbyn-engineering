use std::collections::HashSet;
use std::path::PathBuf;

use crate::asr::{AsrStream, VoiceEngine};
use crate::error::{VoiceError, VoiceResult};
use crate::models::{
    ModelDirResolver, SHERPA_BILINGUAL_PACK_ID, SHERPA_EN_PACK_ID, VerifiedPack, VoiceModelManifest,
};
use crate::types::{AsrCapabilities, VoiceEngineKind};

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

    /// Returns candidate filesystem paths searched for the Sherpa-ONNX C API shared library.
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

        for dir in self.resolver.candidate_dirs() {
            push_unique(dir.join(SHERPA_LIB_FILENAME));
        }

        if let Some(resources) = &self.app_resources_dir {
            push_unique(resources.join("lib").join(SHERPA_LIB_FILENAME));
        }

        paths
    }

    /// Attempts to locate and probe the Sherpa-ONNX C API dynamic library at runtime.
    pub fn probe_runtime_library(&self) -> VoiceResult<PathBuf> {
        let candidates = self.candidate_library_paths();
        for candidate in &candidates {
            if candidate.is_file() && can_dlopen_library(candidate) {
                return Ok(candidate.clone());
            }
        }

        Err(VoiceError::RuntimeUnavailable {
            engine: VoiceEngineKind::BuiltinSherpa.to_string(),
            detail: format!(
                "shared library '{SHERPA_LIB_FILENAME}' was not found or could not be loaded \
                 (checked {candidates:?}; set {SHERPA_LIB_ENV_VAR} or install the bundled runtime)"
            ),
        })
    }
}

#[cfg(unix)]
fn can_dlopen_library(path: &std::path::Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c_path` is a valid NUL-terminated path passed to POSIX `dlopen`.
    // We immediately close the handle if loading succeeds, performing no symbol calls.
    unsafe {
        let handle = libc::dlopen(c_path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
        if handle.is_null() {
            false
        } else {
            libc::dlclose(handle);
            true
        }
    }
}

#[cfg(not(unix))]
fn can_dlopen_library(_path: &std::path::Path) -> bool {
    false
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
        // Verified model files and a loadable shared library are necessary but not
        // sufficient: availability must match whether a live stream can actually start.
        self.start_stream("availability-probe", "en-US").is_ok()
    }

    fn start_stream(&self, _session_id: &str, locale: &str) -> VoiceResult<Box<dyn AsrStream>> {
        let models = self.resolve_model_paths(locale)?;
        let lib_path = self.probe_runtime_library()?;

        // Models are verified and the C API library is loadable; FFI recognizer binding
        // is intentionally deferred until the pinned sherpa-onnx C-API ABI is bundled.
        Err(VoiceError::RuntimeUnavailable {
            engine: VoiceEngineKind::BuiltinSherpa.to_string(),
            detail: format!(
                "verified pack '{}' ({}) and found runtime '{}', but native C-API stream \
                 binding is not yet enabled in this build",
                models.pack_id,
                models.encoder.display(),
                lib_path.display()
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use sha2::{Digest, Sha256};
    use tempfile::tempdir;

    use super::*;
    use crate::models::{VoiceModelFile, VoiceModelPack};

    fn sha256_hex(bytes: &[u8]) -> String {
        let digest = Sha256::digest(bytes);
        digest.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn synthetic_sherpa_manifest(pack_id: &str, dir: &std::path::Path) -> VoiceModelManifest {
        let entries = [
            ("encoder", "pack/encoder.int8.onnx", b"enc-bytes".as_slice()),
            ("decoder", "pack/decoder.int8.onnx", b"dec-bytes".as_slice()),
            ("joiner", "pack/joiner.int8.onnx", b"joi-bytes".as_slice()),
            ("tokens", "pack/tokens.txt", b"<blk> 0\n".as_slice()),
        ];

        fs::create_dir_all(dir.join("pack")).expect("create pack subdir");
        let files = entries
            .iter()
            .map(|(role, rel, bytes)| {
                fs::write(dir.join(rel), bytes).expect("write model file");
                VoiceModelFile {
                    relative_path: (*rel).to_string(),
                    role: (*role).to_string(),
                    url: format!("https://example.invalid/{rel}"),
                    size_bytes: bytes.len() as u64,
                    sha256: sha256_hex(bytes),
                }
            })
            .collect();

        VoiceModelManifest {
            schema_version: 1,
            packs: vec![VoiceModelPack {
                id: pack_id.to_string(),
                name: "Synthetic Sherpa".to_string(),
                description: "Test pack".to_string(),
                required: true,
                default: true,
                approx_size_mb: 1,
                release_url: "https://example.invalid/release".to_string(),
                files,
            }],
        }
    }

    #[test]
    fn selects_pack_id_from_locale() {
        assert_eq!(
            BuiltinSherpaBackend::pack_id_for_locale("en-US"),
            SHERPA_EN_PACK_ID
        );
        assert_eq!(
            BuiltinSherpaBackend::pack_id_for_locale("en"),
            SHERPA_EN_PACK_ID
        );
        assert_eq!(
            BuiltinSherpaBackend::pack_id_for_locale("zh-CN"),
            SHERPA_BILINGUAL_PACK_ID
        );
        assert_eq!(
            BuiltinSherpaBackend::pack_id_for_locale("ZH_tw"),
            SHERPA_BILINGUAL_PACK_ID
        );
    }

    #[test]
    fn reports_expected_capabilities() {
        let resolver = ModelDirResolver::with_overrides(None, None, None, None);
        let backend = BuiltinSherpaBackend::new(resolver, None).expect("init backend");
        let caps = backend.capabilities();

        assert_eq!(caps.engine, VoiceEngineKind::BuiltinSherpa);
        assert!(caps.streaming_partials);
        assert!(caps.offline);
        assert!(caps.requires_model_files);
        assert!(caps.supported_locales.iter().any(|l| l == "en-US"));
        assert!(caps.supported_locales.iter().any(|l| l == "zh-CN"));
    }

    #[test]
    fn missing_models_returns_actionable_model_missing_error() {
        let empty = tempdir().expect("tempdir");
        let resolver =
            ModelDirResolver::with_overrides(Some(empty.path().to_path_buf()), None, None, None);
        let backend = BuiltinSherpaBackend::new(resolver, None).expect("init backend");

        let err = backend
            .resolve_model_paths("en-US")
            .expect_err("empty dir should fail with ModelMissing");
        match err {
            VoiceError::ModelMissing {
                pack_id,
                missing_files,
                searched_dirs,
            } => {
                assert_eq!(pack_id, SHERPA_EN_PACK_ID);
                assert_eq!(missing_files.len(), 4);
                assert_eq!(searched_dirs, vec![empty.path().to_path_buf()]);
            }
            other => panic!("expected ModelMissing, got {other:?}"),
        }
    }

    #[test]
    fn resolves_verified_sherpa_model_paths() {
        let dir = tempdir().expect("tempdir");
        let manifest = synthetic_sherpa_manifest(SHERPA_EN_PACK_ID, dir.path());
        let resolver =
            ModelDirResolver::with_overrides(Some(dir.path().to_path_buf()), None, None, None);
        let backend = BuiltinSherpaBackend::with_manifest(manifest, resolver, None);

        let resolved = backend
            .resolve_model_paths("en-US")
            .expect("synthetic pack should verify");
        assert_eq!(resolved.pack_id, SHERPA_EN_PACK_ID);
        assert!(resolved.encoder.ends_with("encoder.int8.onnx"));
        assert!(resolved.decoder.ends_with("decoder.int8.onnx"));
        assert!(resolved.joiner.ends_with("joiner.int8.onnx"));
        assert!(resolved.tokens.ends_with("tokens.txt"));
    }

    #[test]
    fn availability_reflects_start_stream_capability() {
        let dir = tempdir().expect("tempdir");
        let manifest = synthetic_sherpa_manifest(SHERPA_EN_PACK_ID, dir.path());
        let resolver =
            ModelDirResolver::with_overrides(Some(dir.path().to_path_buf()), None, None, None);
        let backend = BuiltinSherpaBackend::with_manifest(manifest, resolver, None);

        let can_start = backend.start_stream("availability-probe", "en-US").is_ok();
        assert_eq!(backend.is_available(), can_start);
        assert!(
            !backend.is_available(),
            "native C-API stream binding is still stubbed"
        );
    }
}
