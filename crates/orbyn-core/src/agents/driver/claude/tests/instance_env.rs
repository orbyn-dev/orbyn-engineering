use super::*;
use std::time::{Duration, Instant};

use crate::credentials::{InstanceSecrets, MemoryBackend};
use orbyn_contracts::ProviderInstance;

fn env_for(
    secrets: &InstanceSecrets,
    instance: &ProviderInstance,
    endpoint: Option<&str>,
) -> InstanceEnv {
    let plain: Vec<(String, String)> = instance
        .environment
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let secrets = secrets
        .take_for_spawn_bound(&instance.id, endpoint)
        .into_iter()
        .map(|(key, secret)| (key, secret.expose().to_owned()))
        .collect();
    InstanceEnv { plain, secrets }
}

fn wait_for(path: &std::path::Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(text) = std::fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "the fake Claude CLI never wrote its environment"
        );
        std::thread::yield_now();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_bound_connection_secret_reaches_the_native_claude_spawn_and_a_stale_binding_withholds_it()
 {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let capture = dir.path().join("env.txt");
    let script = dir.path().join("fake-claude");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s|%s' \"$ANTHROPIC_API_KEY\" \"$PLAIN_SETTING\" > '{}'\nexit 0\n",
            capture.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let memory = std::sync::Arc::new(MemoryBackend::default());
    let secrets = InstanceSecrets::new(memory, "test-claude-instance-env");
    let mut environment = std::collections::BTreeMap::new();
    environment.insert("PLAIN_SETTING".into(), "plain-value".into());
    let instance = ProviderInstance {
        id: "claude-work".into(),
        driver: "claude".into(),
        base_url: Some("https://router.example".into()),
        environment,
        ..ProviderInstance::default()
    };
    secrets
        .save("claude-work", "ANTHROPIC_API_KEY", "sk-bound-secret")
        .unwrap();
    secrets
        .connection_bindings()
        .set(
            "claude-work",
            Some("https://router.example"),
            &["ANTHROPIC_API_KEY".to_owned()],
        )
        .unwrap();

    let base = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1),
    );
    let run_once = |driver: ClaudeDriver, capture: &std::path::Path| {
        let mut run = spec();
        run.cwd = dir.path().to_path_buf();
        run.checkout = dir.path().to_path_buf();
        run.run_dir = dir.path().join("run");
        std::fs::create_dir_all(&run.run_dir).unwrap();
        let _ = std::fs::remove_file(capture);
        let _process = driver.launch(&run, None).unwrap();
        wait_for(capture)
    };

    // Bound at the connection's current endpoint: the CLI receives the bound API key and
    // the connection's plain environment.
    let env = env_for(&secrets, &instance, Some("https://router.example"));
    let driver = base.named(&instance, env);
    assert_eq!(
        run_once(driver, &capture),
        "sk-bound-secret|plain-value",
        "the native Claude CLI gets the bound secret"
    );

    // The endpoint moved without a rebind: the binding no longer matches, so the same
    // saved secret is withheld; the plain environment still passes.
    let moved = env_for(&secrets, &instance, Some("https://other.example"));
    let driver = base.named(&instance, moved);
    assert_eq!(
        run_once(driver, &capture),
        "|plain-value",
        "a stale binding keeps the secret out of the Claude spawn"
    );

    // Explicitly rebound at the new endpoint: the CLI receives it again.
    secrets
        .connection_bindings()
        .set(
            "claude-work",
            Some("https://other.example"),
            &["ANTHROPIC_API_KEY".to_owned()],
        )
        .unwrap();
    let rebound = env_for(&secrets, &instance, Some("https://other.example"));
    let driver = base.named(&instance, rebound);
    assert_eq!(run_once(driver, &capture), "sk-bound-secret|plain-value");

    // The base engine is not that connection: no connection secret reaches its spawn.
    let driver = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1),
    );
    assert_eq!(run_once(driver, &capture), "|");

    // No error or status text carries the secret value.
    let error = base
        .named(
            &instance,
            env_for(&secrets, &instance, Some("https://other.example")),
        )
        .launch(&spec(), None)
        .err();
    if let Some(error) = error {
        let text = format!("{error:?} {}", error.public_message());
        assert!(!text.contains("sk-bound-secret"));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_declared_base_url_wins_over_an_environment_endpoint_and_confined_env_withholds_secrets()
{
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let capture = dir.path().join("env.txt");
    let script = dir.path().join("fake-claude");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s|%s|%s' \"$ANTHROPIC_BASE_URL\" \"$ANTHROPIC_API_KEY\" \"$PLAIN_SETTING\" > '{}'\nexit 0\n",
            capture.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let instance = ProviderInstance {
        id: "claude-work".into(),
        driver: "claude".into(),
        base_url: Some("https://router.example".into()),
        ..ProviderInstance::default()
    };
    let base = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1),
    );
    // A legacy stored connection may still carry an endpoint in plain environment; it is
    // stripped, and the declared base URL remains the only endpoint the bound key reaches.
    let env = InstanceEnv {
        plain: vec![
            ("PLAIN_SETTING".into(), "plain-value".into()),
            ("ANTHROPIC_BASE_URL".into(), "https://other.example".into()),
        ],
        secrets: vec![("ANTHROPIC_API_KEY".into(), "sk-bound-secret".into())],
    };
    let driver = base.named(&instance, env);
    assert!(
        !driver
            .launch_env
            .iter()
            .any(|(k, _)| k == "ANTHROPIC_BASE_URL"),
        "an environment endpoint is stripped at spawn"
    );
    // Confined workers keep plain settings only; every bound secret is withheld.
    let confined = driver.instance_spawn_env(true);
    assert!(!confined.iter().any(|(k, _)| k == "ANTHROPIC_API_KEY"));
    assert!(
        confined
            .iter()
            .any(|(k, v)| k == "PLAIN_SETTING" && v == "plain-value")
    );
    assert!(!confined.iter().any(|(k, _)| k == "ANTHROPIC_BASE_URL"));
    let unconfined = driver.instance_spawn_env(false);
    assert!(
        unconfined
            .iter()
            .any(|(k, v)| k == "ANTHROPIC_API_KEY" && v == "sk-bound-secret")
    );

    let mut run = spec();
    run.cwd = dir.path().to_path_buf();
    run.checkout = dir.path().to_path_buf();
    run.run_dir = dir.path().join("run");
    std::fs::create_dir_all(&run.run_dir).unwrap();
    let _ = std::fs::remove_file(&capture);
    let _process = driver.launch(&run, None).unwrap();
    assert_eq!(
        wait_for(&capture),
        "https://router.example|sk-bound-secret|plain-value",
        "the declared endpoint wins and the bound key reaches only it"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn write_text_gets_the_connections_environment_and_bound_secret() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let capture = dir.path().join("env.txt");
    let script = dir.path().join("fake-claude");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ncat >/dev/null\nprintf '%s|%s|%s' \"$ANTHROPIC_API_KEY\" \"$ANTHROPIC_BASE_URL\" \"$PLAIN_SETTING\" > '{}'\nexit 0\n",
            capture.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let instance = ProviderInstance {
        id: "claude-work".into(),
        driver: "claude".into(),
        base_url: Some("https://router.example".into()),
        ..ProviderInstance::default()
    };
    let env = InstanceEnv {
        plain: vec![("PLAIN_SETTING".into(), "plain-value".into())],
        secrets: vec![("ANTHROPIC_API_KEY".into(), "sk-bound-secret".into())],
    };
    let driver = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1),
    )
    .named(&instance, env);
    let _ = driver.write_text("title prompt", None).await.unwrap();
    assert_eq!(
        wait_for(&capture),
        "sk-bound-secret|https://router.example|plain-value",
        "one-shot title generation uses the selected connection's account and endpoint"
    );
}

