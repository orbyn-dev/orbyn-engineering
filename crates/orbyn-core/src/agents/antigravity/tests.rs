use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::json;
use sha2::{Digest, Sha512};
use zeroize::Zeroizing;

use super::auth::{
    ANTIGRAVITY_AUTH_STDOUT_PREFIX, ConfigureAntigravityAuth, OAuthRedirectKind,
    extract_authorization_url_line, is_logout_prompt, parse_antigravity_authorization_url,
    parse_login_response,
};
use super::profile::{
    AntigravityAuthConfig, AntigravityAuthMethod, DEFAULT_INSTANCE_ID, DEFAULT_SSH_CONNECTION,
    REMOVED_ENV_KEYS, build_acp_args, build_spawn_env, prepare_profile, resolve_ca_bundle_for,
    resolve_instance_dirs,
};
use super::runtime::{
    AssetFormat, activate_staged_release, cli_target, extract_single_regular_file,
    is_compatible_version, parse_cli_release, parse_cli_version, remove_managed, resolve_managed,
    validate_initialize_response, verify_sha512_bytes, verify_sha512_file,
};
use super::{AntigravityManager, prepare_engine_launch};
use crate::credentials::{Credentials, DEV_SERVICE, Failure, SecretBackend};
use crate::store::Store;
use crate::testing::TempDir;

#[derive(Default)]
struct MemoryKeychain {
    items: Mutex<HashMap<(String, String), Vec<u8>>>,
}

impl SecretBackend for MemoryKeychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        Ok(self
            .items
            .lock()
            .unwrap()
            .get(&(service.into(), account.into()))
            .cloned()
            .map(Zeroizing::new))
    }
    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        self.items
            .lock()
            .unwrap()
            .insert((service.into(), account.into()), bytes.to_vec());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        self.items
            .lock()
            .unwrap()
            .remove(&(service.into(), account.into()));
        Ok(())
    }
}

fn test_manager(dir: &TempDir) -> (AntigravityManager, Arc<Store>, Credentials) {
    let store = Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap());
    let creds = Credentials::new(Arc::new(MemoryKeychain::default()), DEV_SERVICE);
    let mgr = AntigravityManager::new(
        dir.path().to_path_buf(),
        store.clone(),
        creds.clone(),
        reqwest::Client::new(),
    );
    (mgr, store, creds)
}

