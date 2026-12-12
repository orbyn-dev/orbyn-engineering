#[test]
fn update_all_takes_only_an_owned_newer_engine_that_is_not_an_instance() {
    let base = serde_json::json!({
        "id": "codex", "name": "Codex", "tier": "native",
        "capabilities": {"streaming": true, "approvals": true, "resume": true, "mcp": true,
            "sandbox": true, "managed": true, "skill_delivery": [], "goal_control": false,
            "decline_feedback": false, "permission_modes": []},
        "installed": true, "path": "/bin/codex", "version": "0.166.0", "auth": "unknown",
        "installer": "npm", "latest": "0.167.0", "support": "unknown",
        "update_command": "npm install -g @openai/codex@latest", "manual_hint": null,
        "sign_in_command": null, "updating": false, "problem": null
    });
    let status = |change: serde_json::Value| -> EngineStatus {
        let mut value = base.clone();
        value
            .as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    };
    assert!(wants_update(&status(serde_json::json!({}))));
    assert!(!wants_update(&status(
        serde_json::json!({"latest": "0.166.0"})
    )));
    assert!(!wants_update(&status(serde_json::json!({"latest": null}))));
    assert!(!wants_update(&status(
        serde_json::json!({"update_command": null})
    )));
    assert!(!wants_update(&status(
        serde_json::json!({"instance_of": "codex"})
    )));
}

use super::*;
use crate::store::{Admission, NewProject, NewThread};
use crate::testing::TempDir;
use orbyn_contracts::VersionSupport;

fn manager(dir: &TempDir) -> EngineManager {
    EngineManager::new(
        Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        EngineConfig::default(),
    )
}

