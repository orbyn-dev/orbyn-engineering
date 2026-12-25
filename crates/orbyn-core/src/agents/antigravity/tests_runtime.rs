use std::path::Path;
use std::sync::Arc;

use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::json;
use sha2::{Digest, Sha512};

use super::prepare_engine_launch;
use super::runtime::{
    AssetFormat, cli_target, extract_single_regular_file, is_compatible_version, parse_cli_release,
    parse_cli_version, remove_managed, resolve_managed, validate_initialize_response,
    verify_sha512_bytes, verify_sha512_file,
};
use super::runtime_install::activate_staged_release;
use crate::store::Store;
use crate::testing::TempDir;

#[test]
fn manifest_and_asset_url_allowlist_and_sha512_verification() {
    let payload = b"antigravity-test-binary";
    let digest_hex = crate::util::hex(&Sha512::digest(payload));
    assert_eq!(digest_hex.len(), 128);

    assert_eq!(
        cli_target("darwin", "arm64", false).as_deref(),
        Some("darwin_arm64")
    );
    assert_eq!(
        cli_target("linux", "x86_64", true).as_deref(),
        Some("linux_amd64_musl")
    );
    assert_eq!(
        cli_target("windows", "x64", false).as_deref(),
        Some("windows_amd64")
    );

    let manifest = json!({
        "version": "1.5.22",
        "url": "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.22-42/darwin-arm/cli_mac_arm64.tar.gz",
        "sha512": digest_hex.to_uppercase(),
    });
    let asset = parse_cli_release(&manifest, "darwin", "arm64", false).unwrap();
    assert_eq!(asset.version, "1.5.22");
    assert_eq!(asset.sha512, digest_hex);
    assert_eq!(asset.format, AssetFormat::TarGz);
    assert_eq!(asset.executable_name, "antigravity");

    let win_manifest = json!({
        "version": "1.5.22",
        "url": "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.22-42/windows-x64/cli_windows_x64.exe",
        "sha512": digest_hex,
    });
    let win_asset = parse_cli_release(&win_manifest, "windows", "x64", false).unwrap();
    assert_eq!(win_asset.format, AssetFormat::Executable);
    assert_eq!(win_asset.executable_name, "agy.exe");

    for bad_url in [
        "https://evil.example/antigravity-public/antigravity-cli/1.5.22-42/darwin-arm/cli_mac_arm64.tar.gz",
        "http://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.22-42/darwin-arm/cli_mac_arm64.tar.gz",
        "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.22-42/darwin-arm/cli_mac_arm64.tar.gz?evil=1",
        "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.22-abc/darwin-arm/cli_mac_arm64.tar.gz",
        "https://storage.googleapis.com/antigravity-public/antigravity-cli/1.5.22-42/linux-x64/cli_linux_x64.tar.gz",
    ] {
        let bad = json!({ "version": "1.5.22", "url": bad_url, "sha512": digest_hex });
        assert!(
            parse_cli_release(&bad, "darwin", "arm64", false).is_err(),
            "should reject {bad_url}"
        );
    }

    assert!(verify_sha512_bytes(payload, &digest_hex).is_ok());
    assert!(verify_sha512_bytes(b"tampered", &digest_hex).is_err());

    let dir = TempDir::new();
    let file_path = dir.path().join("bin");
    std::fs::write(&file_path, payload).unwrap();
    assert!(verify_sha512_file(&file_path, &digest_hex).is_ok());
    assert!(verify_sha512_file(&file_path, &"0".repeat(128)).is_err());
}

fn write_tar_gz(path: &Path, entries: &[(&str, tar::EntryType, &[u8])]) {
    let file = std::fs::File::create(path).unwrap();
    let gz = GzEncoder::new(file, Compression::default());
    let mut builder = tar::Builder::new(gz);
    for (name, kind, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(*kind);
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder.append_data(&mut header, name, *data).unwrap();
    }
    let gz = builder.into_inner().unwrap();
    gz.finish().unwrap();
}

