use super::*;
use crate::agents::driver::host::{options, support::run_spec};
use crate::testing::TempDir;

fn spec_in(dir: &Path) -> crate::agents::driver::RunSpec {
    let mut spec = run_spec();
    spec.run_dir = dir.to_path_buf();
    spec.mcp_url = Some("http://127.0.0.1:7/mcp/secret-token".into());
    spec
}

#[test]
fn the_extension_file_is_the_built_in_source_with_its_own_hash_and_never_holds_the_token() {
    let dir = TempDir::new();
    let options = options::pi(&spec_in(dir.path()), "pi", &[], &Default::default()).unwrap();
    let path = PathBuf::from(options["extensionPath"].as_str().unwrap());
    assert_eq!(path, dir.path().join("orbyn-mcp.mjs"));
    let written = std::fs::read(&path).unwrap();
    assert_eq!(options["extensionSha256"], sha256_hex(&written));
    assert_eq!(written, SOURCE.as_bytes());
    assert!(!String::from_utf8(written).unwrap().contains("secret-token"));
}

#[test]
fn the_token_is_only_in_the_owner_only_endpoint_file_and_never_in_the_options() {
    let dir = TempDir::new();
    let options = options::pi(&spec_in(dir.path()), "pi", &[], &Default::default()).unwrap();
    assert!(!options.to_string().contains("secret-token"));
    let file = PathBuf::from(
        options["extensionEnv"]["ORBYN_PI_MCP_ENDPOINT_FILE"]
            .as_str()
            .unwrap(),
    );
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "http://127.0.0.1:7/mcp/secret-token"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [&file, &dir.path().join("orbyn-mcp.mjs")] {
            let mode = std::fs::metadata(path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{}", path.display());
        }
    }
}

#[test]
fn a_run_without_an_mcp_endpoint_still_installs_the_extension_without_an_endpoint_file() {
    let dir = TempDir::new();
    let mut spec = spec_in(dir.path());
    spec.mcp_url = None;
    let options = options::pi(&spec, "pi", &[], &Default::default()).unwrap();
    let path = PathBuf::from(options["extensionPath"].as_str().unwrap());
    assert_eq!(path, dir.path().join("orbyn-mcp.mjs"));
    assert_eq!(
        options["extensionSha256"],
        sha256_hex(&std::fs::read(&path).unwrap())
    );
    assert!(options.get("extensionEnv").is_none());
    assert!(!dir.path().join("acp-mcp-endpoint").exists());
}

#[test]
fn an_extension_that_cannot_be_written_fails_the_run_instead_of_dropping_the_tools() {
    let dir = TempDir::new();
    let blocker = dir.path().join("file");
    std::fs::write(&blocker, b"x").unwrap();
    // The run folder is a file, so nothing can be written inside it.
    let error = options::pi(&spec_in(&blocker), "pi", &[], &Default::default()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("could not prepare its tools for Pi")
    );
}

#[test]
fn the_built_in_extension_includes_permission_gate_compaction_service_tier_and_suggestion_guard() {
    for needle in [
        "ORBYN_PI_RUNTIME_MODE",
        "ORBYN_PI_SUGGESTION_GUARD",
        "ORBYN_PI_MCP_ENDPOINT_FILE",
        "orbyn-runtime-mode",
        "orbyn-service-tier",
        "orbyn-prepared-compaction",
        "orbyn-compaction-point",
        "normalizeRuntimeMode",
        "isWorkspaceEdit",
    ] {
        assert!(
            SOURCE.contains(needle),
            "built-in pi/extension.mjs must include {needle}"
        );
    }
}

#[test]
fn pi_options_forward_runtime_mode_and_service_tier() {
    use orbyn_contracts::PermissionMode;

    let dir = TempDir::new();
    for (mode, expected) in [
        (PermissionMode::Supervised, "supervised"),
        (PermissionMode::Auto, "supervised"),
        (PermissionMode::AutoEdits, "auto-edits"),
        (PermissionMode::FullAccess, "full-access"),
        (PermissionMode::NoApprovals, "full-access"),
    ] {
        let mut spec = spec_in(dir.path());
        spec.mcp_url = None;
        spec.mode = mode;
        spec.options.insert("serviceTier".into(), "priority".into());
        let opts = options::pi(&spec, "pi", &[], &Default::default()).unwrap();
        assert_eq!(opts["runtimeMode"], expected, "mode={mode:?}");
        assert_eq!(opts["serviceTier"], "priority");
    }
}