#[tokio::test]
async fn opencode_status_reads_its_version_without_claiming_unsigned_support() {
    let dir = TempDir::new();
    let script = dir
        .path()
        .join(if cfg!(windows) { "fake.cmd" } else { "fake" });
    #[cfg(windows)]
    {
        let node = crate::host::process::resolve("node").expect("Node.js for the fake npm shim");
        std::fs::copy(node.program, dir.path().join("node.exe")).unwrap();
        std::fs::create_dir_all(dir.path().join("node_modules/fake")).unwrap();
        std::fs::write(
            &script,
            "@echo off\r\n\"%~dp0\\node.exe\" \"%~dp0\\node_modules\\fake\\cli.js\" %*\r\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("node_modules/fake/cli.js"),
            "if (process.argv[2] !== '--version') process.exit(1); console.log('1.15.0')",
        )
        .unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(
            &script,
            "#!/bin/sh\n[ \"$1\" = --version ] || exit 1\necho 1.15.0\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut engines = manager(&dir);
    let driver = engines
        .custom_driver_for(
            CustomEngine {
                id: "opencode".into(),
                name: "OpenCode".into(),
                tier: EngineTier::Acp,
                target: script.to_string_lossy().into_owned(),
                args: vec!["acp".into()],
            },
            "opencode",
        )
        .unwrap();
    let status = engines.status_of(driver.as_ref(), true).await;
    assert_eq!(status.version.as_deref(), Some("1.15.0"));
    assert_eq!(status.support, VersionSupport::Unknown);
    assert!(status.compatibility.is_none());
    // The test-only manifest stands in for a future owner-signed OpenCode entry.
    engines.manifest = serde_json::from_value(
        serde_json::json!({"engines": {"opencode": {"minimum": "2.0.0", "tested": ["2.0.0"]}}}),
    )
    .unwrap();
    let status = engines.status_of(driver.as_ref(), true).await;
    assert_eq!(status.support, VersionSupport::BelowMinimum);
    assert!(status.compatibility.is_some());
    let instance = serde_json::json!([{ "id": "my-open", "driver": "opencode", "program": script.to_string_lossy(), "args": [] }]);
    engines
        .store
        .change_settings(|_| {
            Ok((
                (),
                vec![crate::store::scoped_settings::SettingWrite::Global {
                    key: "pref:provider_instances".into(),
                    value: Some(instance.to_string()),
                }],
            ))
        })
        .unwrap();
    let named = engines.status("my-open").await.unwrap();
    assert_eq!(named.instance_of.as_deref(), Some("opencode"));
    assert_eq!(named.version.as_deref(), Some("1.15.0"));
    assert_eq!(named.support, VersionSupport::BelowMinimum);
    let other = engines
        .custom_driver_for(
            CustomEngine {
                id: "kimi".into(),
                name: "Kimi".into(),
                tier: EngineTier::Acp,
                target: script.to_string_lossy().into_owned(),
                args: vec![],
            },
            "kimi",
        )
        .unwrap();
    assert_eq!(engines.status_of(other.as_ref(), true).await.version, None);
    #[cfg(windows)]
    std::fs::write(
        dir.path().join("node_modules/fake/cli.js"),
        "console.log('unavailable')",
    )
    .unwrap();
    #[cfg(unix)]
    std::fs::write(&script, "#!/bin/sh\necho unavailable\n").unwrap();
    let unknown = engines.status_of(driver.as_ref(), true).await;
    assert_eq!(unknown.version, None);
    assert_eq!(unknown.support, VersionSupport::Unknown);
    assert!(unknown.compatibility.is_none());
}

#[tokio::test]
async fn native_operations_exclude_command_changes_and_same_instance_admission() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    let operation = engines.begin_native_operation("work").unwrap();
    assert!(matches!(
        engines.begin_native_operation("work"),
        Err(CoreError::EngineBusy(_))
    ));
    let mut changed = false;
    assert!(matches!(
        engines.change_provider_configuration(|| {
            changed = true;
            Ok(())
        }),
        Err(CoreError::EngineBusy(_))
    ));
    assert!(!changed);
    assert!(matches!(
        engines.admit_with("work", || Ok(())),
        Err(CoreError::EngineBusy(_))
    ));
    assert!(engines.admit_with("other", || Ok(())).is_ok());
    assert!(matches!(
        engines.begin_update("claude"),
        Err(CoreError::EngineBusy(_))
    ));
    drop(operation);
    engines
        .change_provider_configuration(|| {
            changed = true;
            Ok(())
        })
        .unwrap();
    assert!(changed);
    assert!(engines.admit_with("work", || Ok(())).is_ok());
    let update = engines.begin_update("claude").unwrap();
    assert!(matches!(
        engines.begin_native_operation("work"),
        Err(CoreError::EngineBusy(_))
    ));
    drop(update);
    assert!(engines.begin_native_operation("work").is_ok());
}

#[tokio::test]
async fn an_instance_run_blocks_updates_of_the_shared_engine() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    let project = engines
        .store
        .add_project(NewProject {
            path: "/project",
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    engines.store.trust_project(&project.id, "test").unwrap();
    let thread = engines
        .store
        .create_thread(NewThread {
            project_id: project.id,
            title: "test".into(),
            engine: "claude-beta".into(),
            model: None,
            cwd: "/project".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = engines
        .admit_with("claude-beta", || {
            engines.store.admit_run(Admission {
                thread_id: &thread.id,
                prompt: "test",
                actor: "test",
            })
        })
        .unwrap();
    assert!(matches!(
        engines.begin_update("claude"),
        Err(CoreError::EngineBusy(_))
    ));
    engines
        .store
        .finish_run(&run.id, orbyn_contracts::RunState::Completed, None)
        .unwrap();
    assert!(engines.begin_update("claude").is_ok());
}

#[tokio::test]
async fn an_engine_update_blocks_admission_through_an_instance() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    let marker = engines.begin_update("claude").unwrap();
    assert!(matches!(
        engines.admit_with("claude-beta", || Ok(())),
        Err(CoreError::EngineBusy(_))
    ));
    drop(marker);
    assert!(engines.admit_with("claude-beta", || Ok(())).is_ok());
}

struct KeyedDriver {
    key: Option<String>,
    failing: bool,
    empty: bool,
}

#[async_trait::async_trait]
impl EngineDriver for KeyedDriver {
    fn descriptor(&self) -> crate::agents::driver::EngineDescriptor {
        crate::agents::driver::EngineDescriptor {
            id: "keyed".into(),
            name: "Keyed".into(),
            tier: orbyn_contracts::EngineTier::Terminal,
            capabilities: orbyn_contracts::EngineCapabilities {
                streaming: false,
                approvals: false,
                resume: false,
                mcp: false,
                sandbox: false,
                managed: true,
                skill_delivery: Vec::new(),
                goal_control: false,
                decline_feedback: false,
                permission_modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
            },
        }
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

    async fn models(&self) -> Result<Option<ModelCatalog>> {
        if self.failing {
            return Err(CoreError::EngineUnavailable("the engine is gone".into()));
        }
        if self.empty {
            return Ok(Some(ModelCatalog::engine(Vec::new())));
        }
        Ok(Some(ModelCatalog::engine(vec![
            orbyn_contracts::ModelInfo {
                id: "keyed-model".into(),
                label: "Keyed Model".into(),
                description: None,
                is_default: true,
                custom: false,
                options: Vec::new(),
                input_modalities: Vec::new(),
                upgrade: None,
            },
        ])))
    }

    async fn catalog_key(&self) -> Option<String> {
        self.key.clone()
    }
}

fn keyed_manager(dir: &TempDir, key: Option<&str>, failing: bool, empty: bool) -> EngineManager {
    let config = EngineConfig {
        cache_dir: Some(dir.path().join("model-cache")),
        ..EngineConfig::default()
    };
    let engines = EngineManager::new(
        Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        config,
    );
    engines.register(Arc::new(KeyedDriver {
        key: key.map(str::to_owned),
        failing,
        empty,
    }));
    engines
}

/// A restart has no memory, so the disk copy answers only for its own key.
#[tokio::test]
async fn a_stored_catalog_is_served_only_under_its_own_key() {
    let dir = TempDir::new();
    let good = keyed_manager(&dir, Some("one"), false, false)
        .read_models("keyed", true)
        .await
        .unwrap();
    assert!(good.error.is_none());

    let changed = keyed_manager(&dir, Some("two"), true, false)
        .read_models("keyed", true)
        .await
        .unwrap();
    assert!(changed.models.is_empty(), "{changed:?}");
    assert!(changed.error.is_some());

    let remembered = keyed_manager(&dir, Some("one"), true, false)
        .read_models("keyed", true)
        .await
        .unwrap();
    assert_eq!(remembered.models, good.models);
    assert_eq!(remembered.checked_at, good.checked_at);
    assert!(remembered.error.unwrap().contains("engine is gone"));
}

/// A failing first read leaves nothing behind for the next start to trust.
#[tokio::test]
async fn a_failure_is_not_saved() {
    let dir = TempDir::new();
    let failed = keyed_manager(&dir, None, true, false)
        .read_models("keyed", true)
        .await
        .unwrap();
    assert!(failed.models.is_empty());
    assert!(!dir.path().join("model-cache/catalog.json").exists());
}

/// A good answer with no models means the engine has none, so a remembered
/// list must not stand in for it and look freshly reported.
#[tokio::test]
async fn an_empty_answer_is_not_replaced_by_the_stored_catalog() {
    let dir = TempDir::new();
    let good = keyed_manager(&dir, Some("one"), false, false)
        .read_models("keyed", true)
        .await
        .unwrap();
    assert!(!good.models.is_empty());

    let empty = keyed_manager(&dir, Some("one"), false, true)
        .read_models("keyed", true)
        .await
        .unwrap();
    assert!(empty.models.is_empty(), "{empty:?}");
    assert!(empty.error.is_none(), "{empty:?}");

    let stored = std::fs::read_to_string(dir.path().join("model-cache/catalog.json")).unwrap();
    assert!(stored.contains("keyed-model"));
}

/// Only the signed manifest raises a warning, and only its own installer may
/// install the version it recommends.
#[test]
fn compatibility_comes_from_the_signed_manifest_alone() {
    let manifest = TestedManifest::embedded();
    let plan = UpdatePlan {
        installer: InstallerKind::Npm,
        program: "npm".into(),
        args: ["install", "-g", "@openai/codex@latest"]
            .iter()
            .map(|arg| (*arg).to_string())
            .collect(),
        lock_key: "npm".into(),
    };
    let below = compatibility(&manifest, "codex", "0.160.0", Some(&plan)).unwrap();
    assert_eq!(
        below.status,
        orbyn_contracts::CompatibilityStatus::Unsupported
    );
    assert_eq!(below.recommended_version.as_deref(), Some("0.166.0"));
    assert_eq!(
        below.recommended_command.as_deref(),
        Some("npm install -g @openai/codex@0.166.0")
    );
    assert_eq!(
        below.message,
        "This engine version is outside the supported range for this Orbyn release. Use 0.166.0."
    );
    // Without an installer that can pin the version, the card keeps its manual route.
    let manual = compatibility(&manifest, "codex", "0.160.0", None).unwrap();
    assert_eq!(manual.recommended_command, None);
    assert_eq!(manual.message, below.message);
    // Supported, untested and unknown versions raise nothing at all.
    assert!(compatibility(&manifest, "codex", "0.166.0", Some(&plan)).is_none());
    assert!(compatibility(&manifest, "claude", "2.1.318", Some(&plan)).is_none());
    assert!(compatibility(&manifest, "other", "1.0.0", Some(&plan)).is_none());
}

/// An installer that prints, waits to be told to go on, then writes the new
/// version. Arguments: the version file, the go-on file.
const INSTALLER: &str = r#"
const fs = require('fs');
const [version, go] = process.argv.slice(1);
process.stdout.write('fetching\n');
process.stderr.write('\x1b[32mhalf\x1b[0m\rlinked\n');
const wait = setInterval(() => {
  if (!fs.existsSync(go)) return;
  clearInterval(wait);
  fs.writeFileSync(version, '2.0.0');
  process.stdout.write('added 1 package');
}, 20);
"#;

struct PlannedDriver {
    version: PathBuf,
    go: PathBuf,
    /// A different installer script, with the same two arguments.
    script: Option<&'static str>,
}

#[async_trait::async_trait]
impl EngineDriver for PlannedDriver {
    fn descriptor(&self) -> crate::agents::driver::EngineDescriptor {
        let mut descriptor = KeyedDriver {
            key: None,
            failing: false,
            empty: false,
        }
        .descriptor();
        descriptor.id = "planned".into();
        descriptor
    }

    async fn probe(&self) -> crate::agents::driver::EngineProbe {
        crate::agents::driver::EngineProbe {
            path: Some(self.version.clone()),
            version: std::fs::read_to_string(&self.version).ok(),
            ..Default::default()
        }
    }

    async fn update_plan(&self, _probe: &crate::agents::driver::EngineProbe) -> Option<UpdatePlan> {
        Some(UpdatePlan {
            installer: InstallerKind::Npm,
            program: "node".into(),
            args: vec![
                "-e".into(),
                self.script.unwrap_or(INSTALLER).into(),
                self.version.to_string_lossy().into_owned(),
                self.go.to_string_lossy().into_owned(),
            ],
            lock_key: "planned".into(),
        })
    }

    async fn start_run(
        &self,
        _spec: crate::agents::driver::RunSpec,
        _events: tokio::sync::mpsc::Sender<crate::agents::driver::EngineEvent>,
    ) -> Result<crate::agents::driver::RunHandle> {
        Err(CoreError::Unsupported("no run".into()))
    }
}

async fn next(
    events: &mut tokio::sync::broadcast::Receiver<EngineUpdateProgress>,
) -> EngineUpdateProgress {
    tokio::time::timeout(Duration::from_secs(20), events.recv())
        .await
        .expect("an update step in time")
        .unwrap()
}

#[tokio::test]
async fn an_update_reports_each_installer_line_while_it_runs() {
    let dir = TempDir::new();
    let engines = Arc::new(manager(&dir));
    let version = dir.path().join("version");
    let go = dir.path().join("go");
    std::fs::write(&version, "1.0.0").unwrap();
    engines.register(Arc::new(PlannedDriver {
        version: version.clone(),
        go: go.clone(),
        script: None,
    }));
    let mut events = engines.update_events();
    let update = tokio::spawn({
        let engines = engines.clone();
        async move { engines.update("planned", "test").await }
    });

    let EngineUpdateProgress::Started { engine, command } = next(&mut events).await else {
        panic!("the update did not start first");
    };
    assert_eq!(engine, "planned");
    assert!(command.starts_with("node -e"));
    let mut lines = Vec::new();
    while lines.len() < 3 {
        match next(&mut events).await {
            EngineUpdateProgress::Output { engine, line } => {
                assert_eq!(engine, "planned");
                lines.push(line);
            }
            other => panic!("expected a line, got {other:?}"),
        }
    }
    // Stdout and stderr arrive in either order; each keeps its own.
    lines.sort();
    assert_eq!(lines, ["fetching", "half", "linked"]);
    // The installer is still waiting, so the lines came while it ran.
    assert!(!update.is_finished());

    std::fs::write(&go, "").unwrap();
    assert_eq!(
        next(&mut events).await,
        EngineUpdateProgress::Output {
            engine: "planned".into(),
            line: "added 1 package".into(),
        }
    );
    assert_eq!(
        next(&mut events).await,
        EngineUpdateProgress::Finished {
            engine: "planned".into(),
            version: Some("2.0.0".into()),
            error: None,
        }
    );
    assert_eq!(
        update.await.unwrap().unwrap().version.as_deref(),
        Some("2.0.0")
    );
}

#[tokio::test]
async fn an_update_that_changes_nothing_finishes_with_its_error() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    let version = dir.path().join("version");
    std::fs::write(&version, "2.0.0").unwrap();
    engines.register(Arc::new(PlannedDriver {
        version,
        go: dir.path().join("go"),
        script: None,
    }));
    std::fs::write(dir.path().join("go"), "").unwrap();
    let mut events = engines.update_events();
    let error = engines.update("planned", "test").await.unwrap_err();
    let mut last = None;
    while let Ok(event) = events.try_recv() {
        last = Some(event);
    }
    assert_eq!(
        last,
        Some(EngineUpdateProgress::Finished {
            engine: "planned".into(),
            version: None,
            error: Some(error.to_string()),
        })
    );
}

#[tokio::test]
async fn a_dropped_update_still_finishes_for_its_listeners() {
    let dir = TempDir::new();
    let engines = Arc::new(manager(&dir));
    let version = dir.path().join("version");
    std::fs::write(&version, "1.0.0").unwrap();
    engines.register(Arc::new(PlannedDriver {
        version,
        go: dir.path().join("go"),
        script: None,
    }));
    let mut events = engines.update_events();
    let update = tokio::spawn({
        let engines = engines.clone();
        async move { engines.update("planned", "test").await }
    });
    assert!(matches!(
        next(&mut events).await,
        EngineUpdateProgress::Started { .. }
    ));
    update.abort();
    loop {
        if let EngineUpdateProgress::Finished { version, error, .. } = next(&mut events).await {
            assert_eq!(version, None);
            assert!(error.unwrap().contains("stopped"));
            break;
        }
    }
}

/// An installer that prints a secret and a failure, then stops with status 243.
const FAILING_INSTALLER: &str = r#"
process.stderr.write('npm error EACCES: permission denied\n');
process.stderr.write('using ghp_abcdefghijklmnopqrstuvwxyz0123456789 to log in\n');
process.stderr.write('npm error last line\n');
process.exit(243);
"#;

#[tokio::test]
async fn a_finished_update_is_kept_with_its_command_versions_and_lines() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    let version = dir.path().join("version");
    std::fs::write(&version, "1.0.0").unwrap();
    std::fs::write(dir.path().join("go"), "").unwrap();
    engines.register(Arc::new(PlannedDriver {
        version,
        go: dir.path().join("go"),
        script: None,
    }));
    engines.update("planned", "test").await.unwrap();
    let kept = engines.installs("planned").await.unwrap().outcomes;
    assert_eq!(kept.len(), 1);
    let outcome = &kept[0];
    assert!(outcome.ok && outcome.reason.is_none());
    assert_eq!(outcome.kind, orbyn_contracts::InstallKind::Update);
    assert_eq!(outcome.from_version.as_deref(), Some("1.0.0"));
    assert_eq!(outcome.to_version.as_deref(), Some("2.0.0"));
    assert_eq!(outcome.exit_status, Some(0));
    assert!(outcome.command.as_deref().unwrap().starts_with("node -e"));
    assert!(
        outcome.output.contains(&"fetching".to_owned()),
        "{outcome:?}"
    );
    assert!(outcome.finished_at >= outcome.started_at);
}

#[tokio::test]
async fn a_failed_update_keeps_a_plain_reason_its_status_and_no_secret() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    let version = dir.path().join("version");
    std::fs::write(&version, "1.0.0").unwrap();
    engines.register(Arc::new(PlannedDriver {
        version,
        go: dir.path().join("go"),
        script: Some(FAILING_INSTALLER),
    }));
    let error = engines.update("planned", "test").await.unwrap_err();
    let kept = engines.installs("planned").await.unwrap().outcomes;
    assert_eq!(kept.len(), 1);
    let outcome = &kept[0];
    assert!(!outcome.ok);
    assert_eq!(
        outcome.reason.as_deref(),
        Some("The installer stopped with an error (exit status 243).")
    );
    assert_eq!(outcome.exit_status, Some(243));
    assert_eq!(outcome.to_version, None);
    assert_eq!(
        outcome.output.last().map(String::as_str),
        Some("npm error last line")
    );
    let everything = format!("{outcome:?}");
    assert!(
        !everything.contains("ghp_abcdefghijklmnopqrstuvwxyz"),
        "{everything}"
    );
    // What the live channel and the audit log carry is hidden the same way.
    // The error itself reaches the error body, so it is hidden at the source.
    assert!(
        !error.to_string().contains("ghp_abcdefghijklmnop"),
        "{error}"
    );
    let audit = engines.store.list_audit(None, 50).unwrap();
    assert!(
        !format!("{audit:?}").contains("ghp_abcdefghijklmnop"),
        "{audit:?}"
    );
}

#[tokio::test]
async fn a_refused_update_is_not_an_attempt_and_is_not_kept() {
    let dir = TempDir::new();
    let engines = manager(&dir);
    assert!(engines.update("nobody", "test").await.is_err());
    assert!(
        engines
            .installs("nobody")
            .await
            .unwrap()
            .outcomes
            .is_empty()
    );
}

#[test]
fn a_progress_line_drops_colour_codes_and_control_characters() {
    assert_eq!(
        strip_escapes("\u{1b}[1;31merror\u{1b}[0m\u{7} done"),
        "error done"
    );
    assert_eq!(
        strip_escapes("\u{1b}]0;npm install\u{7}\u{1b}(Badded\u{1b}]8;;x\u{1b}\\ 1"),
        "added 1"
    );
}

/// An engine whose model list is slow to read, counts its reads and can change or fail.
struct SlowDriver {
    reads: Arc<std::sync::atomic::AtomicUsize>,
    generation: Arc<std::sync::atomic::AtomicUsize>,
    failing: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait::async_trait]
impl EngineDriver for SlowDriver {
    fn descriptor(&self) -> crate::agents::driver::EngineDescriptor {
        let mut descriptor = KeyedDriver {
            key: None,
            failing: false,
            empty: false,
        }
        .descriptor();
        descriptor.id = "slow".into();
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

    async fn models(&self) -> Result<Option<ModelCatalog>> {
        use std::sync::atomic::Ordering::SeqCst;
        self.reads.fetch_add(1, SeqCst);
        tokio::time::sleep(Duration::from_millis(150)).await;
        if self.failing.load(SeqCst) {
            return Err(CoreError::EngineUnavailable("the engine is gone".into()));
        }
        let generation = self.generation.load(SeqCst);
        Ok(Some(ModelCatalog::engine(vec![
            orbyn_contracts::ModelInfo {
                id: "slow-model".into(),
                label: format!("Slow Model {generation}"),
                description: None,
                is_default: true,
                custom: false,
                options: Vec::new(),
                input_modalities: Vec::new(),
                upgrade: None,
            },
        ])))
    }

    async fn catalog_key(&self) -> Option<String> {
        Some(format!(
            "g{}",
            self.generation.load(std::sync::atomic::Ordering::SeqCst)
        ))
    }
}

struct Slow {
    engines: Arc<EngineManager>,
    reads: Arc<std::sync::atomic::AtomicUsize>,
    generation: Arc<std::sync::atomic::AtomicUsize>,
    failing: Arc<std::sync::atomic::AtomicBool>,
    heard: Arc<Mutex<Vec<String>>>,
    _dir: TempDir,
}

fn slow_manager() -> Slow {
    let dir = TempDir::new();
    let config = EngineConfig {
        cache_dir: Some(dir.path().join("model-cache")),
        ..EngineConfig::default()
    };
    let engines = Arc::new(EngineManager::new(
        Arc::new(Store::open(&dir.path().join("store.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        config,
    ));
    let slow = Slow {
        engines: engines.clone(),
        reads: Arc::default(),
        generation: Arc::default(),
        failing: Arc::default(),
        heard: Arc::default(),
        _dir: dir,
    };
    engines.register(Arc::new(SlowDriver {
        reads: slow.reads.clone(),
        generation: slow.generation.clone(),
        failing: slow.failing.clone(),
    }));
    let heard = slow.heard.clone();
    let notify: crate::util::swr::Notify = Arc::new(move |what: &str| {
        heard.lock().unwrap().push(what.to_owned());
    });
    engines.set_notify(&notify);
    slow
}

impl Slow {
    fn reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[tokio::test]
async fn models_answer_from_memory_and_concurrent_first_calls_share_one_read() {
    let slow = slow_manager();
    let first = (0..8).map(|_| {
        let engines = slow.engines.clone();
        tokio::spawn(async move { engines.models("slow", false).await })
    });
    for answer in futures_util::future::join_all(first).await {
        assert_eq!(answer.unwrap().unwrap().models[0].label, "Slow Model 0");
    }
    assert_eq!(slow.reads(), 1);
    let started = std::time::Instant::now();
    for _ in 0..200 {
        slow.engines.models("slow", false).await.unwrap();
    }
    assert!(started.elapsed() < Duration::from_millis(300));
    assert_eq!(slow.reads(), 1);
}

#[tokio::test]
async fn a_stale_list_answers_at_once_and_the_change_is_announced() {
    use std::sync::atomic::Ordering::SeqCst;
    let slow = slow_manager();
    slow.engines.models("slow", false).await.unwrap();
    slow.generation.store(1, SeqCst);
    slow.engines
        .model_reads
        .age_all(MODELS_FRESH + Duration::from_secs(1));
    // The engine's catalog key is compared once a minute; let that minute pass too.
    for cached in slow.engines.models.lock().await.values_mut() {
        cached.checked -= MODELS_KEY_CHECK + Duration::from_secs(1);
    }
    let started = std::time::Instant::now();
    let stale = slow.engines.models("slow", false).await.unwrap();
    assert_eq!(stale.models[0].label, "Slow Model 0");
    assert!(started.elapsed() < Duration::from_millis(50));
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if !slow.heard.lock().unwrap().is_empty() {
            break;
        }
    }
    assert_eq!(*slow.heard.lock().unwrap(), ["models:slow"]);
    let fresh = slow.engines.models("slow", false).await.unwrap();
    assert_eq!(fresh.models[0].label, "Slow Model 1");
}

#[tokio::test]
async fn refresh_reads_again_and_a_failure_keeps_the_last_good_list() {
    use std::sync::atomic::Ordering::SeqCst;
    let slow = slow_manager();
    slow.engines.models("slow", false).await.unwrap();
    slow.engines.models("slow", true).await.unwrap();
    assert_eq!(slow.reads(), 2);
    slow.failing.store(true, SeqCst);
    // A forced read reports the failure as before, with the last list kept under it.
    let failed = slow.engines.models("slow", true).await.unwrap();
    assert!(failed.error.is_some());
    // The failed answer was not kept: the list that answers is the last good one.
    let kept = slow.engines.models("slow", false).await.unwrap();
    assert!(kept.error.is_none(), "{kept:?}");
    assert_eq!(kept.models[0].label, "Slow Model 0");
}

#[tokio::test]
async fn a_changed_engine_set_drops_the_kept_lists() {
    let slow = slow_manager();
    slow.engines.models("slow", false).await.unwrap();
    slow.engines.instances_changed().await;
    slow.engines.models("slow", false).await.unwrap();
    assert_eq!(slow.reads(), 2);
}

#[tokio::test]
async fn an_unknown_engine_is_not_answered_from_a_kept_list() {
    let slow = slow_manager();
    slow.engines.models("slow", false).await.unwrap();
    assert!(matches!(
        slow.engines.models("gone", false).await,
        Err(CoreError::NotFound(_))
    ));
    // An engine set change (an add, a removal, an update) drops every kept list.
    slow.engines.invalidate().await;
    // The route's own kept list is gone: the answer now comes through the engine's
    // catalog check (its key is unchanged, so no process is started).
    assert_eq!(
        slow.engines
            .models("slow", false)
            .await
            .unwrap()
            .models
            .len(),
        1
    );
    assert_eq!(*slow.heard.lock().unwrap(), ["models"]);
}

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
    let slow = Slow {
        engines: core.engines.clone(),
        reads: Arc::default(),
        generation: Arc::default(),
        failing: Arc::default(),
        heard: Arc::default(),
        _dir: dir,
    };
    core.engines.register(Arc::new(SlowDriver {
        reads: slow.reads.clone(),
        generation: slow.generation.clone(),
        failing: slow.failing.clone(),
    }));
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
    slow.generation.store(1, SeqCst);
    slow.engines
        .model_reads
        .age_all(MODELS_FRESH + Duration::from_secs(1));
    for cached in slow.engines.models.lock().await.values_mut() {
        cached.checked -= MODELS_KEY_CHECK + Duration::from_secs(1);
    }
    let kept = slow.engines.models("slow", false).await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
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
                goal_control: false,
                decline_feedback: false,
                permission_modes: Vec::new(),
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
    super::start_issue::note_start_issue(id, EngineStartIssueKind::SignedOut, message);

    let status = engines.status(id).await.unwrap();
    assert_eq!(status.auth, AuthState::LoggedOut);
    assert_eq!(status.sign_in_command.as_deref(), Some("start-issue login"));
    assert_eq!(status.problem.as_deref(), Some(message));
    let issue = status.start_issue.expect("the issue is on the status");
    assert_eq!(issue.kind, EngineStartIssueKind::SignedOut);
    assert_eq!(issue.message, message);

    super::start_issue::clear_start_issue(id);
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
            [PermissionMode::NoApprovals],
            "Pi never asks, so Supervised is not offered"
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
