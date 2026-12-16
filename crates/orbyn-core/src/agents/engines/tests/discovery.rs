use super::updates::Slow;
use super::*;

#[tokio::test(flavor = "current_thread")]
async fn provider_discovery_runs_off_async_thread_and_preserves_results() {
    let caller = std::thread::current().id();
    let statuses: Vec<EngineStatus> = vec![
        serde_json::from_value(serde_json::json!({
            "id": "codex", "name": "Codex", "tier": "native",
            "capabilities": {"streaming": true, "approvals": true, "resume": true, "mcp": true,
                "sandbox": true, "managed": true, "skill_delivery": [], "goal_control": false,
                "decline_feedback": false, "permission_modes": []},
            "installed": true, "path": "/fake/codex", "version": null, "auth": "unknown",
            "installer": "unknown", "latest": null, "support": "unknown",
            "update_command": null, "manual_hint": null, "sign_in_command": null,
            "updating": false, "problem": null
        }))
        .unwrap(),
    ];
    let facts = || {
        (
            vec!["antigravity"],
            vec![crate::agents::provider_list::Refused {
                id: "grok",
                path: "/fake/grok".into(),
            }],
        )
    };
    let (apps, refused) = facts();
    let expected = crate::agents::provider_list::list(&statuses, &apps, &refused);
    let actual = EngineManager::provider_list_with_discovery(statuses, move || {
        assert_ne!(
            std::thread::current().id(),
            caller,
            "discovery ran on async caller"
        );
        facts()
    })
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(actual).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn provider_discovery_panic_returns_internal_error() {
    let result = EngineManager::provider_list_with_discovery(Vec::new(), || {
        panic!("synthetic discovery failure")
    })
    .await;
    assert!(matches!(result, Err(CoreError::Internal(_))));
}

#[tokio::test(flavor = "current_thread")]
async fn provider_list_uses_cached_statuses() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    *engines.statuses.lock().await = Some(Vec::new());
    let actual = engines.provider_list().await.unwrap();
    let expected = crate::agents::provider_list::list(
        &[],
        &crate::agents::provider_list::installed_apps(),
        &crate::agents::provider_list::refused_programs(),
    );
    assert_eq!(
        serde_json::to_value(actual).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
}

#[tokio::test]
async fn provider_checks_off_keeps_the_list_but_a_refresh_still_reads() {
    use std::sync::atomic::Ordering::SeqCst;
    let dir = TempDir::new();
    let core = crate::app::Core::open(crate::CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();
    let slow = Slow::on(core.engines.clone(), dir);
    slow.engines.models("slow", false).await.unwrap();
    assert_eq!(slow.reads(), 1);
    core.set_preferences(
        None,
        &std::collections::BTreeMap::from([(
            "enable_provider_update_checks".to_owned(),
            serde_json::json!(false),
        )]),
    )
    .unwrap();
    // Old enough that the list would be read again, and the engine's key has moved on.
    slow.driver.generation.store(1, SeqCst);
    slow.engines
        .model_reads
        .age_all(MODELS_FRESH + Duration::from_secs(1));
    for cached in slow.engines.models.lock().await.values_mut() {
        cached.checked -= MODELS_KEY_CHECK + Duration::from_secs(1);
    }
    let kept = slow.engines.models("slow", false).await.unwrap();
    slow.engines.model_reads.settle().await;
    assert_eq!(kept.models[0].label, "Slow Model 0");
    assert_eq!(
        slow.reads(),
        1,
        "no automatic catalog read with the setting off"
    );
    let asked = slow.engines.models("slow", true).await.unwrap();
    assert_eq!(slow.reads(), 2);
    assert_eq!(asked.models[0].label, "Slow Model 1");
    drop(core);
}

/// An engine that counts how often it is asked for its latest version.
struct LatestDriver(Arc<std::sync::atomic::AtomicUsize>);

#[async_trait::async_trait]
impl EngineDriver for LatestDriver {
    fn descriptor(&self) -> crate::agents::driver::EngineDescriptor {
        let mut descriptor = KeyedDriver {
            key: None,
            failing: false,
            empty: false,
        }
        .descriptor();
        descriptor.id = "latest".into();
        descriptor
    }

    async fn probe(&self) -> crate::agents::driver::EngineProbe {
        crate::agents::driver::EngineProbe::default()
    }

    async fn start_run(
        &self,
        _spec: crate::agents::driver::RunSpec,
        _events: tokio::sync::mpsc::Sender<crate::agents::driver::EngineEvent>,
    ) -> Result<crate::agents::driver::RunHandle> {
        Err(CoreError::Unsupported("no run".into()))
    }

    async fn latest_version(&self) -> Option<String> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some("9.9.9".into())
    }
}

/// An engine whose probe is fixed, for the status a start issue is overlaid on.
struct StartIssueDriver {
    id: &'static str,
}

#[async_trait::async_trait]
impl EngineDriver for StartIssueDriver {
    fn descriptor(&self) -> crate::agents::driver::EngineDescriptor {
        crate::agents::driver::EngineDescriptor {
            id: self.id.into(),
            name: "Start Issue".into(),
            tier: EngineTier::Acp,
            capabilities: orbyn_contracts::EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: true,
                sandbox: false,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: Vec::new(),
                ..Default::default()
            },
        }
    }

    async fn probe(&self) -> crate::agents::driver::EngineProbe {
        crate::agents::driver::EngineProbe {
            path: Some("/bin/start-issue".into()),
            auth: Some(AuthState::NotApplicable),
            sign_in_command: Some("start-issue login".into()),
            ..Default::default()
        }
    }

    async fn start_run(
        &self,
        _spec: crate::agents::driver::RunSpec,
        _events: tokio::sync::mpsc::Sender<crate::agents::driver::EngineEvent>,
    ) -> Result<crate::agents::driver::RunHandle> {
        Err(CoreError::Unsupported("no run".into()))
    }
}