#[test]
fn single_regular_file_tar_gz_extraction_and_acp_initialize_validation() {
    let dir = TempDir::new();
    let good_tar = dir.path().join("good.tar.gz");
    write_tar_gz(
        &good_tar,
        &[(
            "antigravity",
            tar::EntryType::Regular,
            b"#!/bin/sh\necho ok\n",
        )],
    );
    let out_exe = dir.path().join("antigravity");
    let bytes = extract_single_regular_file(&good_tar, "antigravity", &out_exe).unwrap();
    assert_eq!(bytes, 18);
    assert_eq!(std::fs::read(&out_exe).unwrap(), b"#!/bin/sh\necho ok\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&out_exe).unwrap().permissions().mode() & 0o777,
            0o755
        );
    }

    // Reject multi-file archive, wrong filename, or non-regular entry.
    let multi_tar = dir.path().join("multi.tar.gz");
    write_tar_gz(
        &multi_tar,
        &[
            ("antigravity", tar::EntryType::Regular, b"a"),
            ("extra", tar::EntryType::Regular, b"b"),
        ],
    );
    assert!(extract_single_regular_file(&multi_tar, "antigravity", &dir.path().join("m")).is_err());

    let wrong_name = dir.path().join("wrong.tar.gz");
    write_tar_gz(&wrong_name, &[("other", tar::EntryType::Regular, b"a")]);
    assert!(
        extract_single_regular_file(&wrong_name, "antigravity", &dir.path().join("w")).is_err()
    );

    // ACP initialize validation
    let valid_init = json!({
        "protocolVersion": 2,
        "agentInfo": { "name": "Antigravity ACP Server", "version": "1.5.22" },
        "agentCapabilities": { "loadSession": true, "sessionCapabilities": { "resume": {} }, "auth": { "logout": true } },
        "authMethods": [{ "id": "oauth-personal", "name": "Google" }]
    });
    assert!(validate_initialize_response(&valid_init, "1.5.22").is_ok());
    assert!(validate_initialize_response(&valid_init, "1.5.21").is_err());

    let mut missing_logout = valid_init.clone();
    missing_logout["agentCapabilities"]["auth"]["logout"] = json!(false);
    assert!(validate_initialize_response(&missing_logout, "1.5.22").is_err());

    let mut wrong_name_init = valid_init.clone();
    wrong_name_init["agentInfo"]["name"] = json!("Evil Server");
    assert!(validate_initialize_response(&wrong_name_init, "1.5.22").is_err());

    assert_eq!(parse_cli_version("agy_acp_server_1.5.1\n"), Some((1, 5, 1)));
    assert!(is_compatible_version("1.5.1"));
    assert!(!is_compatible_version("1.5.0"));
}

#[test]
fn managed_runtime_activation_resolution_removal_and_driver_wiring() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap());
    let managed_dir = super::runtime::managed_root_dir(dir.path());
    let versions_dir = managed_dir.join("versions");
    let staging = dir.path().join("staging");
    std::fs::create_dir_all(&versions_dir).unwrap();
    std::fs::create_dir_all(&staging).unwrap();

    let exe_name = super::runtime::cli_executable_name();
    let body = b"#!/bin/sh\necho 1.5.22\n";
    std::fs::write(staging.join(exe_name), body).unwrap();
    let release_id = "a".repeat(64);
    let activated = activate_staged_release(
        &managed_dir,
        &versions_dir,
        &staging,
        &release_id,
        "1.5.22",
        exe_name,
        body.len() as u64,
    )
    .unwrap();
    assert_eq!(activated.version.as_deref(), Some("1.5.22"));
    assert_eq!(
        resolve_managed(dir.path())
            .unwrap()
            .unwrap()
            .executable_path,
        activated.executable_path
    );

    let mut engine = orbyn_contracts::CustomEngine {
        id: "antigravity".into(),
        name: "Antigravity".into(),
        tier: orbyn_contracts::EngineTier::Acp,
        target: "nonexistent-agy-binary".into(),
        args: vec!["acp".into()],
    };
    let launch = prepare_engine_launch(dir.path(), &store, &mut engine).unwrap();
    assert_eq!(
        engine.target,
        activated.executable_path.to_string_lossy().into_owned()
    );
    assert!(engine.args.contains(&"--gemini-dir".to_owned()));
    assert!(engine.args.contains(&"antigravity-acp".to_owned()));
    assert!(launch.env.iter().any(|(k, _)| k == "GEMINI_HOME"));
    assert_eq!(launch.secret_auth_method, None);

    remove_managed(dir.path()).unwrap();
    assert!(resolve_managed(dir.path()).unwrap().is_none());
}

