use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::agents::driver::EngineDriver;
use crate::agents::driver::claude::ClaudeDriver;
use crate::agents::driver::host::{
    CrashInfo, CrashKind, ExitRecord, HostConfig, HostHub, HostRestart, HostSdk, HostSpec, Pool,
    Timings,
};

fn status(state: HostState) -> HostStatus {
    HostStatus {
        family: "cursor".into(),
        state,
        host_version: Some("0.1.0".into()),
        restart_count: 2,
        last_crash: None,
        threads: Vec::new(),
        last_error: None,
        since: None,
        sdk: None,
        capabilities: None,
        pooled: false,
        restart: None,
        stops_in_window: None,
        has_driver: false,
        sdk_missing: false,
    }
}

#[test]
fn every_state_maps_to_the_names_the_ui_reads() {
    let cases = [
        (HostState::Idle, EngineHostState::NotStarted),
        (HostState::Stopped, EngineHostState::Stopped),
        (HostState::Crashed, EngineHostState::Crashed),
        (HostState::Starting, EngineHostState::Starting),
        (HostState::Ready, EngineHostState::Running),
        (
            HostState::Restarting {
                attempt: 1,
                last_error: "x".into(),
            },
            EngineHostState::Restarting,
        ),
        (
            HostState::Unavailable { reason: "x".into() },
            EngineHostState::CantStart,
        ),
        (
            HostState::Mismatch { app: 1, host: 2 },
            EngineHostState::VersionMismatch,
        ),
        (
            HostState::NotUsed(NotUsed::FlagOff),
            EngineHostState::NotUsed,
        ),
    ];
    for (state, expect) in cases {
        assert_eq!(contract(&status(state)).state, expect);
    }
}

#[test]
fn the_wire_names_are_snake_case() {
    let names: Vec<String> = [
        EngineHostState::NotStarted,
        EngineHostState::CantStart,
        EngineHostState::VersionMismatch,
        EngineHostState::NotUsed,
    ]
    .iter()
    .map(|state| serde_json::to_string(state).unwrap())
    .collect();
    assert_eq!(
        names,
        [
            "\"not_started\"",
            "\"cant_start\"",
            "\"version_mismatch\"",
            "\"not_used\""
        ]
    );
}

#[test]
fn a_mismatch_carries_both_numbers_and_the_action() {
    let wire = contract(&status(HostState::Mismatch { app: 1, host: 2 }));
    assert_eq!((wire.protocol_app, wire.protocol_host), (Some(1), Some(2)));
    assert_eq!(wire.action.as_deref(), Some("Update Orbyn"));
    let off = contract(&status(HostState::NotUsed(NotUsed::UnsupportedPlatform)));
    assert_eq!(off.not_used, Some(EngineHostNotUsed::UnsupportedPlatform));
}

#[test]
fn the_last_crash_has_exit_kind_time_and_a_redacted_capped_tail() {
    let stderr = format!(
        "boot ok\nANTHROPIC_API_KEY=sk-ant-api03-abcdefghijklmnop\n{}",
        "x ".repeat(2000)
    );
    let mut crash = CrashInfo::new(CrashKind::Exited, "The engine host exited (exit code 3)")
        .with_stderr(&stderr);
    crash.exit = Some(ExitRecord {
        code: Some(3),
        signal: None,
    });
    let mut s = status(HostState::Restarting {
        attempt: 1,
        last_error: String::new(),
    });
    s.last_crash = Some((crash, 1_700_000_000));
    let wire = contract(&s);
    let crash = wire.last_crash.unwrap();
    assert_eq!(crash.exit_code, Some(3));
    assert_eq!(crash.signal, None);
    assert_eq!(crash.at, "2023-11-14T22:13:20Z");
    assert_eq!(crash.error_kind, EngineHostErrorKind::Exited);
    assert!(!crash.stderr_tail.contains("sk-ant"));
    assert!(!crash.stderr_tail.contains("ANTHROPIC_API_KEY"));
    assert!(crash.stderr_tail.chars().count() <= 1024);
    assert_eq!(wire.restart_count, 2);
    assert_eq!(wire.host_version.as_deref(), Some("0.1.0"));
}

