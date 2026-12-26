use super::DAY;
use super::cleanup::{REPORT_SETTING, tree_size};
use super::repair::otlp_endpoint;
use super::sync::map_refspec;
use crate::error::CoreError;
use crate::testing::TempDir;
use crate::util::unix_now;
use crate::{Core, CoreConfig};
use serde_json::{Value, json};

#[test]
fn a_fetch_refspec_maps_a_remote_branch_to_its_tracking_ref() {
    assert_eq!(
        map_refspec("+refs/heads/*:refs/remotes/company/*", "refs/heads/main").as_deref(),
        Some("refs/remotes/company/main")
    );
    assert_eq!(
        map_refspec("refs/heads/main:refs/remotes/o/trunk", "refs/heads/main").as_deref(),
        Some("refs/remotes/o/trunk")
    );
    assert_eq!(
        map_refspec("+refs/tags/*:refs/tags/*", "refs/heads/main"),
        None
    );
}

#[test]
fn codeql_10_otlp_endpoint_keeps_local_and_lan_collectors_supported() {
    for endpoint in [
        "http://localhost:4318/v1/traces",
        "http://127.0.0.1:4318/v1/traces",
        "http://[::1]:4318/v1/traces",
        "http://192.168.1.10:4318/v1/traces",
        "https://collector.lan/v1/traces?signal=test",
    ] {
        assert!(otlp_endpoint(endpoint).is_some(), "{endpoint}");
    }
    for endpoint in [
        "http:collector.lan",
        "http://",
        "file:///collector",
        "http://collector.lan/\n",
    ] {
        assert!(otlp_endpoint(endpoint).is_none(), "{endpoint:?}");
    }
}

#[tokio::test]
async fn a_kind_filter_limits_the_pass_and_refuses_unknown_names() {
    let dir = TempDir::new();
    let core = Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();
    let logs = dir.path().join("data/logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join("a.log"), "1").unwrap();
    core.set_preferences(
        None,
        &std::collections::BTreeMap::from([(
            "storage_cleanup".to_owned(),
            json!({ "logs_after_days": 0 }),
        )]),
    )
    .unwrap();
    let only = |kind: &str| Some(vec![kind.to_owned()]);

    let report = core
        .storage_cleanup(false, only("worktree").as_deref())
        .await
        .unwrap();
    assert!(report.entries.is_empty());
    assert!(logs.join("a.log").exists(), "a log is not a worktree");

    for bad in [Some(vec!["thread".to_owned()]), Some(vec![])] {
        assert!(matches!(
            core.storage_cleanup(false, bad.as_deref()).await,
            Err(CoreError::Invalid(_))
        ));
    }

    core.storage_cleanup(false, only("log").as_deref())
        .await
        .unwrap();
    assert!(!logs.join("a.log").exists());
}

#[test]
fn a_tree_is_measured_by_its_files_in_every_folder() {
    let dir = TempDir::new();
    std::fs::write(dir.path().join("a"), "12345").unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("sub/b"), "123").unwrap();
    assert_eq!(tree_size(dir.path()), (8, false));
}

