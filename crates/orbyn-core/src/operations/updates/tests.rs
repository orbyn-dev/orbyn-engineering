use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use orbyn_contracts::{
    CreateThread, EngineCapabilities, EngineTier, InstallerKind, RunState, ServerSettings,
    WorkspaceSetup,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::{
    CoreConfig,
    agents::driver::{
        EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, RunHandle,
        RunSpec, UpdatePlan,
    },
    app::Core,
    testing::{TempDir, library, run_git},
};

struct Fake {
    update: &'static str,
    version: &'static str,
    probes: std::sync::atomic::AtomicU64,
}

#[async_trait]
impl EngineDriver for Fake {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "fake".into(),
            name: "Fake".into(),
            tier: EngineTier::Terminal,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: false,
                mcp: false,
                sandbox: false,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: Some("/bin/sh".into()),
            // Each read differs, as a real update's would: see `update` in engines.
            version: Some(format!(
                "{}.{}",
                self.version,
                self.probes
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            )),
            ..EngineProbe::default()
        }
    }

    async fn update_plan(&self, _: &EngineProbe) -> Option<UpdatePlan> {
        Some(UpdatePlan {
            installer: InstallerKind::SelfManaged,
            program: "/bin/sh".into(),
            args: vec!["-c".into(), self.update.into()],
            lock_key: "fake".into(),
        })
    }

    async fn latest_version(&self) -> Option<String> {
        Some("9.9.9".into())
    }

    async fn start_run(
        &self,
        _spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> crate::error::Result<RunHandle> {
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let task = tokio::spawn(async move {
            stop.cancelled().await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                .await;
        });
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

struct Fixture {
    core: Core,
    upstream: PathBuf,
    thread: String,
    fake: Arc<Fake>,
    _dir: TempDir,
}

async fn fixture(update: &'static str) -> Fixture {
    fixture_with(update, false).await
}

/// `online` is not ORBYN_OFFLINE: the scheduled check runs.
async fn fixture_with(update: &'static str, online: bool) -> Fixture {
    let dir = TempDir::new();
    let upstream = library(&dir.path().join("upstream"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = online;
    let core = Core::open(config).unwrap();
    let fake = Arc::new(Fake {
        update,
        version: "1.0.0",
        probes: Default::default(),
    });
    core.engines.register(fake.clone());
    core.setup_workspace(WorkspaceSetup {
        url: Some(upstream.to_string_lossy().into_owned()),
        adopt_path: None,
    })
    .await
    .unwrap();
    let project = core.new_project("app", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id),
            engine: "fake".into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: std::collections::BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap()
        .id;
    Fixture {
        _dir: dir,
        core,
        upstream,
        thread,
        fake,
    }
}

fn upstream_commit(upstream: &Path) {
    std::fs::write(upstream.join("incoming"), "x").unwrap();
    run_git(upstream, &["add", "."]);
    run_git(upstream, &["commit", "-q", "-m", "incoming change"]);
}

async fn wait_running(core: &Core, run: &str) {
    for _ in 0..2500 {
        if core.store.run(run).unwrap().state == RunState::Running {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("run stayed {:?}", core.store.run(run).unwrap());
}

async fn wait_stopped(core: &Core, run: &str) {
    for _ in 0..2500 {
        if core.store.run(run).unwrap().state.is_terminal() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("run never ended");
}

#[tokio::test]
async fn a_check_reads_and_applies_nothing() {
    let f = fixture("exit 0").await;
    upstream_commit(&f.upstream);
    let before = f.core.workspace.identity().await.unwrap().0;
    let status = f.core.updates.check().await;
    assert_eq!(status.library.behind, 1);
    assert_eq!(status.library.incoming[0].subject, "incoming change");
    assert!(status.library.can_apply);
    assert!(status.checked_at.is_some());
    assert_eq!(f.core.workspace.identity().await.unwrap().0, before);
    let fake = status
        .engines
        .iter()
        .find(|engine| engine.id == "fake")
        .unwrap();
    assert!(fake.can_apply);
    let audit = f.core.store.list_audit(None, 50).unwrap();
    assert!(audit.iter().all(|row| !row.action.contains("update")));
}

#[tokio::test]
async fn a_failed_fetch_keeps_the_prior_result() {
    let f = fixture("exit 0").await;
    upstream_commit(&f.upstream);
    let good = f.core.updates.check().await;
    assert!(good.error.is_none());
    std::fs::remove_dir_all(&f.upstream).unwrap();
    let failed = f.core.updates.check().await;
    assert!(failed.error.unwrap().contains("Library"));
    assert_eq!(failed.checked_at, good.checked_at);
    assert_eq!(failed.library.behind, 1, "what was known stays");
    assert_eq!(failed.library.incoming, good.library.incoming);
}

#[tokio::test]
async fn a_dirty_library_is_shown_but_not_applied() {
    let f = fixture("exit 0").await;
    upstream_commit(&f.upstream);
    let root = f.core.workspace.root().unwrap();
    std::fs::write(root.join("AGENTS.md"), "local edit").unwrap();
    let status = f.core.updates.check().await;
    assert!(status.library.dirty);
    assert!(!status.library.can_apply);
    let result = f.core.updates.apply_all("t").await.unwrap();
    assert!(result.steps.iter().all(|step| step.target != "library"));
    assert_eq!(f.core.updates.status().await.library.behind, 1);
    assert_eq!(
        std::fs::read_to_string(root.join("AGENTS.md")).unwrap(),
        "local edit"
    );
}

#[tokio::test]
async fn apply_all_is_refused_while_a_run_is_active() {
    let f = fixture("exit 0").await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    wait_running(&f.core, &run.id).await;
    assert!(matches!(
        f.core.updates.apply_all("t").await,
        Err(CoreError::RunsActive)
    ));
    let fake = f
        .core
        .updates
        .check()
        .await
        .engines
        .into_iter()
        .find(|engine| engine.id == "fake")
        .unwrap();
    assert!(!fake.can_apply);
    f.core.runs.cancel(&run.id).unwrap();
    wait_stopped(&f.core, &run.id).await;
}

#[tokio::test]
async fn apply_all_runs_engines_then_library_and_stops_at_the_first_failure() {
    let f = fixture("echo no registry >&2; exit 3").await;
    upstream_commit(&f.upstream);
    f.core.updates.check().await;
    let before = f.core.workspace.identity().await.unwrap().0;
    let result = f.core.updates.apply_all("t").await.unwrap();
    let last = result.steps.last().unwrap();
    assert_eq!(last.target, "engine:fake");
    assert!(!last.ok);
    assert!(last.message.as_deref().unwrap().contains("no registry"));
    assert_eq!(
        f.core.workspace.identity().await.unwrap().0,
        before,
        "the library waited"
    );

    let f = fixture("exit 0").await;
    upstream_commit(&f.upstream);
    f.core.updates.check().await;
    let result = f.core.updates.apply_all("t").await.unwrap();
    let order: Vec<&str> = result
        .steps
        .iter()
        .map(|step| step.target.as_str())
        .collect();
    assert_eq!(order, ["engine:fake", "library"]);
    assert!(result.steps.iter().all(|step| step.ok));
    let actions: Vec<String> = f
        .core
        .store
        .list_audit(None, 20)
        .unwrap()
        .into_iter()
        .map(|row| row.action)
        .collect();
    for action in ["updates.apply_all", "engine.update", "workspace.update"] {
        assert!(actions.iter().any(|row| row == action), "{action}");
    }
}

#[tokio::test]
async fn server_mode_cannot_replace_itself() {
    let f = fixture("exit 0").await;
    let status = f.core.updates.check().await;
    assert_eq!(status.app.mode, AppMode::Server);
    assert!(status.app.unconfigured);
    assert!(!status.app.can_apply);
    assert!(
        status
            .app
            .blocked_reason
            .unwrap()
            .contains("--update-manifest")
    );
    assert!(matches!(
        f.core.updates.apply_app("t").await,
        Err(CoreError::UpdateUnavailable(_))
    ));
}

#[tokio::test]
async fn shell_lines_drive_app_state_and_junk_is_ignored() {
    let f = fixture("exit 0").await;
    let mut lines = f.core.updates.attach_shell();
    let updates = &f.core.updates;
    let version = updates.subscribe();
    for junk in ["not json", "{", "[]", "{\"type\":\"from_the_future\"}", ""] {
        updates.on_shell_line(junk);
    }
    assert_eq!(*version.borrow(), 0, "ignored lines change nothing");
    updates.check().await;
    assert_eq!(lines.recv().await.unwrap()["type"], "check_app_update");
    updates.on_shell_line(
        r#"{"type":"app_update_available","release_id":"r1","version":"99.0.0","notes":"new"}"#,
    );
    let app = updates.status().await.app;
    assert_eq!(app.mode, AppMode::Desktop);
    assert!(app.can_apply);
    assert_eq!(app.notes.as_deref(), Some("new"));
    updates
        .download_app(
            "t",
            AppUpdateRequest {
                release_id: "r1".into(),
                operation: 0,
            },
        )
        .await
        .unwrap();
    assert_eq!(lines.recv().await.unwrap()["type"], "download_app_update");
    updates.on_shell_line(r#"{"type":"app_update_progress","release_id":"r1","operation":1,"downloaded":5,"total":10}"#);
    assert_eq!(updates.status().await.app.downloaded, Some(5));
    updates.on_shell_line(r#"{"type":"app_update_none"}"#);
    assert!(!updates.status().await.app.can_apply);
    updates.on_shell_line(r#"{"type":"app_update_unconfigured"}"#);
    assert!(updates.status().await.app.unconfigured);
}

#[tokio::test]
async fn a_check_failure_during_install_preserves_admission_and_progress() {
    let f = fixture("exit 0").await;
    let updates = &f.core.updates;
    let mut lines = updates.attach_shell();
    updates.on_shell_line(
        r#"{"type":"app_update_available","release_id":"r1","version":"99.0.0","notes":"new"}"#,
    );
    updates.apply_app("t").await.unwrap();
    assert_eq!(lines.recv().await.unwrap()["type"], "download_app_update");
    updates.on_shell_line(r#"{"type":"app_update_progress","release_id":"r1","operation":1,"downloaded":5,"total":10}"#);

    updates.on_shell_line(r#"{"type":"app_update_check_failed","message":"check unavailable"}"#);
    let status = updates.status().await;
    assert_eq!(status.error.as_deref(), Some("check unavailable"));
    let admission = f.core.runs.admit(&f.thread, "go", "t");
    let held = matches!(&admission, Err(CoreError::Updating));
    if let Ok(run) = admission {
        f.core.runs.cancel(&run.id).unwrap();
        wait_stopped(&f.core, &run.id).await;
    }

    assert!(
        held,
        "a check failure must not release an active install hold"
    );
    assert_eq!(status.app.downloaded, Some(5));
    assert_eq!(status.app.total, Some(10));
    assert_eq!(status.app.latest.as_deref(), Some("99.0.0"));
    assert_eq!(status.app.notes.as_deref(), Some("new"));

    updates.on_shell_line(r#"{"type":"app_update_failed","release_id":"r1","operation":1,"message":"install failed"}"#);
    let status = updates.status().await;
    assert_eq!(status.app.update_error.as_deref(), Some("install failed"));
    assert_eq!(status.app.downloaded, None);
    assert_eq!(status.app.total, None);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    f.core.runs.cancel(&run.id).unwrap();
    wait_stopped(&f.core, &run.id).await;
}

#[tokio::test]
async fn a_check_failure_without_an_install_does_not_hold_admission() {
    let f = fixture("exit 0").await;
    let updates = &f.core.updates;
    let lines = updates.attach_shell();
    updates.on_shell_line(r#"{"type":"app_update_check_failed","message":"check unavailable"}"#);
    assert_eq!(
        updates.status().await.error.as_deref(),
        Some("check unavailable")
    );
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    f.core.runs.cancel(&run.id).unwrap();
    wait_stopped(&f.core, &run.id).await;

    // A disconnected shell must retain its existing refusal-and-release behavior.
    drop(lines);
    updates
        .on_shell_line(r#"{"type":"app_update_available","release_id":"r1","version":"99.0.0"}"#);
    assert!(matches!(
        updates.apply_app("t").await,
        Err(CoreError::UpdateFailed(_))
    ));
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    f.core.runs.cancel(&run.id).unwrap();
    wait_stopped(&f.core, &run.id).await;
}

#[tokio::test]
async fn install_is_refused_during_a_run_then_holds_admission_until_failure() {
    let f = fixture("exit 0").await;
    let mut lines = f.core.updates.attach_shell();
    let updates = &f.core.updates;
    updates
        .on_shell_line(r#"{"type":"app_update_available","release_id":"r1","version":"99.0.0"}"#);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    wait_running(&f.core, &run.id).await;
    assert!(matches!(
        updates.apply_app("t").await,
        Err(CoreError::RunsActive)
    ));
    assert!(lines.try_recv().is_err(), "the shell heard nothing");
    f.core.runs.cancel(&run.id).unwrap();
    wait_stopped(&f.core, &run.id).await;

    updates.apply_app("t").await.unwrap();
    assert_eq!(lines.recv().await.unwrap()["type"], "download_app_update");
    assert!(matches!(
        f.core.runs.admit(&f.thread, "go", "t"),
        Err(CoreError::Updating)
    ));
    updates.on_shell_line(
        r#"{"type":"app_update_failed","release_id":"r1","operation":1,"message":"disk full"}"#,
    );
    assert_eq!(
        updates.status().await.app.update_error.as_deref(),
        Some("disk full")
    );
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    f.core.runs.cancel(&run.id).unwrap();
    wait_stopped(&f.core, &run.id).await;
}

#[tokio::test]
async fn an_automatic_install_waits_for_the_mode_an_idle_person_and_no_runs() {
    let f = fixture("exit 0").await;
    let updates = &f.core.updates;
    let mut lines = updates.attach_shell();
    updates
        .on_shell_line(r#"{"type":"app_update_available","release_id":"r1","version":"99.0.0"}"#);
    let idle = Duration::from_millis(40);

    assert!(!updates.auto_install_after("notify", Duration::ZERO).await);
    updates.note_activity();
    assert!(
        !updates.auto_install_after("automatic", idle).await,
        "just active"
    );

    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    tokio::time::sleep(idle * 2).await;
    assert!(
        !updates.auto_install_after("automatic", idle).await,
        "a run is active"
    );
    f.core.runs.cancel(&run.id).unwrap();
    wait_stopped(&f.core, &run.id).await;
    while lines.try_recv().is_ok() {}

    tokio::time::sleep(idle * 2).await;
    assert!(updates.auto_install_after("automatic", idle).await);
    assert_eq!(lines.recv().await.unwrap()["type"], "download_app_update");
}

#[tokio::test]
async fn install_needs_a_newer_version() {
    let f = fixture("exit 0").await;
    let _lines = f.core.updates.attach_shell();
    assert!(matches!(
        f.core.updates.apply_app("t").await,
        Err(CoreError::UpdateUnavailable(_))
    ));
    assert!(f.core.runs.admit(&f.thread, "go", "t").is_ok());
}

fn disable_background_checks(f: &Fixture) {
    let settings = ServerSettings {
        background_update_checks: Some(false),
        ..f.core.store.settings().unwrap()
    };
    f.core.store.save_settings(&settings, "t").unwrap();
}

#[tokio::test]
async fn the_setting_turns_background_checks_off() {
    let f = fixture("exit 0").await;
    disable_background_checks(&f);
    upstream_commit(&f.upstream);
    let stop = CancellationToken::new();
    let (updates, token) = (f.core.updates.clone(), stop.clone());
    let checks = tokio::spawn(async move { updates.run_checks(token).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    stop.cancel();
    checks.await.unwrap();
    let status = f.core.updates.status().await;
    assert_eq!((status.library.behind, status.checked_at), (0, None));
}

/// Turns one setting on or off the way the Settings screen does.
fn set(f: &Fixture, key: &str, on: bool) {
    let values = std::collections::BTreeMap::from([(key.to_owned(), serde_json::json!(on))]);
    f.core.set_preferences(None, &values).unwrap();
}

/// Runs the scheduled check once and returns how many times the engine CLI was read.
async fn scheduled_engine_reads(f: &Fixture) -> u64 {
    // A first status fills the kept list; only a refresh reads the CLI after that.
    f.core.engines.statuses(false).await.unwrap();
    let before = f.fake.probes.load(std::sync::atomic::Ordering::Relaxed);
    let mut watch = f.core.updates.watch();
    let stop = CancellationToken::new();
    let (updates, token) = (f.core.updates.clone(), stop.clone());
    let checks = tokio::spawn(async move { updates.run_checks(token).await });
    tokio::time::timeout(Duration::from_secs(10), async {
        while f.core.updates.status().await.checked_at.is_none() {
            assert!(watch.changed().await, "update watch closed early");
        }
    })
    .await
    .expect("scheduled check should finish");
    stop.cancel();
    checks.await.unwrap();
    f.fake.probes.load(std::sync::atomic::Ordering::Relaxed) - before
}

#[tokio::test]
async fn provider_checks_off_skips_engine_versions_but_still_checks_the_library_and_app() {
    let f = fixture_with("exit 0", true).await;
    set(&f, "enable_provider_update_checks", false);
    upstream_commit(&f.upstream);
    assert_eq!(scheduled_engine_reads(&f).await, 0);
    assert_eq!(f.core.updates.status().await.library.behind, 1);
}

#[tokio::test]
async fn background_checks_off_still_reads_engine_versions_when_provider_checks_are_on() {
    let f = fixture_with("exit 0", true).await;
    disable_background_checks(&f);
    upstream_commit(&f.upstream);
    assert!(scheduled_engine_reads(&f).await > 0);
    assert_eq!(f.core.updates.status().await.library.behind, 0);
}

#[tokio::test]
async fn a_manual_check_reads_engine_versions_with_provider_checks_off() {
    let f = fixture("exit 0").await;
    set(&f, "enable_provider_update_checks", false);
    let before = f.fake.probes.load(std::sync::atomic::Ordering::Relaxed);
    f.core.updates.check().await;
    assert!(f.fake.probes.load(std::sync::atomic::Ordering::Relaxed) > before);
}

#[tokio::test]
async fn offline_sends_the_desktop_shell_no_automatic_check() {
    // The fixture is offline (`lookup_latest` is false), as with ORBYN_OFFLINE.
    let f = fixture("exit 0").await;
    let mut lines = f.core.updates.attach_shell();
    let stop = CancellationToken::new();
    let (updates, token) = (f.core.updates.clone(), stop.clone());
    let checks = tokio::spawn(async move { updates.run_checks(token).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    stop.cancel();
    checks.await.unwrap();
    assert!(
        lines.try_recv().is_err(),
        "no app update check reaches the shell while offline"
    );
    assert!(f.core.updates.status().await.checked_at.is_none());
}

#[tokio::test]
async fn the_polled_status_is_kept_until_something_changes_and_then_announced() {
    let f = fixture("exit 0").await;
    // `Core` already wires the status to the shell's event stream, which windows follow.
    let mut windows = f.core.shell.watch();

    let first = f.core.updates.cached_status(false).await;
    lock(&f.core.updates.known).app_latest = Some("99.0.0".into());
    // Kept: 200 polls answer from memory without reading Git or the engines again.
    let started = Instant::now();
    for _ in 0..200 {
        let kept = f.core.updates.cached_status(false).await;
        assert_eq!(kept.app.latest, first.app.latest);
    }
    assert!(started.elapsed() < Duration::from_millis(500));
    // A forced read looks again.
    let forced = f.core.updates.cached_status(true).await;
    assert_eq!(forced.app.latest.as_deref(), Some("99.0.0"));
    // Anything that changes the picture drops what was kept and says so.
    lock(&f.core.updates.known).app_latest = Some("100.0.0".into());
    f.core.updates.changed();
    assert_eq!(
        windows.events.try_recv().unwrap(),
        orbyn_contracts::ShellEvent::DataChanged {
            what: "updates".into()
        }
    );
    let after = f.core.updates.cached_status(false).await;
    assert_eq!(after.app.latest.as_deref(), Some("100.0.0"));
}

#[tokio::test]
async fn an_engine_update_shows_in_the_polled_status_without_waiting_for_the_fresh_time() {
    let f = fixture("exit 0").await;
    let before = f.core.updates.cached_status(false).await;
    let current = |status: &orbyn_contracts::UpdateStatus| {
        status
            .engines
            .iter()
            .find(|engine| engine.id == "fake")
            .unwrap()
            .current
            .clone()
    };
    f.core.engines.update("fake", "t").await.unwrap();
    // The first status is younger than its fresh time, yet the update is already in it.
    let after = f.core.updates.cached_status(false).await;
    assert_ne!(current(&before), current(&after));
}

#[tokio::test]
async fn a_library_change_or_a_run_is_a_new_status_key_and_wakes_the_stream() {
    let f = fixture("exit 0").await;
    let key = || f.core.updates.status_key(f.core.updates.runs_active());
    let first = key();
    let mut watch = f.core.updates.watch();

    // A change to the library itself (here a fetch) is a new key.
    f.core.workspace.update(false).await.unwrap();
    let library = key();
    assert_ne!(first, library);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), watch.changed())
            .await
            .unwrap()
    );

    // So is a run starting, which also blocks what cannot apply while one runs.
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert!(f.core.updates.runs_active());
    let running = key();
    assert_ne!(library, running);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), watch.changed())
            .await
            .unwrap()
    );
    // The polled status reflects it at once, with no fresh time passing.
    let status = f.core.updates.cached_status(false).await;
    assert!(!status.library.can_apply);

    // And it ends: another change, another key.
    wait_running(&f.core, &run.id).await;
    f.core.runs.cancel(&run.id).unwrap();
    wait_stopped(&f.core, &run.id).await;
    assert_ne!(running, key());
    assert!(
        tokio::time::timeout(Duration::from_secs(2), watch.changed())
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn update_track_in_settings_reflects_in_app_status_after_invalidation() {
    let f = fixture("exit 0").await;
    assert_eq!(f.core.updates.cached_status(false).await.app.track, None);
    let mut settings = f.core.store.settings().unwrap();
    settings.update_track = Some(orbyn_contracts::UpdateTrack::Nightly);
    f.core.store.save_settings(&settings, "t").unwrap();
    f.core.updates.invalidate_status();
    let status = f.core.updates.cached_status(false).await;
    assert_eq!(
        status.app.track,
        Some(orbyn_contracts::UpdateTrack::Nightly)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn update_center_unblocks_behind_library_after_missing_skill_links_self_heal() {
    let f = fixture("exit 0").await;
    upstream_commit(&f.upstream);
    let root = f.core.workspace.root().unwrap();
    for host in [".agents", ".claude"] {
        std::fs::remove_file(root.join(host).join("skills/how")).unwrap();
    }
    assert!(!crate::project::workspace::native_skills_available(&root));

    let status = f.core.updates.check().await;
    assert_eq!(status.library.behind, 1);
    assert!(!status.library.dirty);
    assert!(status.library.can_apply);
    assert!(
        status.library.blocked_reason.is_none(),
        "{:?}",
        status.library.blocked_reason
    );
    assert!(crate::project::workspace::native_skills_available(&root));
}
