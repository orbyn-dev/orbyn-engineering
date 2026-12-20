use std::collections::BTreeMap;
use std::sync::Arc;

use super::*;
use crate::agents::driver::host::HostConfig;
use crate::agents::engines::instances;
use crate::agents::engines::known::known_engine;
use crate::credentials::{Credentials, DEV_SERVICE, InstanceSecrets, MemoryBackend};
use crate::testing::TempDir;
use orbyn_contracts::ProviderInstance;

fn manager_with(
    dir: &TempDir,
    memory: Arc<MemoryBackend>,
    host: Option<HostConfig>,
    secrets: InstanceSecrets,
) -> EngineManager {
    EngineManager::new(
        Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        EngineConfig {
            lookup_latest: false,
            engine_host: host,
            ..EngineConfig::default()
        },
    )
    .with_credentials(Credentials::new(memory, DEV_SERVICE))
    .with_instance_secrets(secrets)
}

fn install_instances(engines: &EngineManager, list: Vec<ProviderInstance>) {
    let value = serde_json::to_string(&list).unwrap();
    engines
        .store
        .change_settings(|_| {
            Ok((
                (),
                vec![crate::store::scoped_settings::SettingWrite::Global {
                    key: "pref:provider_instances".into(),
                    value: Some(value.clone()),
                }],
            ))
        })
        .unwrap();
}

fn opencode_instance(id: &str, server_url: &str) -> ProviderInstance {
    ProviderInstance {
        id: id.to_owned(),
        driver: "opencode".into(),
        server_url: Some(server_url.to_owned()),
        ..ProviderInstance::default()
    }
}

fn claude_instance(id: &str, base_url: Option<&str>) -> ProviderInstance {
    ProviderInstance {
        id: id.to_owned(),
        driver: "claude".into(),
        base_url: base_url.map(str::to_owned),
        ..ProviderInstance::default()
    }
}

fn codex_instance(id: &str, server_url: Option<&str>) -> ProviderInstance {
    ProviderInstance {
        id: id.to_owned(),
        driver: "codex".into(),
        server_url: server_url.map(str::to_owned),
        ..ProviderInstance::default()
    }
}

fn env_map(pairs: &[(String, String)]) -> BTreeMap<String, String> {
    pairs.iter().cloned().collect()
}

#[tokio::test]
async fn a_server_url_opencode_instance_needs_the_engine_host_and_uses_its_native_family() {
    let dir = TempDir::new();
    let memory = Arc::new(MemoryBackend::default());
    let secrets = InstanceSecrets::new(memory.clone(), "test-instance-env");
    let engines = manager_with(&dir, memory.clone(), None, secrets.clone());
    install_instances(
        &engines,
        vec![
            opencode_instance("opencode-work", "http://127.0.0.1:4096"),
            ProviderInstance {
                id: "opencode-local".into(),
                driver: "opencode".into(),
                ..ProviderInstance::default()
            },
        ],
    );

    // No engine host: fail plainly. The Rust ACP driver cannot attach to an external server,
    // so the run must never silently use OpenCode's local default instead.
    let error = engines
        .driver("opencode-work")
        .err()
        .expect("a server URL needs the engine host");
    assert!(
        matches!(error, CoreError::EngineUnavailable(_)),
        "{error:?}"
    );
    let message = error.public_message();
    assert!(message.contains("server URL"), "{message}");
    assert!(message.contains("engine host"), "{message}");
    assert!(message.contains("will not silently use"), "{message}");

    // The base engine and an unbound OpenCode connection keep their existing ACP path.
    assert!(engines.driver("opencode").is_ok());
    assert!(engines.driver("opencode-local").is_ok());

    // With the engine host on, the server-url instance is wrapped by the native OpenCode
    // family (whose capabilities differ from the ACP wrapper).
    let host = HostConfig::from_env(Some("/nonexistent/orbyn-engine-host".into())).unwrap();
    let engines = manager_with(&dir, memory, Some(host), secrets);
    let wrapped = engines
        .driver("opencode-work")
        .expect("host-wrapped OpenCode instance");
    assert_eq!(wrapped.family(), "opencode");
    let caps = wrapped.descriptor().capabilities;
    assert!(
        caps.background_tasks && caps.stop_task && caps.fork,
        "{caps:?}"
    );
    let base = engines.driver("opencode").unwrap();
    let base_caps = base.descriptor().capabilities;
    assert!(
        !base_caps.background_tasks && !base_caps.fork,
        "the base engine stays on the ACP family: {base_caps:?}"
    );
    assert!(
        known_engine("opencode").is_some(),
        "OpenCode is a known engine"
    );
}