#[test]
fn prepare_engine_launch_omits_cli_flags_for_standalone_agy_acp_server() {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap());
    let server_bin = dir.path().join(if cfg!(windows) {
        "agy_acp_server.exe"
    } else {
        "agy_acp_server"
    });
    std::fs::copy(std::env::current_exe().unwrap(), &server_bin).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&server_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut engine = orbyn_contracts::CustomEngine {
        id: "antigravity".into(),
        name: "Antigravity".into(),
        tier: orbyn_contracts::EngineTier::Acp,
        target: server_bin.to_string_lossy().into_owned(),
        args: Vec::new(),
    };
    let launch = prepare_engine_launch(dir.path(), &store, &mut engine).unwrap();
    assert!(
        !engine
            .args
            .iter()
            .any(|a| a == "--gemini-dir" || a == "--app-data-dir"),
        "standalone agy_acp_server must not receive CLI-only flags: {:?}",
        engine.args
    );
    assert!(launch.env.iter().any(|(k, _)| k == "GEMINI_HOME"));

    let known = crate::agents::engines::known::known_engine("antigravity").unwrap();
    for cli in [
        "antigravity",
        "ANTIGRAVITY.EXE",
        "antigravity.cmd",
        "/data/tools/antigravity-acp/darwin-arm64/versions/abc/antigravity",
        "C:\\Antigravity\\antigravity.exe",
    ] {
        let custom = known.as_custom_for(cli);
        assert_eq!(custom.target, cli);
        assert_eq!(custom.args, ["acp"], "{cli}");
    }
}

