use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{VoiceError, VoiceResult};

/// Embedded pinned voice model manifest compiled directly into the binary.
pub const EMBEDDED_MANIFEST_JSON: &str =
    include_str!("../../../scripts/voice/voice-models-manifest.json");

/// Environment variable that overrides the voice model search directory.
pub const MODEL_DIR_ENV_VAR: &str = "ORBYN_VOICE_MODEL_DIR";

/// Pack identifier for Silero VAD v5.
pub const SILERO_VAD_PACK_ID: &str = "silero-vad-v5";

/// Pack identifier for the default English streaming Zipformer int8 model.
pub const SHERPA_EN_PACK_ID: &str = "sherpa-zipformer-en-int8";

/// Pack identifier for the optional ZH+EN bilingual streaming Zipformer int8 model.
pub const SHERPA_BILINGUAL_PACK_ID: &str = "sherpa-zipformer-bilingual-zh-en-int8";

/// Pack identifier for the optional Pipecat Smart Turn v3 int8 acoustic+semantic turn detector.
pub const SMART_TURN_V3_PACK_ID: &str = "smart-turn-v3-int8";

const SUPPORTED_SCHEMA_VERSION: u32 = 1;
const SHA256_READ_BUFFER_BYTES: usize = 64 * 1024;

/// Top-level voice model manifest describing all pinned downloadable packs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceModelManifest {
    pub schema_version: u32,
    pub packs: Vec<VoiceModelPack>,
}

/// Logical pack of voice model files (e.g., Silero VAD or a Sherpa transducer set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceModelPack {
    pub id: String,
    pub name: String,
    pub description: String,
    pub required: bool,
    pub default: bool,
    pub approx_size_mb: u32,
    pub release_url: String,
    pub files: Vec<VoiceModelFile>,
}

/// Single file entry within a [`VoiceModelPack`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceModelFile {
    pub relative_path: String,
    pub role: String,
    pub url: String,
    pub size_bytes: u64,
    pub sha256: String,
}

/// Verified file path on disk whose SHA-256 digest matched the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedModelFile {
    pub role: String,
    pub relative_path: String,
    pub path: PathBuf,
    pub sha256: String,
}

/// Result of verifying all files in a [`VoiceModelPack`] under a model root directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedPack {
    pub pack_id: String,
    pub root_dir: PathBuf,
    pub files: Vec<VerifiedModelFile>,
}

impl VerifiedPack {
    /// Looks up a verified file path by its manifest `role` (e.g., `"encoder"`, `"tokens"`).
    pub fn file_by_role(&self, role: &str) -> Option<&Path> {
        self.files
            .iter()
            .find(|file| file.role == role)
            .map(|file| file.path.as_path())
    }
}

/// Resolves candidate voice model directories in strict precedence order:
/// 1. Explicit override (`VoiceConfig.model_dir`)
/// 2. `ORBYN_VOICE_MODEL_DIR` environment variable (if non-empty)
/// 3. `<app_resources_dir>/models/voice` (when supplied)
/// 4. `~/.orbyn/models/voice`
#[derive(Debug, Clone, Default)]
pub struct ModelDirResolver {
    explicit_dir: Option<PathBuf>,
    app_resources_dir: Option<PathBuf>,
    env_override: Option<Option<PathBuf>>,
    home_override: Option<Option<PathBuf>>,
}

impl ModelDirResolver {
    /// Creates a resolver using the live process environment and user home directory.
    pub fn new(explicit_dir: Option<PathBuf>) -> Self {
        Self {
            explicit_dir,
            app_resources_dir: None,
            env_override: None,
            home_override: None,
        }
    }

    /// Configures the optional `<app_resources>/models/voice` search directory.
    pub fn with_app_resources_dir(mut self, app_resources_dir: impl Into<PathBuf>) -> Self {
        self.app_resources_dir = Some(app_resources_dir.into());
        self
    }

    #[cfg(test)]
    pub(crate) fn with_overrides(
        explicit_dir: Option<PathBuf>,
        env_dir: Option<PathBuf>,
        app_resources_dir: Option<PathBuf>,
        home_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            explicit_dir,
            app_resources_dir,
            env_override: Some(env_dir),
            home_override: Some(home_dir),
        }
    }

    /// Returns candidate model directories ordered from highest to lowest priority.
    pub fn candidate_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        let mut seen = HashSet::new();

        let mut push_unique = |path: PathBuf| {
            if !path.as_os_str().is_empty() && seen.insert(path.clone()) {
                dirs.push(path);
            }
        };

        if let Some(explicit) = &self.explicit_dir {
            push_unique(explicit.clone());
        }

        let env_dir = match &self.env_override {
            Some(override_val) => override_val.clone(),
            None => std::env::var_os(MODEL_DIR_ENV_VAR)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
        };
        if let Some(dir) = env_dir {
            push_unique(dir);
        }

        if let Some(resources) = &self.app_resources_dir {
            push_unique(resources.join("models").join("voice"));
        }

        let home_dir = match &self.home_override {
            Some(override_val) => override_val.clone(),
            None => default_home_dir(),
        };
        if let Some(home) = home_dir {
            push_unique(home.join(".orbyn").join("models").join("voice"));
        }

        dirs
    }
}

