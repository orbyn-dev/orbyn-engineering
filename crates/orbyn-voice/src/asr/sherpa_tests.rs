use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};
use tempfile::tempdir;

use super::*;
use crate::asr::sherpa_ffi::is_supported_sherpa_version;
use crate::models::{VoiceModelFile, VoiceModelPack};

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn synthetic_sherpa_manifest(pack_id: &str, dir: &Path) -> VoiceModelManifest {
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
fn pcm16_to_f32_normalizes_expected_boundaries() {
    let normalized = pcm16_to_f32(&[i16::MIN, -16_384, 0, 16_384, i16::MAX]);
    assert!((normalized[0] - (-1.0)).abs() < 1e-6);
    assert!((normalized[1] - (-0.5)).abs() < 1e-6);
    assert_eq!(normalized[2], 0.0);
    assert!((normalized[3] - 0.5).abs() < 1e-6);
    assert!((normalized[4] - (32_767.0 / 32_768.0)).abs() < 1e-6);
}

#[test]
fn missing_models_vs_missing_library_return_distinct_actionable_errors() {
    let empty = tempdir().expect("tempdir");
    let empty_resolver =
        ModelDirResolver::with_overrides(Some(empty.path().to_path_buf()), None, None, None);
    let missing_models_backend =
        BuiltinSherpaBackend::new(empty_resolver, None).expect("init backend");

    let model_err = missing_models_backend
        .availability_error("en-US")
        .expect("missing models should report error");
    assert!(
        model_err.contains("missing required files"),
        "expected missing model message, got: {model_err}"
    );
    assert!(!missing_models_backend.is_available());

    let with_models = tempdir().expect("tempdir");
    let manifest = synthetic_sherpa_manifest(SHERPA_EN_PACK_ID, with_models.path());
    let model_resolver =
        ModelDirResolver::with_overrides(Some(with_models.path().to_path_buf()), None, None, None);
    let missing_lib_backend = BuiltinSherpaBackend::with_manifest(manifest, model_resolver, None);

    let lib_err = missing_lib_backend
        .availability_error("en-US")
        .expect("missing shared library should report error");
    assert!(
        lib_err.contains(SHERPA_LIB_FILENAME),
        "expected missing library message mentioning {SHERPA_LIB_FILENAME}, got: {lib_err}"
    );
    assert!(!missing_lib_backend.is_available());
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
fn sherpa_abi_version_parser_enforces_supported_range() {
    assert!(is_supported_sherpa_version("2.0.4"));
    assert!(is_supported_sherpa_version("2.0.5"));
    assert!(is_supported_sherpa_version("2.1.0"));
    assert!(is_supported_sherpa_version("v2.10.3-rc1"));
    assert!(!is_supported_sherpa_version("2.0.3"));
    assert!(!is_supported_sherpa_version("1.12.23"));
    assert!(!is_supported_sherpa_version("3.0.0"));
    assert!(!is_supported_sherpa_version(""));
    assert!(!is_supported_sherpa_version("not-a-version"));
}

#[test]
fn candidate_library_paths_excludes_untrusted_model_dirs() {
    let dir = tempdir().expect("tempdir");
    let resolver =
        ModelDirResolver::with_overrides(Some(dir.path().to_path_buf()), None, None, None);
    let backend = BuiltinSherpaBackend::new(resolver, None).expect("init backend");
    let candidates = backend.candidate_library_paths();
    assert!(
        !candidates.contains(&dir.path().join(SHERPA_LIB_FILENAME)),
        "must never dlopen from untrusted model_dir"
    );
    assert!(
        candidates.contains(&PathBuf::from(SHERPA_LIB_FILENAME)),
        "expected bare OS library search name fallback"
    );
}

#[test]
fn invalid_shared_library_fails_dlopen_or_symbol_resolution() {
    let dir = tempdir().expect("tempdir");
    let lib_dir = dir.path().join("lib");
    fs::create_dir_all(&lib_dir).expect("create lib subdir");
    let bogus_lib = lib_dir.join(SHERPA_LIB_FILENAME);
    fs::write(&bogus_lib, b"not a valid shared library").expect("write bogus lib");

    let err = SherpaDynamicLibrary::load(&bogus_lib)
        .err()
        .expect("bogus library must fail to load");
    assert!(matches!(err, VoiceError::RuntimeUnavailable { .. }));

    let manifest = synthetic_sherpa_manifest(SHERPA_EN_PACK_ID, dir.path());
    let resolver =
        ModelDirResolver::with_overrides(Some(dir.path().to_path_buf()), None, None, None);
    let backend =
        BuiltinSherpaBackend::with_manifest(manifest, resolver, Some(dir.path().to_path_buf()));
    assert!(!backend.is_available());
    let probe_err = backend
        .probe_runtime_library()
        .expect_err("bogus library must fail probe");
    assert!(matches!(probe_err, VoiceError::RuntimeUnavailable { .. }));

    #[cfg(unix)]
    {
        let system_lib = [
            "/lib/x86_64-linux-gnu/libc.so.6",
            "/lib/aarch64-linux-gnu/libc.so.6",
            "/usr/lib/libSystem.B.dylib",
        ]
        .iter()
        .map(Path::new)
        .find(|p| p.is_file());
        if let Some(lib_path) = system_lib {
            let sym_err = SherpaDynamicLibrary::load(lib_path)
                .err()
                .expect("system libc must fail Sherpa symbol resolution");
            assert!(
                sym_err
                    .to_string()
                    .contains("missing required Sherpa-ONNX C-API symbol"),
                "expected missing symbol error, got: {sym_err}"
            );
        }
    }
}