#[test]
fn probe_version_blocking_times_out_on_hung_binary() {
    use std::time::{Duration, Instant};

    let dir = TempDir::new();
    #[cfg(unix)]
    let hung = {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.path().join("agy");
        std::fs::write(&path, "#!/bin/sh\nsleep 10\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    };
    #[cfg(windows)]
    let hung = {
        let path = dir.path().join("agy.cmd");
        std::fs::write(&path, "@ping -n 11 127.0.0.1 >nul\r\n").unwrap();
        path
    };

    let started = Instant::now();
    let version =
        super::runtime::probe_version_blocking_with_timeout(&hung, Duration::from_millis(100));
    assert_eq!(version, None);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "probe_version_blocking must bound hung binaries, took {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn antigravity_subprocesses_strip_orbyn_account_vault_and_session_secrets() {
    use std::ffi::OsString;
    use std::sync::OnceLock;
    use tokio::sync::{Mutex, MutexGuard};

    static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

    struct EnvGuard {
        saved: Vec<(&'static str, Option<OsString>)>,
        _lock: MutexGuard<'static, ()>,
    }

    impl EnvGuard {
        async fn set(pairs: &[(&'static str, &str)]) -> Self {
            let lock = ENV_LOCK.get_or_init(|| Mutex::new(())).lock().await;
            let mut saved = Vec::with_capacity(pairs.len());
            for &(k, v) in pairs {
                saved.push((k, std::env::var_os(k)));
                // SAFETY: ENV_LOCK serializes test mutations and Drop restores every variable.
                unsafe { std::env::set_var(k, v) };
            }
            Self { saved, _lock: lock }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (k, prev) in self.saved.drain(..).rev() {
                // SAFETY: ENV_LOCK is still held while restoring previous values.
                match prev {
                    Some(v) => unsafe { std::env::set_var(k, v) },
                    None => unsafe { std::env::remove_var(k) },
                }
            }
        }
    }

    let dir = TempDir::new();
    let profile = super::profile::prepare_profile(
        dir.path(),
        "env-scrub-test",
        &super::profile::AntigravityAuthConfig::personal(),
    )
    .unwrap();
    let args = super::profile::build_acp_args(&profile.gemini_home, None);

    let _guard = EnvGuard::set(&[
        ("ORBYN_ACCOUNT_TOKEN", "acct-secret-123"),
        ("ORBYN_VAULT_KEY", "vault-secret-456"),
        ("ORBYN_SESSION_TOKEN", "session-secret-789"),
        ("GEMINI_API_KEY", "ambient-gemini-key"),
    ])
    .await;

    let cmd = super::build_isolated_command(
        std::path::Path::new("agy"),
        &profile,
        super::profile::AntigravityAuthMethod::OauthPersonal,
        &args,
    );
    let configured: std::collections::HashMap<OsString, Option<OsString>> = cmd
        .as_std()
        .get_envs()
        .map(|(k, v)| (k.to_os_string(), v.map(std::ffi::OsStr::to_os_string)))
        .collect();
    for secret_key in [
        "ORBYN_ACCOUNT_TOKEN",
        "ORBYN_VAULT_KEY",
        "ORBYN_SESSION_TOKEN",
        "GEMINI_API_KEY",
    ] {
        assert!(
            configured
                .get(std::ffi::OsStr::new(secret_key))
                .and_then(|v| v.as_ref())
                .is_none(),
            "{secret_key} leaked into Antigravity command env"
        );
    }
    assert_eq!(
        configured
            .get(std::ffi::OsStr::new("GEMINI_HOME"))
            .and_then(|v| v.as_deref()),
        Some(profile.gemini_home.as_os_str())
    );

    // End-to-end spawn check on Unix across all 3 sites: `validate_acp_executable`,
    // `acp_logout`, and `start_login_process` must strip Orbyn secrets from spawned children.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let script = dir.path().join("fake-agy.sh");
        let body = r#"#!/bin/sh
if [ -n "${ORBYN_ACCOUNT_TOKEN:-}" ] || [ -n "${ORBYN_VAULT_KEY:-}" ] || [ -n "${ORBYN_SESSION_TOKEN:-}" ]; then
  exit 99
fi
for arg in "$@"; do
  if [ "$arg" = "--login" ]; then
    printf '{"token":"ok"}\n' > "$GEMINI_HOME/antigravity-acp/acp_token.json"
    exit 0
  fi
done
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":2,"agentInfo":{"name":"Antigravity ACP Server","version":"1.9.0"},"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{}},"auth":{"logout":true}},"authMethods":[{"id":"oauth-personal"}]}}'
      ;;
    *'"method":"logout"'*)
      printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{}}'
      exit 0
      ;;
  esac
