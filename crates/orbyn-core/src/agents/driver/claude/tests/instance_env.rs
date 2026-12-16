use super::*;
use std::time::{Duration, Instant};

use crate::credentials::{InstanceSecrets, MemoryBackend};
use orbyn_contracts::ProviderInstance;

fn env_for(
    secrets: &InstanceSecrets,
    instance: &ProviderInstance,
    endpoint: Option<&str>,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = instance
        .environment
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for (key, secret) in secrets.take_for_spawn_bound(&instance.id, endpoint) {
        env.push((key, secret.expose().to_owned()));
    }
    env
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
        std::thread::sleep(Duration::from_millis(20));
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
        let _process = driver.launch(&run).unwrap();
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
        .launch(&spec())
        .err();
    if let Some(error) = error {
        let text = format!("{error:?} {}", error.public_message());
        assert!(!text.contains("sk-bound-secret"));
    }
}