#[test]
fn isolated_profile_dir_is_0700_and_settings_json_holds_zero_secrets() {
    let dir = TempDir::new();
    let (mgr, _, _) = test_manager(&dir);
    let secret = "AIzaSyTestSecretKey987654321";

    let status = mgr
        .configure_auth(
            DEFAULT_INSTANCE_ID,
            &ConfigureAntigravityAuth {
                method: AntigravityAuthMethod::GeminiApiKey,
                gcp_project: String::new(),
                gcp_location: String::new(),
                api_key: Some(secret.to_owned()),
            },
        )
        .unwrap();
    assert!(status.signed_in);
    assert!(status.gemini_key_saved);
    assert!(!status.vertex_key_saved);
    assert!(!format!("{status:?}").contains(secret));

    let dirs = resolve_instance_dirs(dir.path(), DEFAULT_INSTANCE_ID);
    assert!(dirs.profile.is_dir());
    assert!(dirs.acp_dir.is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let p_mode = std::fs::metadata(&dirs.profile)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let a_mode = std::fs::metadata(&dirs.acp_dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let s_mode = std::fs::metadata(&dirs.settings_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(p_mode, 0o700);
        assert_eq!(a_mode, 0o700);
        assert_eq!(s_mode, 0o600);
    }

    let settings = std::fs::read_to_string(&dirs.settings_path).unwrap();
    assert!(!settings.contains(secret));
    let parsed: serde_json::Value = serde_json::from_str(&settings).unwrap();
    assert_eq!(parsed, json!({ "auth": { "type": "gemini-api-key" } }));

    // Case-only differences stay isolated in separate SHA-256 directories.
    assert_ne!(
        resolve_instance_dirs(dir.path(), "Work").profile,
        resolve_instance_dirs(dir.path(), "work").profile
    );
}

#[test]
fn spawn_env_strips_all_18_ambient_vars_and_injects_isolated_env_and_keychain_secret() {
    let dir = TempDir::new();
    let (mgr, _, _) = test_manager(&dir);
    let profile =
        prepare_profile(dir.path(), "inst-1", &AntigravityAuthConfig::personal()).unwrap();

    let mut base_env: Vec<(String, String)> = REMOVED_ENV_KEYS
        .iter()
        .map(|k| ((*k).to_owned(), format!("ambient-{k}")))
        .collect();
    base_env.push(("PATH".into(), "/usr/bin".into()));
    base_env.push(("gemini_api_key".into(), "lowercase-ambient".into()));

    let env_map: HashMap<String, String> = build_spawn_env(
        &profile,
        &base_env,
        AntigravityAuthMethod::OauthPersonal,
        None,
    )
    .into_iter()
    .collect();

    assert_eq!(env_map.get("PATH").map(String::as_str), Some("/usr/bin"));
    assert_eq!(
        env_map.get("GEMINI_HOME"),
        Some(&profile.gemini_home.to_string_lossy().into_owned())
    );
    assert_eq!(
        env_map
            .get("AGY_ACP_FORCE_FILE_STORAGE")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        env_map
            .get("AGY_CLI_DISABLE_AUTO_UPDATE")
            .map(String::as_str),
        Some("true")
    );
    assert_eq!(
        env_map.get("PYTHONUNBUFFERED").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        env_map.get("ELECTRON_RUN_AS_NODE").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        env_map.get("SSH_CONNECTION").map(String::as_str),
        Some(DEFAULT_SSH_CONNECTION)
    );
    for stripped in [
        "GOOGLE_API_KEY",
        "GOOGLE_APPLICATION_CREDENTIALS",
        "GOOGLE_CLOUD_PROJECT",
        "GOOGLE_CLOUD_LOCATION",
        "GOOGLE_CLOUD_QUOTA_PROJECT",
        "GOOGLE_GENAI_USE_VERTEXAI",
        "GCLOUD_PROJECT",
        "CLOUDSDK_CORE_PROJECT",
        "AGY_ACP_CCPA_PROJECT",
        "AGY_ACP_ENABLE_OAUTH",
        "BROWSER",
        "CHROME_CRASHPAD_PIPE_NAME",
        "gemini_api_key",
    ] {
        assert!(!env_map.contains_key(stripped), "key {stripped} leaked");
    }

    let args = build_acp_args(&profile.gemini_home, None);
    assert_eq!(
        args,
        vec![
            "acp",
            "--gemini-dir",
            profile.gemini_home.to_str().unwrap(),
            "--app-data-dir",
            "antigravity-acp"
        ]
    );

    // Keychain injection for Vertex AI (`antigravity-vertex` -> `GOOGLE_API_KEY`)
    let vertex_secret = "vertex-secret-xyz";
    mgr.configure_auth(
        "vertex-inst",
        &ConfigureAntigravityAuth {
            method: AntigravityAuthMethod::AgentPlatform,
            gcp_project: "my-gcp-proj".into(),
            gcp_location: "us-central1".into(),
            api_key: Some(vertex_secret.into()),
        },
    )
    .unwrap();
    let launch = mgr.prepare_launch("vertex-inst").unwrap();
    assert!(!format!("{launch:?}").contains(vertex_secret));
    let launch_env: HashMap<String, String> = launch.env.into_iter().collect();
    assert_eq!(
        launch_env.get("GOOGLE_API_KEY").map(String::as_str),
        Some(vertex_secret)
    );
    assert!(!launch_env.contains_key("GEMINI_API_KEY"));

    // Linux CA bundle resolution when SSL_CERT_FILE/DIR are absent.
    let ca = resolve_ca_bundle_for(true, Some(Path::new("/nix/store/ca.crt")), |p| {
        p == Path::new("/nix/store/ca.crt")
    });
    assert_eq!(ca.as_deref(), Some(Path::new("/nix/store/ca.crt")));
    assert_eq!(
        resolve_ca_bundle_for(false, Some(Path::new("/nix/store/ca.crt")), |_| true),
        None
    );
}

#[tokio::test]
async fn all_four_auth_methods_configure_and_logout_clears_tokens_and_keychain() {
    let dir = TempDir::new();
    let (mgr, store, creds) = test_manager(&dir);

    // 1. oauth-personal
    let s1 = mgr
        .configure_auth(
            "p1",
            &ConfigureAntigravityAuth {
                method: AntigravityAuthMethod::OauthPersonal,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!s1.signed_in);
    let dirs1 = resolve_instance_dirs(dir.path(), "p1");
    std::fs::write(&dirs1.token_path, r#"{"token":"fake"}"#).unwrap();
    assert!(mgr.auth_status("p1").signed_in);

    // 2. oauth-business (requires GCP project + location)
    assert!(
        mgr.configure_auth(
            "b1",
            &ConfigureAntigravityAuth {
                method: AntigravityAuthMethod::OauthBusiness,
                gcp_project: "proj-only".into(),
                gcp_location: String::new(),
                api_key: None,
            },
        )
        .is_err()
    );
    let s2 = mgr
        .configure_auth(
            "b1",
            &ConfigureAntigravityAuth {
                method: AntigravityAuthMethod::OauthBusiness,
                gcp_project: "enterprise-proj".into(),
                gcp_location: "us-central1".into(),
                api_key: None,
            },
        )
        .unwrap();
    assert_eq!(s2.gcp_project, "enterprise-proj");
    assert_eq!(s2.gcp_location, "us-central1");
    let business_settings =
        std::fs::read_to_string(resolve_instance_dirs(dir.path(), "b1").settings_path).unwrap();
    assert!(business_settings.contains("oauth-business"));
    assert!(business_settings.contains("enterprise-proj"));

    // 3. gemini-api-key (requires key in keychain)
    assert!(
        mgr.configure_auth(
            "g1",
            &ConfigureAntigravityAuth {
                method: AntigravityAuthMethod::GeminiApiKey,
                ..Default::default()
            },
        )
        .is_err()
    );
    mgr.configure_auth(
        "g1",
        &ConfigureAntigravityAuth {
            method: AntigravityAuthMethod::GeminiApiKey,
            api_key: Some("AIzaGeminiKey1".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(mgr.auth_status("g1").gemini_key_saved);

    // 4. agent-platform (Vertex AI ADC without key, when GCP project+location set)
    let s4 = mgr
        .configure_auth(
            "v1",
            &ConfigureAntigravityAuth {
                method: AntigravityAuthMethod::AgentPlatform,
                gcp_project: "vertex-proj".into(),
                gcp_location: "europe-west1".into(),
                api_key: None,
            },
        )
        .unwrap();
    assert!(s4.signed_in);
    assert!(!s4.vertex_key_saved);

    // Logout clears local token file & keychain entries.
    assert!(is_logout_prompt("  /logout ", false));
    assert!(!is_logout_prompt("/logout", true));
    let out = mgr.logout("p1", Some("/nonexistent/agy")).await.unwrap();
    assert!(!out.token_file_present);
    assert!(!out.signed_in);
    assert!(!out.gemini_key_saved);
    assert!(!out.vertex_key_saved);
    assert_eq!(
        creds.status("antigravity-gemini", true),
        Ok(crate::credentials::Status::NotSaved)
    );
    assert_eq!(
        store
            .setting("engine_credentials.antigravity-gemini")
            .unwrap()
            .as_deref(),
        Some("0")
    );
}

#[test]
fn oauth_url_validation_accepts_google_and_rejects_evil_urls() {
    let loopback = "https://accounts.google.com/o/oauth2/v2/auth?response_type=code&client_id=abc&redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2F&state=xyz123";
    let parsed_loopback =
        parse_antigravity_authorization_url(loopback, OAuthRedirectKind::Loopback).unwrap();
    assert_eq!(parsed_loopback.state, "xyz123");
    assert_eq!(parsed_loopback.redirect_uri, "http://127.0.0.1:49152/");

    let code_url = "https://accounts.google.com/o/oauth2/auth?response_type=code&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&state=state-abc";
    let parsed_code =
        parse_antigravity_authorization_url(code_url, OAuthRedirectKind::Code).unwrap();
    assert_eq!(
        extract_authorization_url_line(&format!("{ANTIGRAVITY_AUTH_STDOUT_PREFIX}{code_url}\n")),
        Some(code_url)
    );
    assert_eq!(
        parse_login_response(&parsed_code, "4/0A-plain_auth_code").as_deref(),
        Some("4/0A-plain_auth_code")
    );
    let callback_page = "https://antigravity.google/oauth-callback?state=state-abc&code=4/0Acode";
    assert_eq!(
        parse_login_response(&parsed_code, callback_page).as_deref(),
        Some(callback_page)
    );
    assert_eq!(
        parse_login_response(
            &parsed_code,
            "https://antigravity.google/oauth-callback?state=wrong&code=4/0Acode"
        ),
        None
    );

    for evil in [
        "https://evil.example.com/o/oauth2/v2/auth?response_type=code&redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2F&state=xyz",
        "http://accounts.google.com/o/oauth2/v2/auth?response_type=code&redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2F&state=xyz",
        "https://user@accounts.google.com/o/oauth2/v2/auth?response_type=code&redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2F&state=xyz",
        "https://accounts.google.com/o/oauth2/v2/auth?response_type=code&redirect_uri=http%3A%2F%2F127.0.0.1%3A80%2F&state=xyz",
        "https://accounts.google.com/o/oauth2/v2/auth?response_type=code&redirect_uri=https%3A%2F%2Fevil.example%2F&state=xyz",
        "https://accounts.google.com/o/oauth2/v2/auth?response_type=token&redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2F&state=xyz",
        "https://accounts.google.com/o/oauth2/v2/auth?response_type=code&redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2F&state=xyz#frag",
        "https://accounts.google.com/o/oauth2/v2/auth?response_type=code&redirect_uri=http%3A%2F%2F127.0.0.1%3A49152%2F&state=a&state=b",
    ] {
        assert!(
            parse_antigravity_authorization_url(evil, OAuthRedirectKind::Loopback).is_err(),
            "should reject {evil}"
        );
    }
}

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
    let creds = Credentials::new(Arc::new(MemoryKeychain::default()), DEV_SERVICE);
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
    let env = prepare_engine_launch(dir.path(), &store, &creds, &mut engine).unwrap();
    assert_eq!(
        engine.target,
        activated.executable_path.to_string_lossy().into_owned()
    );
    assert!(engine.args.contains(&"--gemini-dir".to_owned()));
    assert!(engine.args.contains(&"antigravity-acp".to_owned()));
    assert!(env.iter().any(|(k, _)| k == "GEMINI_HOME"));

    remove_managed(dir.path()).unwrap();
    assert!(resolve_managed(dir.path()).unwrap().is_none());
}
