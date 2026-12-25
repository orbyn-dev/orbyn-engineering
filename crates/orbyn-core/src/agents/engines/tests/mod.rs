use super::*;
use crate::store::{Admission, NewProject, NewThread};
use crate::testing::TempDir;
use orbyn_contracts::{EngineStatus, VersionSupport};

mod claude_cursor_factory;
mod codex_factory;
mod discovery;
mod gemini;
mod known_custom_factories;
mod probe_and_install;
mod runtime_env;
mod updates;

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
                permission_modes: orbyn_contracts::PermissionMode::ALL.to_vec(),
                ..Default::default()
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
                context_window: None,
                supports_tools: None,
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
