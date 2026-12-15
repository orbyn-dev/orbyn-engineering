use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::json;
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
use super::runtime::{activate_staged_release, remove_managed, resolve_managed};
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
