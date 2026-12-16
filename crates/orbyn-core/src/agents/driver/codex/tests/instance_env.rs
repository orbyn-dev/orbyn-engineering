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
            "the fake Codex CLI never wrote its environment"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
async fn run_once(driver: CodexDriver, run: RunSpec, capture: &std::path::Path) -> String {
    let _ = std::fs::remove_file(capture);
    let (tx, _rx) = tokio::sync::mpsc::channel(16);
    let handle = driver.start_run_with(run.clone(), tx, true).await.unwrap();
    let text = wait_for(capture);
    handle.cancel.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), handle.task).await;
    text
}

#[cfg(unix)]
#[tokio::test]
async fn a_bound_connection_secret_reaches_the_native_codex_spawn_and_a_stale_binding_withholds_it()
{
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let capture = dir.path().join("env.txt");
    let script = dir.path().join("fake-codex");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s|%s' \"$OPENAI_API_KEY\" \"$PLAIN_SETTING\" > '{}'\nexit 0\n",
            capture.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let memory = std::sync::Arc::new(MemoryBackend::default());
    let secrets = InstanceSecrets::new(memory, "test-codex-instance-env");
    let mut environment = std::collections::BTreeMap::new();
    environment.insert("PLAIN_SETTING".into(), "plain-value".into());
    let instance = ProviderInstance {
        id: "codex-work".into(),
        driver: "codex".into(),
        server_url: Some("https://codex.example".into()),
        environment,
        ..ProviderInstance::default()
    };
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

    let base = CodexDriver::new(
        script.to_string_lossy().into_owned(),
        "workspace-write".into(),
    );
    let mut run = super::protocol_and_sandbox::turn_spec();
    run.cwd = dir.path().to_path_buf();
    run.checkout = dir.path().to_path_buf();
    run.run_dir = dir.path().join("run");
    std::fs::create_dir_all(&run.run_dir).unwrap();

    // Bound at the connection's current endpoint: the Codex process gets OPENAI_API_KEY and
    // the connection's plain environment.
    let env = env_for(&secrets, &instance, Some("https://codex.example"));
    let driver = base.named(&instance, env);
    assert_eq!(
        run_once(driver, run.clone(), &capture).await,
        "sk-codex-bound|plain-value",
        "the native Codex CLI gets the bound secret"
    );

    // The endpoint moved without a rebind: the saved secret is withheld; the plain
    // environment still passes.
    let moved = env_for(&secrets, &instance, Some("https://other.example"));
    let driver = base.named(&instance, moved);
    assert_eq!(
        run_once(driver, run.clone(), &capture).await,
        "|plain-value",
        "a stale binding keeps the secret out of the Codex spawn"
    );

    // Explicitly rebound at the new endpoint: the process receives it again.
    secrets
        .connection_bindings()
        .set(
            "codex-work",
            Some("https://other.example"),
            &["OPENAI_API_KEY".to_owned()],
        )
        .unwrap();
    let rebound = env_for(&secrets, &instance, Some("https://other.example"));
    let driver = base.named(&instance, rebound);
    assert_eq!(
        run_once(driver, run.clone(), &capture).await,
        "sk-codex-bound|plain-value"
    );

    // The base engine is not that connection: no connection secret reaches its spawn.
    let driver = CodexDriver::new(
        script.to_string_lossy().into_owned(),
        "workspace-write".into(),
    );
    assert_eq!(run_once(driver, run, &capture).await, "|");
}