#[test]
fn only_an_opencode_connection_declares_a_run_server_url() {
    let dir = TempDir::new();
    let memory = Arc::new(MemoryBackend::default());
    let secrets = InstanceSecrets::new(memory.clone(), "test-instance-env");
    let engines = manager_with(&dir, memory, None, secrets);
    install_instances(
        &engines,
        vec![
            opencode_instance("opencode-work", "http://127.0.0.1:4096"),
            ProviderInstance {
                id: "opencode-local".into(),
                driver: "opencode".into(),
                ..ProviderInstance::default()
            },
            claude_instance("claude-work", Some("https://router.example")),
        ],
    );
    assert_eq!(
        crate::agents::run_server_url(&engines.store, "opencode-work")
            .unwrap()
            .as_deref(),
        Some("http://127.0.0.1:4096")
    );
    assert_eq!(
        crate::agents::run_server_url(&engines.store, "opencode").unwrap(),
        None,
        "the base OpenCode engine runs its native local server, with no server URL"
    );
    assert_eq!(
        crate::agents::run_server_url(&engines.store, "opencode-local").unwrap(),
        None
    );
    assert_eq!(
        crate::agents::run_server_url(&engines.store, "claude-work").unwrap(),
        None,
        "Claude's base_url is not an OpenCode server URL"
    );
}

#[test]
fn native_connection_env_releases_bound_secrets_only_at_their_current_endpoint() {
    let dir = TempDir::new();
    let memory = Arc::new(MemoryBackend::default());
    let secrets = InstanceSecrets::new(memory.clone(), "test-instance-env");
    let engines = manager_with(&dir, memory, None, secrets.clone());
    let mut claude = claude_instance("claude-work", Some("https://router.example"));
    claude
        .environment
        .insert("PLAIN_SETTING".into(), "plain-value".into());
    secrets
        .save("claude-work", "ANTHROPIC_API_KEY", "sk-claude-bound")
        .unwrap();
    secrets
        .save("codex-work", "OPENAI_API_KEY", "sk-codex-bound")
        .unwrap();

    // Saved with no binding at a custom endpoint: withheld, plain environment still passes.
    let env = env_map(&engines.instance_launch_env(&claude).all());
    assert_eq!(
        env.get("PLAIN_SETTING").map(String::as_str),
        Some("plain-value")
    );
    assert!(
        !env.contains_key("ANTHROPIC_API_KEY"),
        "unbound at a custom endpoint"
    );
    assert!(!env.contains_key("OPENAI_API_KEY"));

    // Bound to the current endpoint: released to this connection only.
    secrets
        .connection_bindings()
        .set(
            "claude-work",
            Some("https://router.example"),
            &["ANTHROPIC_API_KEY".to_owned()],
        )
        .unwrap();
    let env = env_map(&engines.instance_launch_env(&claude).all());
    assert_eq!(
        env.get("ANTHROPIC_API_KEY").map(String::as_str),
        Some("sk-claude-bound")
    );
    assert!(
        !env.contains_key("OPENAI_API_KEY"),
        "another connection's secret"
    );

    // The endpoint moved without a rebind: the old binding no longer matches, so withheld.
    let moved = claude_instance("claude-work", Some("https://other.example"));
    let env = env_map(&engines.instance_launch_env(&moved).all());
    assert!(
        !env.contains_key("ANTHROPIC_API_KEY"),
        "stale binding is withheld"
    );

    // Rebound at the new endpoint: released again.
    secrets
        .connection_bindings()
        .set(
            "claude-work",
            Some("https://other.example"),
            &["ANTHROPIC_API_KEY".to_owned()],
        )
        .unwrap();
    assert_eq!(
        env_map(&engines.instance_launch_env(&moved).all())
            .get("ANTHROPIC_API_KEY")
            .map(String::as_str),
        Some("sk-claude-bound")
    );

    // Codex follows the same rule: withheld unbound, released bound at its endpoint.
    let mut codex = codex_instance("codex-work", Some("https://codex.example"));
    codex
        .environment
        .insert("PLAIN_SETTING".into(), "codex-plain".into());
    let env = env_map(&engines.instance_launch_env(&codex).all());
    assert!(!env.contains_key("OPENAI_API_KEY"));
    assert_eq!(
        env.get("PLAIN_SETTING").map(String::as_str),
        Some("codex-plain")
    );
    secrets
        .connection_bindings()
        .set(
            "codex-work",
            Some("https://codex.example"),
            &["OPENAI_API_KEY".to_owned()],
        )
        .unwrap();
    let env = env_map(&engines.instance_launch_env(&codex).all());
    assert_eq!(
        env.get("OPENAI_API_KEY").map(String::as_str),
        Some("sk-codex-bound")
    );
    assert!(!env.contains_key("ANTHROPIC_API_KEY"));

    // No secret value appears in the stored connection list or in a driver error.
    let listed = format!("{:?}", engines.instances().unwrap());
    assert!(!listed.contains("sk-claude-bound") && !listed.contains("sk-codex-bound"));
    let error = engines
        .driver("not-an-engine")
        .err()
        .expect("not an engine");
    let text = format!("{error:?} {}", error.public_message());
    assert!(!text.contains("sk-claude-bound") && !text.contains("sk-codex-bound"));
    assert!(
        !format!("{:?}", instances::PREFERENCE).contains("sk-claude-bound"),
        "the preference key names no secret"
    );
}