#[test]
fn a_signal_exit_is_reported_as_a_signal() {
    let mut crash = CrashInfo::new(CrashKind::Exited, "gone");
    crash.exit = Some(ExitRecord {
        code: None,
        signal: Some(9),
    });
    let mut s = status(HostState::Crashed);
    s.last_crash = Some((crash, 0));
    let wire = contract(&s).last_crash.unwrap();
    assert_eq!((wire.exit_code, wire.signal), (None, Some(9)));
}

#[test]
fn the_status_json_has_no_environment_or_arguments() {
    let json = serde_json::to_string(&contract(&status(HostState::Ready))).unwrap();
    for word in ["env", "args", "argv", "key", "token"] {
        assert!(!json.contains(word), "{word} in {json}");
    }
}

#[test]
fn the_threads_working_and_the_last_error_kind_are_on_the_wire_and_absent_when_there_are_none() {
    let quiet = contract(&status(HostState::Ready));
    assert_eq!((quiet.threads, quiet.last_error_kind), (None, None));
    let json = serde_json::to_value(contract(&status(HostState::Ready))).unwrap();
    assert!(json.get("threads").is_none() && json.get("last_error_kind").is_none());

    let mut busy = status(HostState::Ready);
    busy.threads = vec!["t-1".into(), "t-2".into()];
    busy.last_error = Some(crate::agents::driver::host::ErrorKind::SessionLost);
    let wire = contract(&busy);
    let threads = wire.threads.unwrap();
    assert_eq!(threads.len(), 2);
    assert_eq!(
        (
            threads[0].thread_id.as_str(),
            threads[0].family.as_str(),
            threads[0].state
        ),
        (
            "t-1",
            "cursor",
            orbyn_contracts::EngineHostThreadState::Running
        )
    );
    assert_eq!(
        serde_json::to_value(wire.last_error_kind).unwrap(),
        serde_json::json!("session_lost")
    );
}

#[test]
fn a_running_host_reports_when_it_started_its_sdk_and_what_it_can_do() {
    let mut running = status(HostState::Ready);
    running.since = Some(1_700_000_000);
    running.sdk = Some(HostSdk {
        name: "@cursor/sdk".into(),
        version: "0.3.321".into(),
    });
    running.capabilities = Some(vec!["steer".into(), "fork".into()]);
    let wire = contract(&running);
    assert_eq!(wire.since.as_deref(), Some("2023-11-14T22:13:20Z"));
    let sdk = wire.sdk.as_ref().unwrap();
    assert_eq!(
        (sdk.name.as_str(), sdk.version.as_str()),
        ("@cursor/sdk", "1.5.5")
    );
    assert_eq!(wire.capabilities, Some(vec!["steer".into(), "fork".into()]));
    let json = serde_json::to_value(&wire).unwrap();
    assert_eq!(json["since"], "2023-11-14T22:13:20Z");
    assert_eq!(json["sdk"]["name"], "@cursor/sdk");
    assert_eq!(json["capabilities"][1], "fork");
}

#[tokio::test]
async fn a_wrapped_rust_driver_is_reported_and_a_bare_pool_is_not() {
    let config = HostConfig {
        program: "/nonexistent/orbyn-engine-host".into(),
        cursor: true,
        acp: false,
        pi: false,
        timings: Timings::default(),
    };
    let hub = HostHub::new(&config);
    let inner: Arc<dyn EngineDriver> =
        Arc::new(ClaudeDriver::new("claude".into(), Duration::from_secs(1)));
    let _hosted = hub.wrap("cursor", inner, "cursor-agent".into());
    let statuses = hub.statuses().await;
    let wrapped = statuses
        .into_iter()
        .find(|status| status.family == "cursor")
        .expect("cursor is in the hub");
    assert!(contract(&wrapped).has_driver);

    let spec = HostSpec {
        program: "/nonexistent/orbyn-engine-host".into(),
        args: Vec::new(),
        env: Vec::new(),
        instance: "test".into(),
    };
    let bare = Pool::new("cursor", spec, Timings::default(), None);
    assert!(!contract(&bare.status().await).has_driver);
}