done
"#;
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        super::validate_acp_executable(&script, "1.9.0")
            .await
            .expect("validate_acp_executable must strip Orbyn secrets from spawned child");
        super::auth::acp_logout(
            &script,
            &profile,
            super::profile::AntigravityAuthMethod::OauthPersonal,
        )
        .await
        .expect("acp_logout must strip Orbyn secrets from spawned child");
        let session = super::auth::start_login_process(
            &script,
            profile.clone(),
            super::profile::AntigravityAuthMethod::OauthPersonal,
        )
        .expect("start_login_process spawn");
        session
            .wait()
            .await
            .expect("start_login_process must strip Orbyn secrets from spawned child");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn download_and_install_offload_blocking_fs_off_tokio_worker() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let worker_tid = std::thread::current().id();
    let dir = TempDir::new();
    let script_body = concat!(
        "#!/bin/sh\n",
        "while IFS= read -r line; do\n",
        "  case \"$line\" in\n",
        "    *'\"method\":\"initialize\"'*) printf '%s\\n' ",
        "'{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":2,",
        "\"agentInfo\":{\"name\":\"Antigravity ACP Server\",\"version\":\"1.9.0\"},",
        "\"agentCapabilities\":{\"loadSession\":true,\"sessionCapabilities\":{\"resume\":{}},\"auth\":{\"logout\":true}},",
        "\"authMethods\":[{\"id\":\"oauth-personal\"}]}}'; exit 0;;\n",
        "  esac\n",
        "done\n"
    );
    let tar_path = dir.path().join("asset.tar.gz");
    let exe_name = super::runtime::cli_executable_name();
    write_tar_gz(
        &tar_path,
        &[(exe_name, tar::EntryType::Regular, script_body.as_bytes())],
    );
    let tar_bytes = std::fs::read(&tar_path).unwrap();
    let sha512 = crate::util::hex(&Sha512::digest(&tar_bytes));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = tar_bytes.clone();
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let mut req = [0u8; 1024];
            let _ = stream.read(&mut req).await;
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                served.len()
            );
            stream.write_all(header.as_bytes()).await.unwrap();
            stream.write_all(&served).await.unwrap();
            let _ = stream.shutdown().await;
        }
    });

    let asset = super::runtime::AntigravityCliReleaseAsset {
        version: "1.9.0".into(),
        url: format!("http://{addr}/asset.tar.gz"),
        sha512,
        format: AssetFormat::TarGz,
        executable_name: exe_name.to_owned(),
    };
    let http = reqwest::Client::new();

    // S015-F004: download_verified_asset offloads file writes + sync_all off the worker thread.
    let _ = super::runtime_install::take_blocking_io_threads();
    let dl_dest = dir.path().join("downloaded.tar.gz");
    let written = super::runtime_install::download_verified_asset(&http, &asset, &dl_dest)
        .await
        .expect("download_verified_asset");
    assert_eq!(written, tar_bytes.len() as u64);
    let (dl_tid, _) = super::runtime_install::take_blocking_io_threads();
    assert!(dl_tid.is_some(), "download writer should execute");
    assert_ne!(
        dl_tid,
        Some(worker_tid),
        "download_verified_asset must offload file I/O off the Tokio worker thread"
    );

    // S015-F005: install_asset offloads extraction/copy off the worker thread.
    #[cfg(unix)]
    {
        let installed = super::runtime_install::install_asset(dir.path(), &http, &asset)
            .await
            .expect("install_asset");
        assert_eq!(installed.version.as_deref(), Some("1.9.0"));
        let (install_dl_tid, unpack_tid) = super::runtime_install::take_blocking_io_threads();
        assert!(
            install_dl_tid.is_some(),
            "install download writer should execute"
        );
        assert_ne!(install_dl_tid, Some(worker_tid));
        assert!(unpack_tid.is_some(), "unpack should execute");
        assert_ne!(
            unpack_tid,
            Some(worker_tid),
            "install_asset must offload extraction/copy off the Tokio worker thread"
        );
        remove_managed(dir.path()).unwrap();
    }
    server.abort();

    // Stream error joins the blocking writer before returning so callers can remove staging safely.
    let err_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let err_addr = err_listener.local_addr().unwrap();
    let err_server = tokio::spawn(async move {
        if let Ok((mut stream, _)) = err_listener.accept().await {
            let mut req = [0u8; 1024];
            let _ = stream.read(&mut req).await;
            let _ = stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\npartial",
                )
                .await;
            let _ = stream.shutdown().await;
        }
    });
    let err_asset = super::runtime::AntigravityCliReleaseAsset {
        url: format!("http://{err_addr}/truncated.tar.gz"),
        ..asset
    };
    let truncated_dest = dir.path().join("truncated.tar.gz");
    let _ = super::runtime_install::take_blocking_io_threads();
    let err = super::runtime_install::download_verified_asset(&http, &err_asset, &truncated_dest)
        .await
        .expect_err("truncated response must return stream error");
    assert!(matches!(err, crate::error::CoreError::EngineUnavailable(_)));
    let (err_dl_tid, _) = super::runtime_install::take_blocking_io_threads();
    assert!(err_dl_tid.is_some());
    assert_ne!(err_dl_tid, Some(worker_tid));
    std::fs::remove_file(&truncated_dest).expect("writer must be joined before returning error");
    err_server.abort();
}
