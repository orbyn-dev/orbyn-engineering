#[cfg(unix)]
use super::*;
#[cfg(unix)]
use std::time::{Duration, Instant};

#[cfg(unix)]
use crate::credentials::{InstanceSecrets, MemoryBackend};
#[cfg(unix)]
use orbyn_contracts::ProviderInstance;

#[cfg(unix)]
pub(in crate::agents::driver) fn env_for(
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

#[cfg(unix)]
pub(in crate::agents::driver) fn wait_for(path: &std::path::Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(text) = std::fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "the fake CLI never wrote its environment"
        );
        std::thread::yield_now();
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

#[cfg(unix)]
#[tokio::test]
async fn a_declared_server_url_wins_over_an_environment_endpoint_and_confined_env_withholds_secrets()
 {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let capture = dir.path().join("env.txt");
    let args_capture = dir.path().join("args.txt");
    let script = dir.path().join("fake-codex");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s' \"$*\" > '{}'\nprintf '%s|%s|%s' \"$OPENAI_BASE_URL\" \"$OPENAI_API_KEY\" \"$PLAIN_SETTING\" > '{}'\nexit 0\n",
            args_capture.display(),
            capture.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let instance = ProviderInstance {
        id: "codex-work".into(),
        driver: "codex".into(),
        server_url: Some("https://codex.example".into()),
        ..ProviderInstance::default()
    };
    let base = CodexDriver::new(
        script.to_string_lossy().into_owned(),
        "workspace-write".into(),
    );
    // A legacy environment endpoint is stripped; the declared server URL is the only
    // endpoint the bound key is sent to.
    let env = InstanceEnv {
        plain: vec![
            ("PLAIN_SETTING".into(), "plain-value".into()),
            ("OPENAI_BASE_URL".into(), "https://other.example".into()),
        ],
        secrets: vec![("OPENAI_API_KEY".into(), "sk-codex-bound".into())],
    };
    let driver = base.named(&instance, env);
    assert!(
        !driver
            .launch_env
            .iter()
            .any(|(k, _)| k == "OPENAI_BASE_URL")
    );
    let confined = driver.instance_spawn_env(true);
    assert!(!confined.iter().any(|(k, _)| k == "OPENAI_API_KEY"));
    assert!(
        confined
            .iter()
            .any(|(k, v)| k == "PLAIN_SETTING" && v == "plain-value")
    );
    assert!(
        !confined.iter().any(|(k, _)| k == "OPENAI_BASE_URL"),
        "Codex ignores OPENAI_BASE_URL, so the endpoint is never an environment variable"
    );
    assert_eq!(
        driver.base_url.as_deref(),
        Some("https://codex.example"),
        "the declared endpoint stays on the driver for its launch configuration"
    );
    let unconfined = driver.instance_spawn_env(false);
    assert!(
        unconfined
            .iter()
            .any(|(k, v)| k == "OPENAI_API_KEY" && v == "sk-codex-bound")
    );
    assert!(!unconfined.iter().any(|(k, _)| k == "OPENAI_BASE_URL"));

    let mut run = super::protocol_and_sandbox::turn_spec();
    run.cwd = dir.path().to_path_buf();
    run.checkout = dir.path().to_path_buf();
    run.run_dir = dir.path().join("run");
    std::fs::create_dir_all(&run.run_dir).unwrap();
    assert_eq!(
        run_once(driver, run, &capture).await,
        "|sk-codex-bound|plain-value",
        "the declared endpoint is not passed as an environment variable"
    );
    let args = std::fs::read_to_string(&args_capture).unwrap();
    assert!(
        args.contains("-c") && args.contains("openai_base_url=\"https://codex.example\""),
        "the declared endpoint reaches the Codex spawn as config: {args}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn one_shot_gets_the_connections_environment_endpoint_and_bound_secret() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let capture = dir.path().join("env.txt");
    let args_capture = dir.path().join("args.txt");
    let script = dir.path().join("fake-codex");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ncat >/dev/null\nprintf '%s' \"$*\" > '{}'\nprintf '%s|%s|%s' \"$OPENAI_API_KEY\" \"$OPENAI_BASE_URL\" \"$PLAIN_SETTING\" > '{}'\nexit 0\n",
            args_capture.display(),
            capture.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let instance = ProviderInstance {
        id: "codex-work".into(),
        driver: "codex".into(),
        server_url: Some("https://codex.example".into()),
        ..ProviderInstance::default()
    };
    let env = InstanceEnv {
        plain: vec![("PLAIN_SETTING".into(), "plain-value".into())],
        secrets: vec![("OPENAI_API_KEY".into(), "sk-codex-bound".into())],
    };
    let driver = CodexDriver::new(
        script.to_string_lossy().into_owned(),
        "workspace-write".into(),
    )
    .named(&instance, env);
    let _ = driver.one_shot("title prompt", None).await.unwrap();
    assert_eq!(
        wait_for(&capture),
        "sk-codex-bound||plain-value",
        "one-shot title generation uses the selected connection's account, not an environment endpoint"
    );
    let args = std::fs::read_to_string(&args_capture).unwrap();
    assert!(
        args.contains("-c") && args.contains("openai_base_url=\"https://codex.example\""),
        "one-shot carries the declared endpoint as Codex config: {args}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn the_login_status_probe_gets_the_connections_environment_endpoint_and_bound_secret() {
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let capture = dir.path().join("env.txt");
    let script = dir.path().join("fake-codex");
    let body = r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "codex 0.1.0"; exit 0; fi
printf '%s|%s|%s' "$OPENAI_API_KEY" "$OPENAI_BASE_URL" "$PLAIN_SETTING" > 'CAPTURE'
echo "Logged in using ChatGPT"
exit 0
"#
    .replace("CAPTURE", &capture.to_string_lossy());
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let instance = ProviderInstance {
        id: "codex-work".into(),
        driver: "codex".into(),
        server_url: Some("https://codex.example".into()),
        ..ProviderInstance::default()
    };
    let env = InstanceEnv {
        plain: vec![("PLAIN_SETTING".into(), "plain-value".into())],
        secrets: vec![("OPENAI_API_KEY".into(), "sk-codex-bound".into())],
    };
    let driver = CodexDriver::new(
        script.to_string_lossy().into_owned(),
        "workspace-write".into(),
    )
    .named(&instance, env);
    let probe = driver.probe().await;
    assert_eq!(
        wait_for(&capture),
        "sk-codex-bound||plain-value",
        "the login-status probe uses the selected connection's account, not an environment endpoint"
    );
    let text = format!("{probe:?}");
    assert!(
        !text.contains("sk-codex-bound"),
        "the probe result never carries the bound secret: {text}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn the_auth_status_spawn_gets_the_connections_environment_endpoint_and_bound_secret() {
    use super::super::auth::CodexAuthDesk;
    use orbyn_contracts::CodexAuthPhase;
    use std::os::unix::fs::PermissionsExt;
    let dir = crate::testing::TempDir::new();
    let capture = dir.path().join("env.txt");
    let script = dir.path().join("fake-codex");
    let body = r#"#!/bin/sh
printf '%s|%s|%s' "$OPENAI_API_KEY" "$OPENAI_BASE_URL" "$PLAIN_SETTING" > 'CAPTURE'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) [ -n "$id" ] && printf '{"id":%s,"result":{}}\n' "$id" ;;
    *'"method":"account/read"'*) [ -n "$id" ] && printf '{"id":%s,"result":{"account":{"type":"apiKey"}}}\n' "$id" ;;
    *) [ -n "$id" ] && printf '{"id":%s,"result":{}}\n' "$id" ;;
  esac
done
"#
    .replace("CAPTURE", &capture.to_string_lossy());
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let instance = ProviderInstance {
        id: "codex-work".into(),
        driver: "codex".into(),
        server_url: Some("https://codex.example".into()),
        ..ProviderInstance::default()
    };
    let env = InstanceEnv {
        plain: vec![("PLAIN_SETTING".into(), "plain-value".into())],
        secrets: vec![("OPENAI_API_KEY".into(), "sk-codex-bound".into())],
    };
    let driver = CodexDriver::new(
        script.to_string_lossy().into_owned(),
        "workspace-write".into(),
    )
    .named(&instance, env);
    let launch_env = driver.instance_spawn_env(false);
    let desk = CodexAuthDesk::new();
    let script_path = script.to_string_lossy().into_owned();
    let status = desk
        .status("codex-work", &script_path, None, None, &launch_env)
        .await;
    assert_eq!(status.phase, CodexAuthPhase::Succeeded);
    assert_eq!(status.account.as_deref(), Some("API key"));
    assert_eq!(
        wait_for(&capture),
        "sk-codex-bound||plain-value",
        "the auth status app-server uses the selected connection's account, not an environment endpoint"
    );
    let text = format!("{status:?}");
    assert!(
        !text.contains("sk-codex-bound"),
        "the auth status never carries the bound secret: {text}"
    );
}