#[tokio::test]
async fn the_preview_counts_and_sizes_what_a_run_would_remove_and_removes_nothing() {
    let dir = TempDir::new();
    let core = Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap();
    let logs = dir.path().join("data/logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join("a.log"), "1234").unwrap();
    std::fs::write(logs.join("b.log"), "123456").unwrap();
    core.set_preferences(
        None,
        &std::collections::BTreeMap::from([(
            "storage_cleanup".to_owned(),
            json!({ "logs_after_days": 0 }),
        )]),
    )
    .unwrap();

    let preview = core.storage_preview(None).await.unwrap();

    assert_eq!(preview.bytes, 10);
    assert!(
        preview
            .entries
            .iter()
            .any(|entry| entry.path.ends_with("b.log") && entry.bytes == Some(6))
    );
    assert_eq!(preview.groups[0].kind, "log");
    assert!(!preview.partial);
    assert!(logs.join("a.log").exists() && logs.join("b.log").exists());
    assert!(
        core.cleanup_report().unwrap().is_none(),
        "no report is kept"
    );
}

fn cleanup_core(dir: &TempDir) -> Core {
    Core::open(CoreConfig::new(
        dir.path().join("data"),
        "http://127.0.0.1:1".into(),
    ))
    .unwrap()
}

fn set_cleanup_rules(core: &Core, rules: Value) {
    core.set_preferences(
        None,
        &std::collections::BTreeMap::from([("storage_cleanup".to_owned(), rules)]),
    )
    .unwrap();
}

fn log_file(core: &Core, name: &str) -> std::path::PathBuf {
    let logs = core.config.data_dir.join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    let file = logs.join(name);
    std::fs::write(&file, "old").unwrap();
    file
}

#[tokio::test]
async fn automatic_cleanup_does_nothing_until_its_cadence_is_chosen() {
    let dir = TempDir::new();
    let core = cleanup_core(&dir);
    set_cleanup_rules(&core, json!({ "logs_after_days": 0 }));
    let file = log_file(&core, "keep.log");

    core.auto_cleanup().await;

    assert!(file.exists(), "cleanup stays off by default");
    assert!(core.cleanup_report().unwrap().is_none());
}

#[tokio::test]
async fn a_due_automatic_cleanup_runs_once_and_keeps_its_report() {
    let dir = TempDir::new();
    let core = cleanup_core(&dir);
    set_cleanup_rules(&core, json!({ "logs_after_days": 0, "auto_every_days": 1 }));
    let file = log_file(&core, "first.log");

    core.auto_cleanup().await;

    let report = core.cleanup_report().unwrap().expect("the run is recorded");
    assert!(!report.dry_run);
    assert!(
        report
            .entries
            .iter()
            .any(|entry| entry.path.ends_with("first.log") && entry.removed)
    );
    assert!(!file.exists());
    // The fresh report makes the next pass wait for the next day.
    let later = log_file(&core, "later.log");
    core.auto_cleanup().await;
    assert!(later.exists(), "a run that just happened is not due again");
}

#[tokio::test]
async fn a_recent_report_keeps_the_next_automatic_cleanup_from_running() {
    let dir = TempDir::new();
    let core = cleanup_core(&dir);
    set_cleanup_rules(&core, json!({ "logs_after_days": 0, "auto_every_days": 1 }));
    core.storage_cleanup(false, None).await.unwrap();
    let file = log_file(&core, "later.log");

    core.auto_cleanup().await;

    assert!(file.exists());
}

#[tokio::test]
async fn a_report_older_than_the_cadence_makes_cleanup_due() {
    let dir = TempDir::new();
    let core = cleanup_core(&dir);
    set_cleanup_rules(&core, json!({ "logs_after_days": 0, "auto_every_days": 1 }));
    let ran_at = crate::util::format_unix(unix_now() - 2 * DAY);
    core.store
        .set_setting(
            REPORT_SETTING,
            &json!({ "dry_run": false, "ran_at": ran_at, "entries": [] }).to_string(),
        )
        .unwrap();
    let file = log_file(&core, "due.log");

    core.auto_cleanup().await;

    assert!(!file.exists(), "a two-day-old report is due");
    assert_ne!(core.cleanup_report().unwrap().unwrap().ran_at, ran_at);
}

#[tokio::test]
async fn an_invalid_cadence_never_starts_automatic_cleanup() {
    let dir = TempDir::new();
    let core = cleanup_core(&dir);
    // A value an older or edited store could hold, past the write validation.
    core.store
        .set_setting(
            "pref:storage_cleanup",
            r#"{"logs_after_days":0,"auto_every_days":0}"#,
        )
        .unwrap();
    let file = log_file(&core, "keep.log");

    core.auto_cleanup().await;

    assert!(file.exists(), "an invalid cadence leaves every file alone");
    assert!(core.cleanup_report().unwrap().is_none());
}

#[tokio::test]
async fn a_held_pass_makes_automatic_cleanup_skip_without_error() {
    let dir = TempDir::new();
    let core = cleanup_core(&dir);
    set_cleanup_rules(&core, json!({ "logs_after_days": 0, "auto_every_days": 1 }));
    let file = log_file(&core, "held.log");
    let held = core.cleanup_policy_gate.write().await;

    core.auto_cleanup().await;

    assert!(file.exists(), "the running pass owns admission");
    assert!(core.cleanup_report().unwrap().is_none());
    drop(held);
    core.auto_cleanup().await;
    assert!(!file.exists(), "the next pass runs once the gate is free");
}

#[tokio::test]
async fn reset_app_data_wipes_app_state_preserves_repos_and_never_follows_symlinks() {
    let dir = TempDir::new();
    let core = cleanup_core(&dir);
    core.workspace.provision().await.unwrap();

    // Register an external project directory outside data_dir.
    let external_repo = dir.path().join("external-user-repo");
    std::fs::create_dir_all(&external_repo).unwrap();
    std::fs::write(external_repo.join("README.md"), "precious user code").unwrap();
    core.store
        .add_project(crate::store::NewProject {
            path: external_repo.to_str().unwrap(),
            name: "external-user-repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store
        .set_setting("pref:branch_name_prefix", r#""custom""#)
        .unwrap();

    // Add app-owned files/dirs inside data_dir that must be wiped.
    let cache_dir = core.config.data_dir.join("model-cache");
    std::fs::create_dir_all(&cache_dir).unwrap();
    std::fs::write(cache_dir.join("cached.json"), "{}").unwrap();
    let log_path = log_file(&core, "old.log");

    // Add a nested user repo inside data_dir/workspace/repo/my-user-repo.
    let nested_repo = core.config.data_dir.join("workspace/repo/my-user-repo");
    std::fs::create_dir_all(&nested_repo).unwrap();
    std::fs::write(nested_repo.join("keep.txt"), "nested user work").unwrap();

    // Add a symlink inside data_dir pointing to an external user folder.
    let external_target = dir.path().join("external-symlink-target");
    std::fs::create_dir_all(&external_target).unwrap();
    std::fs::write(external_target.join("precious.txt"), "do not delete").unwrap();
    let link_in_data = core.config.data_dir.join("external-link");
    #[cfg(unix)]
    let symlink_created = std::os::unix::fs::symlink(&external_target, &link_in_data).is_ok();
    #[cfg(windows)]
    let symlink_created =
        std::os::windows::fs::symlink_dir(&external_target, &link_in_data).is_ok();

    let result = core.reset_app_data().await.unwrap();
    assert!(result.reset);
    assert!(result.preserved_repos);

    // Database was reset in-place and is immediately usable.
    assert!(core.store.list_projects().unwrap().is_empty());
    assert!(
        core.store
            .setting("pref:branch_name_prefix")
            .unwrap()
            .is_none()
    );

    // App caches and logs were wiped.
    assert!(!cache_dir.exists());
    assert!(!log_path.exists());

    // External project directory is untouched.
    assert_eq!(
        std::fs::read_to_string(external_repo.join("README.md")).unwrap(),
        "precious user code"
    );

    // Nested workspace/repo user checkout is preserved in the fresh workspace.
    assert_eq!(
        std::fs::read_to_string(nested_repo.join("keep.txt")).unwrap(),
        "nested user work"
    );
    // Workspace itself is valid and has no `.workspace-broken-*` leftovers.
    assert!(core.workspace.root().is_ok());
    for entry in std::fs::read_dir(&core.config.data_dir).unwrap().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        assert!(
            !name.starts_with(".workspace-broken-"),
            "unexpected broken workspace leftover: {name}"
        );
        assert!(
            !name.starts_with(".reset-keep-repo-"),
            "unexpected reset temp leftover: {name}"
        );
    }

    // Symlink was unlinked without touching its external target.
    if symlink_created {
        assert!(std::fs::symlink_metadata(&link_in_data).is_err());
        assert_eq!(
            std::fs::read_to_string(external_target.join("precious.txt")).unwrap(),
            "do not delete"
        );
    }

    core.shutdown().await;
}

struct EndlessSilenceSource {
    stopped: bool,
    stop_tx: std::sync::mpsc::Sender<()>,
    stop_rx: std::sync::mpsc::Receiver<()>,
    stopped_flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    stopped_notify: std::sync::Arc<tokio::sync::Notify>,
}

impl EndlessSilenceSource {
    fn new() -> (
        Self,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        std::sync::Arc<tokio::sync::Notify>,
    ) {
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let stopped_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped_notify = std::sync::Arc::new(tokio::sync::Notify::new());
        (
            Self {
                stopped: false,
                stop_tx,
                stop_rx,
                stopped_flag: std::sync::Arc::clone(&stopped_flag),
                stopped_notify: std::sync::Arc::clone(&stopped_notify),
            },
            stopped_flag,
            stopped_notify,
        )
    }
}

impl orbyn_voice::audio::AudioSource for EndlessSilenceSource {
    fn sample_rate_hz(&self) -> u32 {
        orbyn_voice::TARGET_SAMPLE_RATE_HZ
    }

    fn read_chunk(
        &mut self,
        max_samples: usize,
    ) -> orbyn_voice::VoiceResult<Option<orbyn_voice::AudioFrame>> {
        if self.stopped {
            return Ok(None);
        }
        match self
            .stop_rx
            .recv_timeout(std::time::Duration::from_millis(5))
        {
            Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        Ok(Some(orbyn_voice::AudioFrame {
            samples: vec![0.0; max_samples.min(160)],
            sample_rate_hz: orbyn_voice::TARGET_SAMPLE_RATE_HZ,
            timestamp_ms: 0,
        }))
    }

    fn stop(&mut self) {
        self.stopped = true;
        let _ = self.stop_tx.send(());
        self.stopped_flag
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.stopped_notify.notify_waiters();
    }
}

#[tokio::test]
async fn reset_app_data_stops_live_voice_capture_and_resets_computer_overlay_mode() {
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use crate::plugins::voice::VoiceStartRequest;
    use orbyn_contracts::{ComputerMode, ComputerUseConfig, VoiceConfig};
    use orbyn_voice::asr::FakeAsrBackend;
    use orbyn_voice::vad::EnergyVad;

    let dir = TempDir::new();
    let core = std::sync::Arc::new(cleanup_core(&dir));
    core.workspace.provision().await.unwrap();

    let (lines, mut sent) = tokio::sync::mpsc::unbounded_channel();
    core.shell.attach(lines);

    core.set_computer_use_config(ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::Controlled,
        ..ComputerUseConfig::default()
    })
    .unwrap();
    let initial_mode = sent.try_recv().expect("initial overlay mode message");
    assert_eq!(initial_mode["type"], "computer_overlay_set_mode");
    assert_eq!(initial_mode["mode"], "controlled");

    let voice_cfg = core
        .set_voice_config(VoiceConfig {
            enabled: true,
            ..VoiceConfig::default()
        })
        .unwrap();
    let (source, audio_stopped, audio_stopped_notify) = EndlessSilenceSource::new();
    let started = core
        .voice
        .start_with_runtime(
            &voice_cfg,
            VoiceStartRequest::default(),
            Box::new(source),
            Box::new(FakeAsrBackend::with_transcript("ignored")),
            Box::new(EnergyVad::new(0.05, 320)),
            None,
        )
        .expect("live voice capture should start");
    assert!(started.listening);
    assert!(core.voice_status().unwrap().listening);

    let (backend, _) =
        orbyn_voice::FakeLiveTalkerBackend::new(orbyn_voice::LiveTalkerProvider::LocalHybrid);
    core.start_live_talker_with_backend(Default::default(), Box::new(backend))
        .await
        .unwrap();
    assert!(core.voice.is_live_active());
    let result = core.reset_app_data().await.unwrap();
    assert!(result.reset);
    assert!(!core.voice.is_live_active());

    assert!(
        !core.voice_status().unwrap().listening,
        "reset_app_data must stop active voice capture"
    );
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let notified = audio_stopped_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if audio_stopped.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    })
    .await
    .expect("AudioSource::stop must be invoked when reset_app_data stops capture");
    assert!(!core.voice_config().unwrap().enabled);
    assert_eq!(core.computer_use_config().unwrap().mode, ComputerMode::Off);

    let mut guide_only_idx = None;
    let mut clear_idx = None;
    let mut idx = 0usize;
    while let Ok(msg) = sent.try_recv() {
        if guide_only_idx.is_none()
            && msg["type"] == "computer_overlay_set_mode"
            && msg["mode"] == "guide_only"
        {
            guide_only_idx = Some(idx);
        }
        if clear_idx.is_none()
            && msg["type"] == "computer_overlay_dispatch"
            && msg["command"]["kind"] == "clear"
        {
            clear_idx = Some(idx);
        }
        idx += 1;
    }
    let guide_only_idx =
        guide_only_idx.expect("reset_app_data must reset shell overlay mode to Off (guide_only)");
    let clear_idx = clear_idx.expect("reset_app_data must clear Computer Use overlay annotations");
    assert!(
        guide_only_idx < clear_idx,
        "overlay mode reset (guide_only) must precede overlay clear dispatch"
    );

    core.shutdown().await;
}