#[test]
fn a_missing_sdk_is_reported_and_absent_when_the_sdk_is_there() {
    let quiet = contract(&status(HostState::Ready));
    assert!(!quiet.sdk_missing);
    assert!(
        serde_json::to_value(&quiet)
            .unwrap()
            .get("sdk_missing")
            .is_none()
    );
    let mut missing = status(HostState::Ready);
    missing.sdk_missing = true;
    let wire = contract(&missing);
    assert!(wire.sdk_missing);
    assert_eq!(serde_json::to_value(&wire).unwrap()["sdk_missing"], true);
}

#[test]
fn a_restarting_host_reports_the_try_the_limit_and_the_wait() {
    let mut restarting = status(HostState::Restarting {
        attempt: 3,
        last_error: "x".into(),
    });
    restarting.restart = Some(HostRestart {
        attempt: 3,
        limit: 5,
        next_try_seconds: Some(4),
    });
    let restart = contract(&restarting).restart.unwrap();
    assert_eq!(
        (restart.attempt, restart.limit, restart.next_try_seconds),
        (3, 5, Some(4))
    );
}

#[test]
fn a_family_that_gave_up_reports_its_stops_in_the_window() {
    let mut failed = status(HostState::Unavailable { reason: "x".into() });
    failed.stops_in_window = Some(5);
    assert_eq!(contract(&failed).stops_in_window, Some(5));
}

#[test]
fn a_pooled_host_says_it_serves_every_thread() {
    let mut running = status(HostState::Ready);
    running.pooled = true;
    let wire = contract(&running);
    assert!(wire.pooled);
    assert_eq!(serde_json::to_value(&wire).unwrap()["pooled"], true);
}

#[test]
fn every_protocol_error_kind_has_a_name_on_the_wire() {
    use crate::agents::driver::host::ErrorKind as K;
    let kinds = [
        (K::Auth, "auth"),
        (K::RateLimit, "rate_limit"),
        (K::Network, "network"),
        (K::InvalidRequest, "invalid_request"),
        (K::Unsupported, "unsupported"),
        (K::Cancelled, "cancelled"),
        (K::Engine, "engine"),
        (K::Host, "host"),
        (K::SessionLost, "session_lost"),
    ];
    for (kind, name) in kinds {
        let mut one = status(HostState::Ready);
        one.last_error = Some(kind);
        assert_eq!(
            serde_json::to_value(contract(&one).last_error_kind).unwrap(),
            serde_json::json!(name)
        );
    }
    // A kind the host did not name is not shown.
    let mut unknown = status(HostState::Ready);
    unknown.last_error = Some(K::Unknown);
    assert_eq!(contract(&unknown).last_error_kind, None);
}

