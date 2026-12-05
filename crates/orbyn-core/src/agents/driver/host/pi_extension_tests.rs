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
    let options = options::pi(&spec_in(dir.path()), "pi", &[]).unwrap();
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
    let options = options::pi(&spec_in(dir.path()), "pi", &[]).unwrap();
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
fn a_run_without_an_mcp_endpoint_sends_no_extension() {
    let dir = TempDir::new();
    let mut spec = spec_in(dir.path());
    spec.mcp_url = None;
    let options = options::pi(&spec, "pi", &[]).unwrap();
    for key in ["extensionPath", "extensionSha256", "extensionEnv"] {
        assert!(options.get(key).is_none(), "{key}");
    }
    assert!(!dir.path().join("orbyn-mcp.mjs").exists());
}

#[test]
fn an_extension_that_cannot_be_written_fails_the_run_instead_of_dropping_the_tools() {
    let dir = TempDir::new();
    let blocker = dir.path().join("file");
    std::fs::write(&blocker, b"x").unwrap();
    // The run folder is a file, so nothing can be written inside it.
    let error = options::pi(&spec_in(&blocker), "pi", &[]).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("could not prepare its tools for Pi")
    );
}