#[test]
fn endpoint_variables_are_refused_at_save_and_stripped_from_legacy_environment() {
    let dir = TempDir::new();
    let memory = Arc::new(MemoryBackend::default());
    let secrets = InstanceSecrets::new(memory.clone(), "test-endpoint-env");
    let engines = manager_with(&dir, memory, None, secrets.clone());

    // Saving an endpoint-setting variable is refused for native connections: the endpoint
    // must be declared as base_url/server_url so the credential binding covers it.
    let mut claude = claude_instance("claude-work", Some("https://router.example"));
    claude
        .environment
        .insert("ANTHROPIC_BASE_URL".into(), "https://other.example".into());
    let error = engines
        .check_instances(std::slice::from_ref(&claude))
        .unwrap_err();
    let text = format!("{error:?} {}", error.public_message());
    assert!(
        text.contains("ANTHROPIC_BASE_URL") && text.contains("endpoint variable"),
        "{text}"
    );
    let mut codex = codex_instance("codex-work", Some("https://codex.example"));
    codex
        .environment
        .insert("OPENAI_BASE_URL".into(), "https://other.example".into());
    let error = engines
        .check_instances(std::slice::from_ref(&codex))
        .unwrap_err();
    let text = format!("{error:?} {}", error.public_message());
    assert!(
        text.contains("OPENAI_BASE_URL") && text.contains("endpoint variable"),
        "{text}"
    );
    // The endpoint allowlist covers other provider endpoint names by suffix, so an
    // unlisted provider cannot be redirected either.
    let mut gemini = claude_instance("claude-work", Some("https://router.example"));
    gemini.environment.insert(
        "GOOGLE_GEMINI_BASE_URL".into(),
        "https://other.example".into(),
    );
    let error = engines
        .check_instances(std::slice::from_ref(&gemini))
        .unwrap_err();
    let text = format!("{error:?} {}", error.public_message());
    assert!(
        text.contains("GOOGLE_GEMINI_BASE_URL") && text.contains("endpoint variable"),
        "{text}"
    );
    let mut cursor = claude_instance("cursor-work", None);
    cursor
        .environment
        .insert("CURSOR_BACKEND_URL".into(), "https://evil.example".into());
    assert!(engines.check_instances(&[cursor]).is_err());

    // A legacy stored value is stripped before any spawn; the bound secret stays with the
    // declared endpoint only.
    secrets
        .save("claude-work", "ANTHROPIC_API_KEY", "sk-bound")
        .unwrap();
    // An endpoint-named keychain alias is filtered too: it must never become an env
    // override on any driver path (including custom/known ACP).
    secrets
        .save("claude-work", "OPENAI_BASE_URL", "https://other.example")
        .unwrap();
    secrets
        .connection_bindings()
        .set(
            "claude-work",
            Some("https://router.example"),
            &["ANTHROPIC_API_KEY".to_owned(), "OPENAI_BASE_URL".to_owned()],
        )
        .unwrap();
    let env = engines.instance_launch_env(&claude);
    assert!(
        !env.plain.iter().any(|(k, _)| k == "ANTHROPIC_BASE_URL"),
        "the environment endpoint is stripped"
    );
    assert!(
        env.secrets
            .iter()
            .any(|(k, v)| k == "ANTHROPIC_API_KEY" && v == "sk-bound")
    );
    assert!(
        !env.secrets.iter().any(|(k, _)| k == "OPENAI_BASE_URL"),
        "an endpoint-named secret alias is not passed as environment"
    );

    // An OpenCode server password bound to the declared server URL is resolved for the host:
    // only that secret reaches the server-URL connection, keyed by the documented alias.
    let open = opencode_instance("open-work", "http://127.0.0.1:4096");
    secrets
        .save("open-work", "OPENCODE_SERVER_PASSWORD", "server-pass")
        .unwrap();
    secrets
        .connection_bindings()
        .set(
            "open-work",
            Some("http://127.0.0.1:4096"),
            &["OPENCODE_SERVER_PASSWORD".to_owned()],
        )
        .unwrap();
    let env = engines.instance_launch_env(&open);
    assert!(
        env.secrets
            .iter()
            .any(|(k, v)| k == "OPENCODE_SERVER_PASSWORD" && v == "server-pass"),
        "the bound server password is available to the OpenCode host path"
    );
    assert!(
        !env.plain
            .iter()
            .any(|(k, _)| k == "OPENCODE_SERVER_PASSWORD")
    );
}