#[tokio::test]
async fn core_stop_background_task_routes_through_claude_cli_or_returns_not_found() {
    let dir = crate::testing::TempDir::new();
    let project_dir = dir.path().join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.engine_host = None;
    let core = crate::Core::open(config).unwrap();
    let project = core
        .store
        .add_project(crate::store::NewProject {
            path: project_dir.to_str().unwrap(),
            name: "P",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let add_thread = |title: &str| {
        core.store
            .create_thread(crate::store::NewThread {
                project_id: project.id.clone(),
                title: title.into(),
                engine: "claude".into(),
                model: None,
                cwd: project_dir.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap()
    };
    let thread = add_thread("Thread");
    assert_eq!(
        core.stop_background_task("missing", "bg-1")
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    assert_eq!(
        core.stop_background_task(&thread.id, "bg-1")
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let run_dir = dir.path().join("run");
        std::fs::create_dir_all(&run_dir).unwrap();
        let (stdin_log, script) = (dir.path().join("stdin.log"), dir.path().join("fake-claude"));
        std::fs::write(&script, format!(
            "#!/bin/sh\nread -r p\nprintf '%s\\n' \"$p\" >> '{log}'\n\
             echo '{{\"type\":\"system\",\"subtype\":\"task_started\",\"task_id\":\"bg-cli-1\",\"task_type\":\"local_bash\",\"description\":\"w\"}}'\n\
             while read -r line; do\n  printf '%s\\n' \"$line\" >> '{log}'\n  case \"$line\" in *\"stop_task\"*) \
             echo '{{\"type\":\"system\",\"subtype\":\"task_notification\",\"task_id\":\"bg-cli-1\",\"status\":\"stopped\"}}'; \
             echo '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false}}'; exit 0;; esac\ndone\n",
            log = stdin_log.display()
        )).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let driver = ClaudeDriver::new(
            script.to_string_lossy().into_owned(),
            Duration::from_secs(5),
        );
        let (events_tx, mut events_rx) = tokio::sync::mpsc::channel(64);
        let spec = crate::agents::driver::RunSpec {
            run_id: "r".into(),
            thread_id: thread.id.clone(),
            cwd: project_dir.clone(),
            checkout: project_dir.clone(),
            library: dir.path().to_path_buf(),
            local_skills: None,
            prompt: "bg".into(),
            user_prompt: "bg".into(),
            context: String::new(),
            kind: crate::agents::driver::RunKind::Turn,
            mode: orbyn_contracts::PermissionMode::Supervised,
            model: None,
            effort: None,
            options: Default::default(),
            resume: None,
            mcp_url: None,
            server_url: None,
            run_dir,
            confine: None,
            crew_task: None,
            result_schema: None,
            attachments: vec![],
            forge_identity: None,
        };
        let handle = driver.start_run(spec, events_tx).await.unwrap();
        crate::testing::poll_until(Duration::from_secs(5), || {
            crate::agents::driver::claude::protocol_has_live_task_for_test(&thread.id, "bg-cli-1")
                .then_some(())
        })
        .await
        .unwrap();

        let other = add_thread("Other");
        assert_eq!(
            core.stop_background_task(&other.id, "bg-cli-1")
                .await
                .unwrap_err()
                .code(),
            "not_found"
        );
        core.stop_background_task(&thread.id, "bg-cli-1")
            .await
            .unwrap();
        while let Some(ev) = tokio::time::timeout(Duration::from_secs(5), events_rx.recv())
            .await
            .unwrap()
        {
            if matches!(
                ev,
                crate::agents::driver::EngineEvent::Finished(
                    crate::agents::driver::EngineOutcome::Completed
                )
            ) {
                break;
            }
        }
        let _ = handle.task.await;
        let logged = std::fs::read_to_string(&stdin_log).unwrap();
        assert!(
            logged.contains("\"subtype\":\"stop_task\"")
                && logged.contains("\"task_id\":\"bg-cli-1\"")
        );
        assert_eq!(
            core.stop_background_task(&thread.id, "bg-cli-1")
                .await
                .unwrap_err()
                .code(),
            "not_found"
        );
    }
}

#[tokio::test]
async fn the_status_stream_wakes_for_a_run_error_and_the_sdk_flags_without_changing_state() {
    use futures_util::StreamExt;
    let dir = crate::testing::TempDir::new();
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.engine_host = Some(HostConfig {
        program: dir.path().join("missing-engine-host"),
        cursor: true,
        acp: false,
        pi: false,
        timings: Timings::default(),
    });
    let core = crate::Core::open(config).unwrap();
    let pool = core.engines.cursor_host_pool().unwrap();
    let mut stream = Box::pin(core.engines.host_status_stream());
    let wait = Duration::from_secs(5);
    macro_rules! next_cursor {
        () => {{
            let list = tokio::time::timeout(wait, stream.next())
                .await
                .unwrap()
                .unwrap();
            list.into_iter()
                .find(|entry| entry.family == "cursor")
                .unwrap()
        }};
    }
    assert_eq!(next_cursor!().last_error_kind, None);
    pool.note_run(Some(ErrorKind::SessionLost));
    let failed = next_cursor!();
    assert_eq!(failed.state, EngineHostState::NotStarted);
    assert_eq!(
        failed.last_error_kind,
        Some(EngineHostRunError::SessionLost)
    );
    pool.note_sdk_missing();
    assert!(next_cursor!().sdk_missing);
    pool.note_sdk_present();
    assert!(!next_cursor!().sdk_missing);
}