#[test]
fn confined_instance_spawn_env_strips_secret_like_legacy_keys_and_preserves_them_when_unconfined() {
    let instance = ProviderInstance {
        id: "claude-work".into(),
        driver: "claude".into(),
        ..ProviderInstance::default()
    };
    let env = InstanceEnv {
        plain: vec![
            ("PLAIN_SETTING".into(), "plain-value".into()),
            ("ANTHROPIC_AUTH_TOKEN".into(), "legacy-auth-token".into()),
            ("OPENAI_API_KEY".into(), "legacy-openai-key".into()),
            ("CUSTOM_SECRET".into(), "legacy-custom-secret".into()),
        ],
        secrets: vec![("ANTHROPIC_API_KEY".into(), "sk-bound-secret".into())],
    };
    let driver = ClaudeDriver::new("claude".into(), Duration::from_secs(1)).named(&instance, env);
    assert_eq!(
        driver.instance_spawn_env(true),
        vec![("PLAIN_SETTING".into(), "plain-value".into())]
    );
    let unconfined = driver.instance_spawn_env(false);
    for pair in [
        ("PLAIN_SETTING", "plain-value"),
        ("ANTHROPIC_AUTH_TOKEN", "legacy-auth-token"),
        ("OPENAI_API_KEY", "legacy-openai-key"),
        ("CUSTOM_SECRET", "legacy-custom-secret"),
        ("ANTHROPIC_API_KEY", "sk-bound-secret"),
    ] {
        assert!(
            unconfined.iter().any(|(k, v)| k == pair.0 && v == pair.1),
            "missing {pair:?}"
        );
    }
}