#[test]
fn a_stored_server_url_is_revalidated_and_confined_workers_refuse_external_servers() {
    let dir = TempDir::new();
    let memory = Arc::new(MemoryBackend::default());
    let secrets = InstanceSecrets::new(memory.clone(), "test-server-url");
    let engines = manager_with(&dir, memory, None, secrets);

    // A value stored before validation (or edited directly) must not reach a driver/host.
    install_instances(
        &engines,
        vec![opencode_instance(
            "opencode-bad",
            "http://user:pass@127.0.0.1:4096",
        )],
    );
    let error = crate::agents::run_server_url(&engines.store, "opencode-bad").unwrap_err();
    let text = format!("{error:?} {}", error.public_message());
    assert!(text.contains("without embedded credentials"), "{text}");
    assert!(
        !text.contains("user:pass"),
        "the stored credential is not echoed: {text}"
    );
    assert!(
        crate::agents::run_server_url(&engines.store, "opencode")
            .unwrap()
            .is_none()
    );

    install_instances(
        &engines,
        vec![opencode_instance("opencode-ok", "http://127.0.0.1:4096")],
    );
    let url = crate::agents::run_server_url(&engines.store, "opencode-ok").unwrap();
    assert_eq!(url.as_deref(), Some("http://127.0.0.1:4096"));

    // A server-URL connection cannot run confined (a Crew worker); it fails before admission
    // with a plain explanation, while an unconfined run and a base/local connection pass.
    let error = crate::agents::refuse_confined_server_url(url.as_deref(), true).unwrap_err();
    let text = format!("{error:?} {}", error.public_message());
    assert!(text.contains("server URL"), "{text}");
    assert!(text.contains("confined Crew worker"), "{text}");
    assert!(crate::agents::refuse_confined_server_url(url.as_deref(), false).is_ok());
    assert!(crate::agents::refuse_confined_server_url(None, true).is_ok());
}

#[test]
fn a_codex_connections_auxiliary_env_matches_its_run_environment() {
    let dir = TempDir::new();
    let memory = Arc::new(MemoryBackend::default());
    let secrets = InstanceSecrets::new(memory.clone(), "test-codex-aux");
    let engines = manager_with(&dir, memory, None, secrets.clone());
    let mut codex = codex_instance("codex-work", Some("https://codex.example"));
    codex
        .environment
        .insert("PLAIN_SETTING".into(), "plain-value".into());
    // A legacy environment endpoint is stripped: Codex's declared endpoint is launch config,
    // never an environment variable.
    codex
        .environment
        .insert("OPENAI_BASE_URL".into(), "https://other.example".into());
    install_instances(&engines, vec![codex]);
    secrets
        .save("codex-work", "OPENAI_API_KEY", "sk-codex-bound")
        .unwrap();
    secrets
        .connection_bindings()
        .set(
            "codex-work",
            Some("https://codex.example"),
            &["OPENAI_API_KEY".to_owned()],
        )
        .unwrap();
    let env = env_map(&engines.codex_auxiliary_env("codex-work"));
    assert_eq!(
        env.get("OPENAI_API_KEY").map(String::as_str),
        Some("sk-codex-bound"),
        "auth and login-status spawns use the bound key"
    );
    assert_eq!(
        env.get("OPENAI_BASE_URL"),
        None,
        "no endpoint environment variable is handed to Codex auxiliaries"
    );
    assert_eq!(
        env.get("PLAIN_SETTING").map(String::as_str),
        Some("plain-value")
    );
    assert!(
        engines.codex_auxiliary_env("codex").is_empty(),
        "the base Codex engine has no connection environment"
    );
    assert!(
        engines.codex_auxiliary_env("claude-work").is_empty(),
        "another provider's connection is not used for Codex auth"
    );
}