#[tokio::test]
async fn a_signed_out_start_issue_logs_out_the_status_and_keeps_its_sign_in() {
    use orbyn_contracts::EngineStartIssueKind;
    let dir = TempDir::new();
    let engines = manager(&dir);
    let id = "start-issue-status";
    engines.register(Arc::new(StartIssueDriver { id }));
    let message =
        "Start Issue says it is not signed in. Sign in with its own command, then try again.";
    super::super::start_issue::note_start_issue(id, EngineStartIssueKind::SignedOut, message);

    let status = engines.status(id).await.unwrap();
    assert_eq!(status.auth, AuthState::LoggedOut);
    assert_eq!(status.sign_in_command.as_deref(), Some("start-issue login"));
    assert_eq!(status.problem.as_deref(), Some(message));
    let issue = status.start_issue.expect("the issue is on the status");
    assert_eq!(issue.kind, EngineStartIssueKind::SignedOut);
    assert_eq!(issue.message, message);

    super::super::start_issue::clear_start_issue(id);
    let clean = engines.status(id).await.unwrap();
    assert_eq!(clean.auth, AuthState::NotApplicable);
    assert!(clean.start_issue.is_none());
    assert!(
        serde_json::to_value(&clean)
            .unwrap()
            .get("start_issue")
            .is_none()
    );
}