#[test]
fn launch_env_sets_claude_code_enable_cfc_only_when_unconfined_and_chrome_enabled() {
    let dir = crate::testing::TempDir::new();
    let (work, data) = (dir.path().join("work"), dir.path().join("data"));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let driver = ClaudeDriver::new("claude".into(), Duration::from_secs(1));
    let unconfined = spec();
    assert!(
        driver
            .build_launch_env(&unconfined, true)
            .unwrap()
            .iter()
            .any(|(k, v)| k == "CLAUDE_CODE_ENABLE_CFC" && v == "1")
    );
    assert!(
        !driver
            .build_launch_env(&unconfined, false)
            .unwrap()
            .iter()
            .any(|(k, _)| k == "CLAUDE_CODE_ENABLE_CFC")
    );
    let mut confined = unconfined;
    confined.confine =
        Some(crate::host::confine::Confinement::new(&work, &data, &[], &[]).unwrap());
    assert!(
        !driver
            .build_launch_env(&confined, true)
            .unwrap()
            .iter()
            .any(|(k, _)| k == "CLAUDE_CODE_ENABLE_CFC")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn probe_forwards_named_instance_launch_env_and_bound_secrets() {
    use orbyn_contracts::AuthState;
    use std::os::unix::fs::PermissionsExt;

    let dir = crate::testing::TempDir::new();
    let (capture, script) = (
        dir.path().join("probe_env.txt"),
        dir.path().join("fake-claude"),
    );
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"2.1.351 (Claude Code)\"; exit 0; fi\n\
             if [ \"$1\" = \"auth\" ] && [ \"$2\" = \"status\" ]; then \
             printf '%s|%s|%s' \"$ANTHROPIC_API_KEY\" \"$ANTHROPIC_BASE_URL\" \"$PLAIN_SETTING\" > '{}'; \
             echo '{{\"loggedIn\":true,\"email\":\"user@example.com\"}}'; fi\n",
            capture.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let base = ClaudeDriver::new(
        script.to_string_lossy().into_owned(),
        Duration::from_secs(1),
    );
    let cases = [
        (
            "claude-work",
            Some("https://router.example"),
            "sk-bound-secret|https://router.example|plain-value",
        ),
        ("claude-env-only", None, "sk-bound-secret||plain-value"),
    ];
    for (id, base_url, expected) in cases {
        let _ = std::fs::remove_file(&capture);
        let instance = ProviderInstance {
            id: id.into(),
            driver: "claude".into(),
            base_url: base_url.map(str::to_owned),
            ..ProviderInstance::default()
        };
        let env = InstanceEnv {
            plain: vec![("PLAIN_SETTING".into(), "plain-value".into())],
            secrets: vec![("ANTHROPIC_API_KEY".into(), "sk-bound-secret".into())],
        };
        let probe = base.named(&instance, env).probe().await;
        assert_eq!(
            (probe.auth, probe.account.as_deref()),
            (Some(AuthState::LoggedIn), Some("user@example.com"))
        );
        assert_eq!(wait_for(&capture), expected);
    }
}
