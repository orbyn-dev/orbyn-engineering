use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::json;
use zeroize::Zeroizing;

use super::auth::{
    ANTIGRAVITY_AUTH_STDOUT_PREFIX, AuthFlowPhase, AuthFlowSnapshot, ConfigureAntigravityAuth,
    OAuthRedirectKind, extract_authorization_url_line, is_logout_prompt,
    parse_antigravity_authorization_url, parse_login_response,
};
use super::profile::{
    AntigravityAuthConfig, AntigravityAuthMethod, DEFAULT_INSTANCE_ID, DEFAULT_SSH_CONNECTION,
    REMOVED_ENV_KEYS, build_acp_args, build_spawn_env, prepare_profile, resolve_ca_bundle_for,
    resolve_instance_dirs,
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

    // The Linux simulation still uses the host's absolute-path rules.
    let bundle = dir.path().join("nix/store/ca.crt");
    let ca = resolve_ca_bundle_for(true, Some(&bundle), |p| p == bundle);
    assert_eq!(ca.as_ref(), Some(&bundle));
    assert_eq!(resolve_ca_bundle_for(false, Some(&bundle), |_| true), None);
    let relative = Path::new("nix/store/ca.crt");
    assert_eq!(
        resolve_ca_bundle_for(true, Some(relative), |p| p == relative),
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
fn prepare_engine_launch_omits_api_keys_and_invalid_key_leaves_opt_in_unset() {
    let dir = TempDir::new();
    let (mgr, store, creds) = test_manager(&dir);

    // Failed key save (whitespace) must never persist opt-in `"1"`.
    assert!(
        mgr.configure_auth(
            "bad-gem",
            &ConfigureAntigravityAuth {
                method: AntigravityAuthMethod::GeminiApiKey,
                api_key: Some("bad key with space".into()),
                ..Default::default()
            },
        )
        .is_err()
    );
    assert_eq!(
        store
            .setting("engine_credentials.antigravity-gemini")
            .unwrap(),
        None
    );
    assert!(
        mgr.configure_auth(
            "bad-vtx",
            &ConfigureAntigravityAuth {
                method: AntigravityAuthMethod::AgentPlatform,
                gcp_project: "proj".into(),
                gcp_location: "us-central1".into(),
                api_key: Some("   ".into()),
            },
        )
        .is_err()
    );
    assert_eq!(
        store
            .setting("engine_credentials.antigravity-vertex")
            .unwrap(),
        None
    );

    // Valid Gemini API key: `prepare_engine_launch` returns non-secret env only + secret_auth_method.
    let gemini_secret = "AIzaMemGeminiSecret123";
    mgr.configure_auth(
        "gem-inst",
        &ConfigureAntigravityAuth {
            method: AntigravityAuthMethod::GeminiApiKey,
            api_key: Some(gemini_secret.into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mut engine = orbyn_contracts::CustomEngine {
        id: "gem-inst".into(),
        name: "Antigravity".into(),
        tier: orbyn_contracts::EngineTier::Acp,
        target: "agy".into(),
        args: vec!["acp".into()],
    };
    let launch = prepare_engine_launch(dir.path(), &store, &mut engine).unwrap();
    assert_eq!(
        launch.secret_auth_method,
        Some(AntigravityAuthMethod::GeminiApiKey)
    );
    assert!(launch.env.iter().any(|(k, _)| k == "GEMINI_HOME"));
    assert!(
        !launch
            .env
            .iter()
            .any(|(k, v)| k == "GEMINI_API_KEY" || k == "GOOGLE_API_KEY" || v == gemini_secret)
    );
    let spawned =
        super::auth::take_spawn_secret(&store, &creds, AntigravityAuthMethod::GeminiApiKey)
            .unwrap()
            .unwrap();
    assert_eq!(spawned.expose(), gemini_secret);

    // Valid Agent Platform key: also omitted from `launch.env`.
    let vertex_secret = "AIzaMemVertexSecret456";
    mgr.configure_auth(
        "vtx-inst",
        &ConfigureAntigravityAuth {
            method: AntigravityAuthMethod::AgentPlatform,
            gcp_project: "p".into(),
            gcp_location: "us-central1".into(),
            api_key: Some(vertex_secret.into()),
        },
    )
    .unwrap();
    let mut vtx_engine = orbyn_contracts::CustomEngine {
        id: "vtx-inst".into(),
        name: "Antigravity".into(),
        tier: orbyn_contracts::EngineTier::Acp,
        target: "agy".into(),
        args: vec!["acp".into()],
    };
    let vtx_launch = prepare_engine_launch(dir.path(), &store, &mut vtx_engine).unwrap();
    assert_eq!(
        vtx_launch.secret_auth_method,
        Some(AntigravityAuthMethod::AgentPlatform)
    );
    assert!(
        !vtx_launch
            .env
            .iter()
            .any(|(k, v)| k == "GEMINI_API_KEY" || k == "GOOGLE_API_KEY" || v == vertex_secret)
    );
}

#[test]
fn configure_auth_clears_stale_starting_flow_snapshot() {
    let dir = TempDir::new();
    let (mgr, _, _) = test_manager(&dir);

    mgr.set_flow_snapshot(
        "flow-inst",
        AuthFlowSnapshot {
            phase: AuthFlowPhase::Starting,
            authorization_url: Some("https://accounts.google.com/o/oauth2/auth".into()),
            message: Some("Starting Google sign-in.".into()),
        },
    );
    assert_eq!(mgr.auth_status("flow-inst").phase, AuthFlowPhase::Starting);

    let status = mgr
        .configure_auth(
            "flow-inst",
            &ConfigureAntigravityAuth {
                method: AntigravityAuthMethod::OauthPersonal,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(status.phase, AuthFlowPhase::Idle);
    assert_eq!(status.authorization_url, None);
    assert_eq!(status.message, None);
}

#[test]
fn isolated_profile_never_creates_symlinks_from_home_gemini() {
    let dir = TempDir::new();
    let dirs = resolve_instance_dirs(dir.path(), "iso-1");
    let _profile =
        prepare_profile(dir.path(), "iso-1", &AntigravityAuthConfig::personal()).unwrap();

    let profile_entries: Vec<String> = std::fs::read_dir(&dirs.profile)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(profile_entries, vec!["antigravity-acp"]);

    let acp_entries: Vec<String> = std::fs::read_dir(&dirs.acp_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(acp_entries, vec!["settings.json"]);

    for forbidden in [
        "skills",
        "config",
        "AGENTS.md",
        "GEMINI.md",
        "config/skills.json",
        "config/mcp_config.json",
    ] {
        let p = dirs.profile.join(forbidden);
        assert!(
            std::fs::symlink_metadata(&p).is_err(),
            "unexpected entry {forbidden}"
        );
    }
    assert!(!super::profile::is_symlink(&dirs.profile));
    assert!(!super::profile::is_symlink(&dirs.acp_dir));
    assert!(!super::profile::is_symlink(&dirs.settings_path));
}