#[tokio::test]
async fn provider_checks_off_skips_the_latest_lookup_until_a_refresh() {
    use std::sync::atomic::Ordering::SeqCst;
    let lookups: Arc<std::sync::atomic::AtomicUsize> = Arc::default();
    let latest_of = |statuses: Vec<EngineStatus>| {
        statuses
            .into_iter()
            .find(|status| status.id == "latest")
            .unwrap()
            .latest
    };
    let open = |name: &str| {
        let dir = TempDir::new();
        let core = crate::app::Core::open(crate::CoreConfig::new(
            dir.path().join(name),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();
        core.engines
            .register(Arc::new(LatestDriver(lookups.clone())));
        (dir, core)
    };
    let (_on_dir, on) = open("on");
    assert_eq!(
        latest_of(on.engines.statuses(false).await.unwrap()),
        Some("9.9.9".into())
    );
    assert_eq!(
        lookups.swap(0, SeqCst),
        1,
        "setting on: the first status looks up"
    );

    let (_off_dir, off) = open("off");
    off.set_preferences(
        None,
        &std::collections::BTreeMap::from([(
            "enable_provider_update_checks".to_owned(),
            serde_json::json!(false),
        )]),
    )
    .unwrap();
    assert_eq!(latest_of(off.engines.statuses(false).await.unwrap()), None);
    assert_eq!(
        lookups.load(SeqCst),
        0,
        "setting off: no lookup on the first status"
    );
    off.engines.invalidate().await;
    off.engines.status("latest").await.unwrap();
    assert_eq!(
        lookups.load(SeqCst),
        0,
        "setting off: no lookup on an automatic status"
    );
    assert_eq!(
        latest_of(off.engines.statuses(true).await.unwrap()),
        Some("9.9.9".into())
    );
    assert_eq!(lookups.load(SeqCst), 1, "a refresh still looks up");
}

#[test]
fn a_turned_off_engine_is_refused_by_the_name_the_status_list_shows() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    engines
        .store
        .save_custom_engine(
            &CustomEngine {
                id: "own".into(),
                name: String::new(),
                tier: EngineTier::Acp,
                target: "agent-command".into(),
                args: Vec::new(),
            },
            "test",
        )
        .unwrap();
    let instances = serde_json::json!([
        { "id": "kiro-work", "driver": "kiro", "enabled": false },
        { "id": "own-work", "driver": "own", "enabled": false }
    ]);
    engines
        .store
        .change_settings(|_| {
            Ok((
                (),
                vec![crate::store::scoped_settings::SettingWrite::Global {
                    key: "pref:provider_instances".into(),
                    value: Some(instances.to_string()),
                }],
            ))
        })
        .unwrap();
    assert_eq!(
        engines
            .check_enabled("kiro-work")
            .unwrap_err()
            .public_message(),
        "Kiro is turned off."
    );
    assert_eq!(
        engines
            .check_enabled("own-work")
            .unwrap_err()
            .public_message(),
        "own-work is turned off."
    );
}

fn manager_with_pi_flag(dir: &TempDir, pi_flag: Option<&str>) -> EngineManager {
    let host = crate::agents::driver::host::HostConfig::from_env(
        Some("/nonexistent/orbyn-engine-host".into()),
        Some("0"),
    )
    .unwrap()
    .with_pi(pi_flag);
    EngineManager::new(
        Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        EngineConfig {
            engine_host: Some(host),
            ..EngineConfig::default()
        },
    )
}

#[tokio::test]
async fn pi_is_on_by_default_unless_opted_out_and_offers_only_no_approvals() {
    use orbyn_contracts::PermissionMode;
    // No host at all, or a host with Pi opted out (`0` or `false`): no Pi engine exists.
    let dir = TempDir::new();
    assert!(matches!(
        manager(&dir).driver("pi"),
        Err(CoreError::NotFound(_))
    ));
    for flag in [Some("0"), Some("false")] {
        let dir = TempDir::new();
        let engines = manager_with_pi_flag(&dir, flag);
        assert!(engines.known_engine_for("pi").is_none(), "{flag:?}");
        assert!(
            matches!(engines.driver("pi"), Err(CoreError::NotFound(_))),
            "{flag:?}"
        );
    }
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        return;
    }
    for flag in [None, Some(""), Some("1"), Some("true")] {
        let dir = TempDir::new();
        let engines = manager_with_pi_flag(&dir, flag);
        assert!(engines.known_engine_for("pi").is_some(), "{flag:?}");
        let driver = engines.driver("pi").expect("Pi is on by default");
        let descriptor = driver.descriptor();
        assert_eq!(descriptor.id, "pi");
        assert_eq!(descriptor.name, "Pi");
        assert_eq!(
            descriptor.capabilities.permission_modes,
            [
                PermissionMode::Supervised,
                PermissionMode::AutoEdits,
                PermissionMode::FullAccess,
            ],
            "Pi supports Supervised, AutoEdits, and FullAccess"
        );
        // Wrapped by the host: Claude stays present too.
        assert!(engines.driver("claude").is_ok());
    }
}

