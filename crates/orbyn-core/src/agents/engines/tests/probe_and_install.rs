use super::updates::FAILING_INSTALLER;
use super::*;

#[cfg(unix)]
fn write_probe_script(dir: &std::path::Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

#[cfg(unix)]
#[tokio::test]
async fn probe_status_reads_kiro_fx_antigravity_and_skips_engine_host() {
    use orbyn_contracts::PermissionMode;

    let dir = TempDir::new();
    let mut engines = manager(&dir);

    let kiro_script = write_probe_script(
        dir.path(),
        "fake-kiro",
        concat!(
            "if [ \"$1\" = --version ]; then echo v2.27.0; exit 0; fi\n",
            "if [ \"$1\" = whoami ] && [ \"$2\" = --format ] && [ \"$3\" = json ]; then\n",
            "  printf '{\"account\":\"alice@example.com\"}'\n",
            "  exit 0\n",
            "fi\n",
            "exit 1\n",
        ),
    );
    let kiro = engines
        .custom_driver_for(
            CustomEngine {
                id: "kiro".into(),
                name: "Kiro".into(),
                tier: EngineTier::Acp,
                target: kiro_script,
                args: vec!["acp".into()],
            },
            "kiro",
        )
        .unwrap();
    let kiro_status = engines.status_of(kiro.as_ref(), false).await;
    assert_eq!(kiro_status.version.as_deref(), Some("2.27.0"));
    assert_eq!(kiro_status.auth, AuthState::LoggedIn);
    assert_eq!(kiro_status.account.as_deref(), Some("alice@example.com"));
    assert_eq!(kiro_status.support, VersionSupport::Unknown);

    let fx_script = write_probe_script(
        dir.path(),
        "fake-fx",
        concat!(
            "if [ \"$1\" = --version ]; then echo 0.0.12; exit 0; fi\n",
            "if [ \"$1\" = status ] && [ \"$2\" = --json ]; then\n",
            "  printf '{\"auth\":\"missing\",\"modes\":[\"ask\",\"auto\"]}'\n",
            "  exit 0\n",
            "fi\n",
            "exit 1\n",
        ),
    );
    let fx = engines
        .custom_driver_for(
            CustomEngine {
                id: "fx".into(),
                name: "fx".into(),
                tier: EngineTier::Acp,
                target: fx_script,
                args: vec!["acp".into()],
            },
            "fx",
        )
        .unwrap();
    let fx_status = engines.status_of(fx.as_ref(), false).await;
    assert_eq!(fx_status.version.as_deref(), Some("0.0.12"));
    assert_eq!(fx_status.auth, AuthState::LoggedOut);
    assert_eq!(fx_status.support, VersionSupport::BelowMinimum);
    assert!(fx_status.compatibility.is_none());
    assert!(
        !fx_status
            .capabilities
            .permission_modes
            .contains(&PermissionMode::FullAccess),
        "FullAccess must be filtered out when fx status --json omits full-access"
    );
    assert!(
        fx_status
            .capabilities
            .permission_modes
            .contains(&PermissionMode::Supervised)
    );

    let agy_script = write_probe_script(
        dir.path(),
        "fake-agy",
        "if [ \"$1\" = --version ]; then echo agy_acp_server_1.5.0; exit 0; fi\nexit 1\n",
    );
    let agy = engines
        .custom_driver_for(
            CustomEngine {
                id: "antigravity".into(),
                name: "Antigravity".into(),
                tier: EngineTier::Acp,
                target: agy_script,
                args: Vec::new(),
            },
            "antigravity",
        )
        .unwrap();
    let agy_status = engines.status_of(agy.as_ref(), false).await;
    assert_eq!(agy_status.version.as_deref(), Some("1.5.0"));
    assert_eq!(agy_status.support, VersionSupport::BelowMinimum);
    assert!(agy_status.compatibility.is_none());

    // Signed manifest compatibility works for any family, not only Native/opencode.
    engines.manifest = serde_json::from_value(
        serde_json::json!({"engines": {"antigravity": {"minimum": "1.5.1", "tested": ["1.5.1"]}}}),
    )
    .unwrap();
    let agy_signed = engines.status_of(agy.as_ref(), false).await;
    assert_eq!(agy_signed.support, VersionSupport::BelowMinimum);
    assert!(agy_signed.compatibility.is_some());

    // Never execute `orbyn-engine-host --version`.
    let marker = dir.path().join("host-executed");
    let host_script = write_probe_script(
        dir.path(),
        "orbyn-engine-host",
        &format!("touch '{}'\necho 9.9.9\n", marker.display()),
    );
    let hosted_pi = engines
        .custom_driver_for(
            CustomEngine {
                id: "pi".into(),
                name: "Pi".into(),
                tier: EngineTier::Acp,
                target: host_script,
                args: Vec::new(),
            },
            "pi",
        )
        .unwrap();
    let pi_host_status = engines.status_of(hosted_pi.as_ref(), false).await;
    assert_eq!(pi_host_status.version, None);
    assert!(
        !marker.exists(),
        "probe_status must not execute orbyn-engine-host"
    );

    // Cursor CLI discovery never executes `--version` (ACP/host probes path and auth state only).
    let cursor_marker = dir.path().join("cursor-executed");
    let cursor_script = write_probe_script(
        dir.path(),
        "cursor-agent",
        &format!("touch '{}'\necho 0.166.0\n", cursor_marker.display()),
    );
    let cursor = engines
        .custom_driver_for(
            CustomEngine {
                id: "cursor".into(),
                name: "Cursor".into(),
                tier: EngineTier::Acp,
                target: cursor_script,
                args: Vec::new(),
            },
            "cursor",
        )
        .unwrap();
    let cursor_status = engines.status_of(cursor.as_ref(), false).await;
    assert_eq!(cursor_status.version, None);
    assert!(
        !cursor_marker.exists(),
        "probe_status must not run --version on cursor binaries"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn antigravity_instance_program_override_recomputes_launch_args() {
    use orbyn_contracts::ProviderInstance;

    let dir = TempDir::new();
    let engines = manager(&dir);

    let server_args_file = dir.path().join("server-args.txt");
    let server_script = write_probe_script(
        dir.path(),
        "agy_acp_server",
        &format!(
            "printf '%s\\n' \"$*\" > '{}'\nexit 1",
            server_args_file.display()
        ),
    );
    let server_instance = ProviderInstance {
        id: "agy-server".into(),
        driver: "antigravity".into(),
        name: None,
        accent: None,
        enabled: true,
        program: Some(server_script),
        args: Vec::new(),
        auto_compact_window: None,
        ..Default::default()
    };
    let server_driver = engines.instance_driver(&server_instance).unwrap();
    let _ = server_driver.models().await;
    assert_eq!(std::fs::read_to_string(&server_args_file).unwrap(), "\n");

    let cli_args_file = dir.path().join("cli-args.txt");
    let cli_script = write_probe_script(
        dir.path(),
        "agy",
        &format!(
            "printf '%s\\n' \"$*\" > '{}'\nexit 1",
            cli_args_file.display()
        ),
    );
    let cli_instance = ProviderInstance {
        id: "agy-cli".into(),
        driver: "antigravity".into(),
        name: None,
        accent: None,
        enabled: true,
        program: Some(cli_script),
        args: Vec::new(),
        auto_compact_window: None,
        ..Default::default()
    };
    let cli_driver = engines.instance_driver(&cli_instance).unwrap();
    let _ = cli_driver.models().await;
    assert_eq!(std::fs::read_to_string(&cli_args_file).unwrap(), "acp\n");
}

#[tokio::test]
async fn install_engine_refuses_unsupported_and_unknown_engines_without_recording_outcome() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    for id in ["grok", "muse", "cline", "nobody"] {
        let err = engines.install_engine(id, "test").await.unwrap_err();
        assert!(
            matches!(err, CoreError::UpdateUnavailable(_)),
            "expected UpdateUnavailable for {id}, got {err:?}"
        );
        assert!(
            engines.installs(id).await.unwrap().outcomes.is_empty(),
            "refused install for {id} must not record an outcome"
        );
    }
}

#[tokio::test]
async fn install_with_plan_fails_cleanly_when_installer_exits_nonzero() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    let plan = install::InstallPlan {
        program: "node".into(),
        args: vec!["-e".into(), FAILING_INSTALLER.into()],
        display_command: "node -e fail".into(),
        lock_key: "test-fail".into(),
    };
    let err = engines
        .install_with_plan("opencode", "test", Some(plan))
        .await
        .unwrap_err();
    assert!(!err.to_string().contains("ghp_abcdefghijklmnop"), "{err}");
    let kept = engines.installs("opencode").await.unwrap().outcomes;
    assert_eq!(kept.len(), 1);
    let outcome = &kept[0];
    assert!(!outcome.ok);
    assert_eq!(outcome.kind, orbyn_contracts::InstallKind::Install);
    assert_eq!(outcome.exit_status, Some(243));
    assert_eq!(
        outcome.reason.as_deref(),
        Some("The installer stopped with an error (exit status 243).")
    );
    assert_eq!(
        outcome.output.last().map(String::as_str),
        Some("npm error last line")
    );
}

#[tokio::test]
async fn install_command_returns_command_only_when_missing() {
    let dir = TempDir::new();
    let missing_claude = dir.path().join("no-claude");
    let config = EngineConfig {
        claude_program: missing_claude.to_string_lossy().into_owned(),
        lookup_latest: false,
        ..EngineConfig::default()
    };
    let engines = EngineManager::new(
        Arc::new(Store::open(&dir.path().join("store1.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        config.clone(),
    );
    assert_eq!(
        engines.install_command("claude").await,
        install::install_command("claude")
    );
    assert_eq!(engines.install_command("grok").await, None);
    // `manager` has no engine_host, so host-only `pi` is unavailable and suppressed.
    assert_eq!(engines.install_command("pi").await, None);
    assert!(matches!(
        engines.install_engine("pi", "test").await,
        Err(CoreError::UpdateUnavailable(_))
    ));

    #[cfg(unix)]
    {
        let installed_claude = write_probe_script(
            dir.path(),
            "claude",
            "if [ \"$1\" = --version ]; then echo '2.1.150 (Claude Code)'; exit 0; fi\nexit 1\n",
        );
        let mut config = config.clone();
        config.claude_program = installed_claude;
        let present = EngineManager::new(
            Arc::new(Store::open(&dir.path().join("store2.sqlite3"), "test").unwrap()),
            Arc::new(TerminalManager::default()),
            reqwest::Client::new(),
            config,
        );
        assert_eq!(present.install_command("claude").await, None);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn install_with_plan_emits_sse_records_outcome_and_reprobes_installed_engine() {
    use super::updates::next;

    let dir = TempDir::new();
    let target = dir.path().join("claude");
    let config = EngineConfig {
        claude_program: target.to_string_lossy().into_owned(),
        codex_program: dir.path().join("no-codex").to_string_lossy().into_owned(),
        known_engine_ids: Some(Vec::new()),
        lookup_latest: false,
        ..EngineConfig::default()
    };
    let engines = Arc::new(EngineManager::new(
        Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        config,
    ));
    assert!(!engines.status("claude").await.unwrap().installed);

    let script = format!(
        "printf 'downloading\\n'\n\
         cat <<'EOF' > '{}'\n\
         #!/bin/sh\n\
         if [ \"$1\" = --version ]; then echo '2.1.150 (Claude Code)'; exit 0; fi\n\
         exit 1\n\
         EOF\n\
         chmod 755 '{}'\n\
         printf 'installed\\n'\n",
        target.display(),
        target.display()
    );
    let plan = install::InstallPlan {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script],
        display_command: "curl -fsSL https://claude.ai/install.sh | bash".into(),
        lock_key: "install:claude".into(),
    };
    let mut events = engines.update_events();
    let status = engines
        .install_with_plan("claude", "person", Some(plan))
        .await
        .unwrap();
    assert!(status.installed);
    assert!(!status.updating);
    assert_eq!(status.version.as_deref(), Some("2.1.150"));
    assert_eq!(engines.install_command("claude").await, None);

    let EngineUpdateProgress::Started { engine, command } = next(&mut events).await else {
        panic!("expected Started event first");
    };
    assert_eq!(engine, "claude");
    assert_eq!(command, "curl -fsSL https://claude.ai/install.sh | bash");
    let mut outputs = Vec::new();
    loop {
        match next(&mut events).await {
            EngineUpdateProgress::Output { engine, line } => {
                assert_eq!(engine, "claude");
                outputs.push(line);
            }
            EngineUpdateProgress::Finished {
                engine,
                version,
                error,
            } => {
                assert_eq!(engine, "claude");
                assert_eq!(version.as_deref(), Some("2.1.150"));
                assert_eq!(error, None);
                break;
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert_eq!(outputs, ["downloading", "installed"]);

    let kept = engines.installs("claude").await.unwrap().outcomes;
    assert_eq!(kept.len(), 1);
    assert!(kept[0].ok);
    assert_eq!(kept[0].kind, orbyn_contracts::InstallKind::Install);
    assert_eq!(kept[0].to_version.as_deref(), Some("2.1.150"));

    let audit = engines.store.list_audit(None, 20).unwrap();
    let actions: Vec<&str> = audit.iter().map(|row| row.action.as_str()).collect();
    assert!(actions.contains(&"engine.install"));
    assert!(actions.contains(&"engine.install.result"));
}

#[tokio::test]
async fn recycle_host_for_credentials_clears_caches_and_ignores_unknown_families() {
    let dir = TempDir::new();
    let host_dir = dir.path().join("Contents/MacOS");
    std::fs::create_dir_all(&host_dir).unwrap();
    let host_program = host_dir.join("orbyn-engine-host");
    std::fs::write(&host_program, b"").unwrap();
    std::fs::create_dir_all(host_dir.join("../Resources/sdk/node_modules/@cursor/sdk")).unwrap();

    let host = crate::agents::driver::host::HostConfig::from_env(
        Some(host_program.into_os_string()),
        Some("0"),
    )
    .unwrap()
    .with_cursor(Some("1"));
    let engines = EngineManager::new(
        Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        EngineConfig {
            lookup_latest: false,
            engine_host: Some(host),
            ..EngineConfig::default()
        },
    );

    if !cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        let statuses = engines.statuses(false).await.unwrap();
        let cursor = statuses.iter().find(|s| s.id == "cursor").unwrap();
        assert!(cursor.installed);
        assert_eq!(cursor.auth, AuthState::LoggedOut);
        assert_eq!(cursor.sign_in_command, None);
    }

    let before = engines.change_epoch();
    engines.recycle_host_for_credentials("cursor").await;
    engines.recycle_host_for_credentials("not-a-family").await;
    assert!(engines.change_epoch() >= before + 2);
}
