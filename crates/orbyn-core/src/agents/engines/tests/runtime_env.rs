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
    let host =
        HostConfig::from_env(Some("/nonexistent/orbyn-engine-host".into()), Some("0")).unwrap();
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
    let env = env_map(&engines.instance_launch_env(&claude));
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
    let env = env_map(&engines.instance_launch_env(&claude));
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
    let env = env_map(&engines.instance_launch_env(&moved));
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
        env_map(&engines.instance_launch_env(&moved))
            .get("ANTHROPIC_API_KEY")
            .map(String::as_str),
        Some("sk-claude-bound")
    );

    // Codex follows the same rule: withheld unbound, released bound at its endpoint.
    let mut codex = codex_instance("codex-work", Some("https://codex.example"));
    codex
        .environment
        .insert("PLAIN_SETTING".into(), "codex-plain".into());
    let env = env_map(&engines.instance_launch_env(&codex));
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
    let env = env_map(&engines.instance_launch_env(&codex));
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