#[test]
fn cursor_is_not_duplicated_when_host_slot_and_path_both_exist_and_respects_opt_out() {
    use orbyn_contracts::PermissionMode;

    let bin = TempDir::new();
    let program = bin
        .path()
        .join(format!("cursor-agent{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let search = std::env::join_paths([bin.path()]).unwrap();
    assert!(known_engine("cursor").unwrap().found_in(&search));

    let make_manager = |cursor_flag: Option<&str>, known_engine_ids: Option<Vec<String>>| {
        let dir = TempDir::new();
        let host = crate::agents::driver::host::HostConfig::from_env(
            Some("/nonexistent/orbyn-engine-host".into()),
            Some("0"),
        )
        .unwrap()
        .with_cursor(cursor_flag);
        let engines = EngineManager::new(
            Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap()),
            Arc::new(TerminalManager::default()),
            reqwest::Client::new(),
            EngineConfig {
                known_engine_ids,
                engine_host: Some(host),
                ..EngineConfig::default()
            },
        );
        (dir, engines)
    };

    if !cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        let (_dir, engines) = make_manager(None, None);
        let drivers = engines.all_drivers_with(|e| e.found_in(&search)).unwrap();
        let cursors: Vec<_> = drivers
            .iter()
            .filter(|d| d.descriptor().id == "cursor")
            .collect();
        assert_eq!(cursors.len(), 1, "cursor must not be duplicated");
        assert_eq!(
            cursors[0].descriptor().capabilities.permission_modes,
            [PermissionMode::NoApprovals],
            "default-on host slot wraps cursor"
        );
    }

    // `known_engine_ids: Some(vec![])` leaves cursor out even when the host slot is on.
    let (_dir, empty_known) = make_manager(None, Some(Vec::new()));
    let drivers = empty_known
        .all_drivers_with(|e| e.found_in(&search))
        .unwrap();
    assert!(drivers.iter().all(|d| d.descriptor().id != "cursor"));

    // Opting out of the cursor host slot leaves cursor out when not on PATH, and falls back to ACP when on PATH.
    let (_dir, opted_out) = make_manager(Some("0"), None);
    let absent = opted_out.all_drivers_with(|_| false).unwrap();
    assert!(absent.iter().all(|d| d.descriptor().id != "cursor"));
    let from_path = opted_out.all_drivers_with(|e| e.found_in(&search)).unwrap();
    let cursors: Vec<_> = from_path
        .iter()
        .filter(|d| d.descriptor().id == "cursor")
        .collect();
    assert_eq!(cursors.len(), 1);
    assert_eq!(
        cursors[0].descriptor().capabilities.permission_modes,
        PermissionMode::ALL,
        "opted-out host slot leaves the known ACP driver untouched"
    );
}

#[tokio::test]
async fn saving_pi_instances_refuses_invalid_launch_arguments_and_accepts_valid_ones() {
    use std::collections::BTreeMap;

    use crate::Core;
    use crate::app::CoreConfig;

    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.engine_host = Some(
        crate::agents::driver::host::HostConfig::from_env(
            Some("/nonexistent/orbyn-engine-host".into()),
            Some("0"),
        )
        .unwrap()
        .with_pi(Some("1")),
    );
    let core = Core::open(config).unwrap();
    if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        // HostConfig disables the engine host on macOS x86_64; register `pi` locally so
        // `check_instances` still exercises `instances::check -> pi_args::check`.
        core.store
            .save_custom_engine(
                &CustomEngine {
                    id: "pi".into(),
                    name: "Pi".into(),
                    tier: EngineTier::Acp,
                    target: "pi".into(),
                    args: Vec::new(),
                },
                "test",
            )
            .unwrap();
    }

    let save = |instances: serde_json::Value| {
        core.set_preferences(
            None,
            &BTreeMap::from([(instances::PREFERENCE.to_owned(), instances)]),
        )
    };

    for bad_args in [
        serde_json::json!(["--mode", "json"]),
        serde_json::json!(["--extension", "/tmp/ext.mjs"]),
        serde_json::json!(["-e=/tmp/ext.mjs"]),
        serde_json::json!(["--provider", "openrouter"]),
        serde_json::json!(["hello"]),
    ] {
        let err = save(serde_json::json!([
            { "id": "pi-work", "driver": "pi", "args": bad_args }
        ]))
        .unwrap_err();
        assert!(
            matches!(err, CoreError::Invalid(_)),
            "expected Invalid for {bad_args}, got {err:?}"
        );
    }

    save(serde_json::json!([{
        "id": "pi-work",
        "driver": "pi",
        "args": ["--provider", "openrouter", "--model", "deepseek/v4", "--thinking=high", "--account", "work"]
    }]))
    .unwrap();
    assert!(core.engines.driver("pi-work").is_ok());

    // Even if a stored custom `pi` engine carries invalid args, building its driver refuses them.
    core.store
        .save_custom_engine(
            &CustomEngine {
                id: "pi".into(),
                name: "Pi".into(),
                tier: EngineTier::Acp,
                target: "pi".into(),
                args: vec!["--api-key".into(), "secret".into()],
            },
            "test",
        )
        .unwrap();
    assert!(matches!(
        core.engines.driver("pi"),
        Err(CoreError::Invalid(_))
    ));
}