fn default_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
}

impl VoiceModelManifest {
    /// Parses and validates the embedded `scripts/voice-models-manifest.json`.
    pub fn load_embedded() -> VoiceResult<Self> {
        Self::from_str_json(EMBEDDED_MANIFEST_JSON)
    }

    /// Alias for [`Self::load_embedded`].
    pub fn embedded() -> VoiceResult<Self> {
        Self::load_embedded()
    }

    /// Parses and validates a voice model manifest from JSON text.
    pub fn from_str_json(json: &str) -> VoiceResult<Self> {
        let manifest: Self =
            serde_json::from_str(json).map_err(|err| VoiceError::Manifest(err.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Finds a pack definition by its unique identifier.
    pub fn pack(&self, pack_id: &str) -> Option<&VoiceModelPack> {
        self.packs.iter().find(|pack| pack.id == pack_id)
    }

    /// Verifies that every file in `pack_id` exists under `dir` and matches its pinned SHA-256.
    pub fn verify_pack(&self, pack_id: &str, dir: &Path) -> VoiceResult<VerifiedPack> {
        let pack = self
            .pack(pack_id)
            .ok_or_else(|| VoiceError::Manifest(format!("unknown voice model pack '{pack_id}'")))?;

        let mut missing_files = Vec::new();
        for file in &pack.files {
            let full_path = dir.join(&file.relative_path);
            if !full_path.is_file() {
                missing_files.push(file.relative_path.clone());
            }
        }

        if !missing_files.is_empty() {
            return Err(VoiceError::ModelMissing {
                pack_id: pack_id.to_string(),
                missing_files,
                searched_dirs: vec![dir.to_path_buf()],
            });
        }

        let mut verified_files = Vec::with_capacity(pack.files.len());
        for file in &pack.files {
            let full_path = dir.join(&file.relative_path);
            let actual = sha256_file(&full_path)?;
            let expected = file.sha256.to_ascii_lowercase();
            if actual != expected {
                return Err(VoiceError::ChecksumMismatch {
                    file: file.relative_path.clone(),
                    expected,
                    actual,
                });
            }
            verified_files.push(VerifiedModelFile {
                role: file.role.clone(),
                relative_path: file.relative_path.clone(),
                path: full_path,
                sha256: actual,
            });
        }

        Ok(VerifiedPack {
            pack_id: pack.id.clone(),
            root_dir: dir.to_path_buf(),
            files: verified_files,
        })
    }

    /// Searches all candidate directories from `resolver` in priority order and returns
    /// the first directory where `pack_id` passes full SHA-256 verification.
    pub fn resolve_pack(
        &self,
        pack_id: &str,
        resolver: &ModelDirResolver,
    ) -> VoiceResult<VerifiedPack> {
        let pack = self
            .pack(pack_id)
            .ok_or_else(|| VoiceError::Manifest(format!("unknown voice model pack '{pack_id}'")))?;
        let candidate_dirs = resolver.candidate_dirs();

        let mut last_missing: Vec<String> =
            pack.files.iter().map(|f| f.relative_path.clone()).collect();

        for dir in &candidate_dirs {
            match self.verify_pack(pack_id, dir) {
                Ok(verified) => return Ok(verified),
                Err(VoiceError::ModelMissing { missing_files, .. }) => {
                    last_missing = missing_files;
                }
                Err(other) => return Err(other),
            }
        }

        Err(VoiceError::ModelMissing {
            pack_id: pack_id.to_string(),
            missing_files: last_missing,
            searched_dirs: candidate_dirs,
        })
    }

    fn validate(&self) -> VoiceResult<()> {
        if self.schema_version != SUPPORTED_SCHEMA_VERSION {
            return Err(VoiceError::Manifest(format!(
                "unsupported schema_version {} (expected {SUPPORTED_SCHEMA_VERSION})",
                self.schema_version
            )));
        }
        if self.packs.is_empty() {
            return Err(VoiceError::Manifest(
                "manifest must define at least one pack".to_string(),
            ));
        }

        let mut seen_ids = HashSet::new();
        for pack in &self.packs {
            if pack.id.trim().is_empty() {
                return Err(VoiceError::Manifest(
                    "pack id must not be empty".to_string(),
                ));
            }
            if !seen_ids.insert(pack.id.as_str()) {
                return Err(VoiceError::Manifest(format!(
                    "duplicate pack id '{}'",
                    pack.id
                )));
            }
            if pack.files.is_empty() {
                return Err(VoiceError::Manifest(format!(
                    "pack '{}' must define at least one file",
                    pack.id
                )));
            }
            for file in &pack.files {
                validate_relative_path(&file.relative_path)?;
                if !is_valid_sha256_hex(&file.sha256) {
                    return Err(VoiceError::Manifest(format!(
                        "invalid sha256 '{}' for file '{}'",
                        file.sha256, file.relative_path
                    )));
                }
            }
        }
        Ok(())
    }
}

/// Computes the lowercase hex SHA-256 digest of a file using streaming 64 KiB reads.
pub fn sha256_file(path: &Path) -> VoiceResult<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(SHA256_READ_BUFFER_BYTES, file);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; SHA256_READ_BUFFER_BYTES];

    loop {
        let read = reader.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }

    Ok(encode_hex_lower(&hasher.finalize()))
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn validate_relative_path(rel: &str) -> VoiceResult<()> {
    if rel.trim().is_empty() || rel.contains('\\') || rel.contains(':') {
        return Err(VoiceError::Manifest(format!(
            "file relative_path '{rel}' must be a safe relative path"
        )));
    }
    let path = Path::new(rel);
    if path.is_absolute()
        || path.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::RootDir | Component::Prefix(_)
            )
        })
    {
        return Err(VoiceError::Manifest(format!(
            "file relative_path '{rel}' must be a safe relative path"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::*;

    fn test_manifest_for_file(rel_path: &str, bytes: &[u8]) -> VoiceModelManifest {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let sha = encode_hex_lower(&hasher.finalize());
        VoiceModelManifest {
            schema_version: 1,
            packs: vec![VoiceModelPack {
                id: "test-pack".to_string(),
                name: "Test Pack".to_string(),
                description: "Unit test pack".to_string(),
                required: true,
                default: true,
                approx_size_mb: 1,
                release_url: "https://example.invalid/test".to_string(),
                files: vec![VoiceModelFile {
                    relative_path: rel_path.to_string(),
                    role: "vad".to_string(),
                    url: "https://example.invalid/test.onnx".to_string(),
                    size_bytes: bytes.len() as u64,
                    sha256: sha,
                }],
            }],
        }
    }

    #[test]
    fn embedded_manifest_parses_and_has_valid_packs() {
        let manifest = VoiceModelManifest::load_embedded().expect("embedded manifest should parse");
        assert_eq!(manifest.schema_version, 1);
        assert_eq!(manifest.packs.len(), 4);
        let vad = manifest.pack(SILERO_VAD_PACK_ID).expect("silero-vad-v5");
        assert!(vad.required && vad.default && vad.files.len() == 1);
        let en = manifest.pack(SHERPA_EN_PACK_ID).expect("sherpa-en");
        assert!(en.required && en.default && en.files.len() == 4);
        let bi = manifest.pack(SHERPA_BILINGUAL_PACK_ID).expect("sherpa-bi");
        assert!(!bi.required && !bi.default && bi.files.len() == 4);
        let st = manifest.pack(SMART_TURN_V3_PACK_ID).expect("smart-turn-v3");
        assert!(!st.required && !st.default && st.approx_size_mb == 9 && st.files.len() == 1);
        assert_eq!(st.files[0].role, "turn_detector");
        assert_eq!(st.files[0].size_bytes, 8_679_182);
        assert_eq!(
            st.files[0].sha256,
            "2bb026316b14a660486a75b1733cd3fbab8c2fd0314dc9af7be49f8cca967e4f"
        );
        for pack in &manifest.packs {
            for file in &pack.files {
                assert!(is_valid_sha256_hex(&file.sha256), "{}", file.relative_path);
            }
        }
    }

    #[test]
    fn model_dir_resolver_preserves_strict_precedence() {
        let resolver = ModelDirResolver::with_overrides(
            Some(PathBuf::from("/explicit/models")),
            Some(PathBuf::from("/env/models")),
            Some(PathBuf::from("/app/resources")),
            Some(PathBuf::from("/home/alice")),
        );

        let dirs = resolver.candidate_dirs();
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("/explicit/models"),
                PathBuf::from("/env/models"),
                PathBuf::from("/app/resources/models/voice"),
                PathBuf::from("/home/alice/.orbyn/models/voice"),
            ]
        );
    }

    #[test]
    fn verify_pack_passes_on_matching_sha256() {
        let dir = tempdir().expect("tempdir");
        let payload = b"synthetic onnx model weights";
        let file_path = dir.path().join("silero_vad.onnx");
        fs::write(&file_path, payload).expect("write payload");

        let manifest = test_manifest_for_file("silero_vad.onnx", payload);
        let verified = manifest
            .verify_pack("test-pack", dir.path())
            .expect("pack should verify");
        assert_eq!(verified.pack_id, "test-pack");
        assert_eq!(verified.file_by_role("vad"), Some(file_path.as_path()));
    }

    #[test]
    fn verify_pack_reports_missing_file() {
        let dir = tempdir().expect("tempdir");
        let manifest = test_manifest_for_file("silero_vad.onnx", b"expected");

        let err = manifest
            .verify_pack("test-pack", dir.path())
            .expect_err("should fail when file is missing");
        match err {
            VoiceError::ModelMissing {
                pack_id,
                missing_files,
                searched_dirs,
            } => {
                assert_eq!(pack_id, "test-pack");
                assert_eq!(missing_files, vec!["silero_vad.onnx".to_string()]);
                assert_eq!(searched_dirs, vec![dir.path().to_path_buf()]);
            }
            other => panic!("expected ModelMissing, got {other:?}"),
        }
    }

    #[test]
    fn verify_pack_reports_checksum_mismatch_on_tampered_file() {
        let dir = tempdir().expect("tempdir");
        let manifest = test_manifest_for_file("silero_vad.onnx", b"original-bytes");
        fs::write(dir.path().join("silero_vad.onnx"), b"tampered-bytes").expect("write tampered");

        let err = manifest
            .verify_pack("test-pack", dir.path())
            .expect_err("tampered file must fail checksum");
        match err {
            VoiceError::ChecksumMismatch {
                file,
                expected,
                actual,
            } => {
                assert_eq!(file, "silero_vad.onnx");
                assert_ne!(expected, actual);
                assert_eq!(expected.len(), 64);
                assert_eq!(actual.len(), 64);
            }
            other => panic!("expected ChecksumMismatch, got {other:?}"),
        }
    }

    #[test]
    fn resolve_pack_searches_fallback_dirs_and_lists_all_when_missing() {
        let first = tempdir().expect("first");
        let second = tempdir().expect("second");
        let payload = b"model-payload";
        let manifest = test_manifest_for_file("model.onnx", payload);

        let resolver = ModelDirResolver::with_overrides(
            Some(first.path().to_path_buf()),
            Some(second.path().to_path_buf()),
            None,
            None,
        );

        let err = manifest
            .resolve_pack("test-pack", &resolver)
            .expect_err("missing in both dirs");
        match err {
            VoiceError::ModelMissing { searched_dirs, .. } => {
                assert_eq!(
                    searched_dirs,
                    vec![first.path().to_path_buf(), second.path().to_path_buf()]
                );
            }
            other => panic!("expected ModelMissing, got {other:?}"),
        }

        fs::write(second.path().join("model.onnx"), payload).expect("write in second dir");
        let verified = manifest
            .resolve_pack("test-pack", &resolver)
            .expect("should resolve from second dir");
        assert_eq!(verified.root_dir, second.path());
    }

    #[test]
    fn from_str_json_rejects_unsupported_schema_version_and_unsafe_paths() {
        let mut bad_schema = test_manifest_for_file("silero_vad.onnx", b"ok");
        bad_schema.schema_version = 99;
        let err = VoiceModelManifest::from_str_json(&serde_json::to_string(&bad_schema).unwrap())
            .expect_err("schema_version 99 must be rejected");
        assert!(matches!(err, VoiceError::Manifest(msg) if msg.contains("schema_version")));

        for unsafe_path in ["../evil.bin", "sub/../../evil.bin", "/abs/evil.bin"] {
            let bad_path = test_manifest_for_file(unsafe_path, b"ok");
            let err = VoiceModelManifest::from_str_json(&serde_json::to_string(&bad_path).unwrap())
                .expect_err("unsafe relative_path must be rejected");
            assert!(
                matches!(err, VoiceError::Manifest(msg) if msg.contains("safe relative path")),
                "{unsafe_path} should fail safe relative path check"
            );
        }
    }
}
