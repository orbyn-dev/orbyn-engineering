#[cfg(unix)]
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use orbyn_contracts::PermissionMode;
use orbyn_contracts::ProviderInstance;

use super::*;
use crate::agents::console::ConsoleSpec;
use crate::agents::driver::EngineDescriptor;
#[cfg(unix)]
use crate::agents::driver::{EngineEvent, EngineOutcome, RunKind, RunSpec};
use crate::agents::engines::factory::codex::{CODEX_FACTORY_ID, CODEX_FAMILY, CodexDriverFactory};
use crate::agents::engines::factory::{DriverFactory, KernelDriverSelector};
use crate::credentials::{Credentials, DEV_SERVICE, InstanceSecrets, MemoryBackend};
use crate::settings::preferences::EXECUTABLE_OVERRIDES;
use crate::store::scoped_settings::SettingWrite;
use crate::testing::TempDir;

pub(super) fn secrets(service: &str) -> InstanceSecrets {
    InstanceSecrets::new(Arc::new(MemoryBackend::default()), service)
}

fn build_manager(
    dir: &TempDir,
    sel: KernelDriverSelector,
    prog: &str,
    sec: InstanceSecrets,
) -> EngineManager {
    let cfg = EngineConfig {
        codex_program: prog.to_owned(),
        cache_dir: Some(dir.path().join("model-cache")),
        lookup_latest: false,
        kernel_drivers: sel,
        ..EngineConfig::default()
    };
    EngineManager::new(
        Arc::new(Store::open(&dir.path().join("s.sqlite3"), "test").unwrap()),
        Arc::new(TerminalManager::default()),
        reqwest::Client::new(),
        cfg,
    )
    .with_credentials(Credentials::new(
        Arc::new(MemoryBackend::default()),
        DEV_SERVICE,
    ))
    .with_instance_secrets(sec)
}

pub(super) fn save_pref(engines: &EngineManager, key: &str, value: String) {
    engines
        .store
        .change_settings(|_| {
            Ok((
                (),
                vec![SettingWrite::Global {
                    key: format!("pref:{key}"),
                    value: Some(value.clone()),
                }],
            ))
        })
        .unwrap();
}

fn console_program(driver: &dyn EngineDriver, dir: &Path) -> String {
    let spec = ConsoleSpec {
        session: "s",
        model: None,
        root: dir,
        checkout: dir,
    };
    driver.console(&spec).unwrap().program
}

pub(super) fn assert_same_descriptor(a: &EngineDescriptor, b: &EngineDescriptor) {
    assert_eq!((&a.id, &a.name, a.tier), (&b.id, &b.name, b.tier));
    assert_eq!(a.capabilities, b.capabilities);
}

#[cfg(unix)]
pub(super) fn write_script(dir: &TempDir, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.path().join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

#[cfg(unix)]
pub(super) fn run_spec(dir: &Path, prompt: &str) -> RunSpec {
    let run_dir = dir.join("run");
    std::fs::create_dir_all(&run_dir).unwrap();
    RunSpec {
        run_id: "r-codex-g2".into(),
        thread_id: "t-codex-g2".into(),
        cwd: dir.to_path_buf(),
        checkout: dir.to_path_buf(),
        library: dir.to_path_buf(),
        local_skills: None,
        prompt: prompt.into(),
        user_prompt: prompt.into(),
        context: String::new(),
        kind: RunKind::Turn,
        mode: PermissionMode::Supervised,
        model: Some("gpt-5.4".into()),
        effort: None,
        options: BTreeMap::new(),
        resume: None,
        mcp_url: None,
        server_url: None,
        run_dir,
        confine: None,
        crew_task: None,
        result_schema: None,
        attachments: Vec::new(),
        forge_identity: None,
    }
}

#[test]
fn codex_factory_metadata_and_legacy_bypass() {
    assert_eq!(CodexDriverFactory.id(), CODEX_FACTORY_ID);
    assert_eq!(CodexDriverFactory.family(), CODEX_FAMILY);

    let (d1, d2) = (TempDir::new(), TempDir::new());
    let legacy = build_manager(&d1, KernelDriverSelector::Legacy, "codex", secrets("g2-l"));
    assert!(!legacy.driver_registry().is_active_for("codex"));
    assert!(legacy.driver_registry().active_families().is_empty());
    // Legacy returns the cached Arc without invoking CodexDriverFactory.
    assert!(Arc::ptr_eq(
        &legacy.driver("codex").unwrap(),
        &legacy.driver("codex").unwrap()
    ));

    let reg = build_manager(
        &d2,
        KernelDriverSelector::RegisteredAll,
        "codex",
        secrets("g2-r"),
    );
    assert!(reg.driver_registry().is_active_for("codex"));
    let active = reg.driver_registry().active_families();
    assert!(active.starts_with(&["claude", "codex", "cursor"]) && active.contains(&"custom"));
}

#[test]
fn codex_factory_matches_legacy_descriptor_overrides_and_listing() {
    let (dl, df) = (TempDir::new(), TempDir::new());
    let missing = dl.path().join("no-codex").to_string_lossy().into_owned();
    let legacy = build_manager(
        &dl,
        KernelDriverSelector::Legacy,
        &missing,
        secrets("g2-pl"),
    );
    let factory = build_manager(
        &df,
        KernelDriverSelector::Only(vec!["codex".into()]),
        &missing,
        secrets("g2-pf"),
    );

    let (lb, fb) = (
        legacy.driver("codex").unwrap(),
        factory.driver("codex").unwrap(),
    );
    assert_same_descriptor(&lb.descriptor(), &fb.descriptor());
    assert_eq!((lb.family(), fb.family()), ("codex".into(), "codex".into()));
    assert_eq!(
        lb.check_launch_available().is_ok(),
        fb.check_launch_available().is_ok()
    );

    let inst = ProviderInstance {
        id: "codex-work".into(),
        name: Some("Codex Work".into()),
        driver: "codex".into(),
        program: Some("/inst/codex".into()),
        server_url: Some("https://codex.example".into()),
        ..ProviderInstance::default()
    };
    let json_list = serde_json::to_string(&[inst]).unwrap();
    save_pref(&legacy, "provider_instances", json_list.clone());
    save_pref(&factory, "provider_instances", json_list);

    let (li, fi) = (
        legacy.driver("codex-work").unwrap(),
        factory.driver("codex-work").unwrap(),
    );
    assert_same_descriptor(&li.descriptor(), &fi.descriptor());
    assert_eq!(console_program(li.as_ref(), dl.path()), "/inst/codex");
    assert_eq!(console_program(fi.as_ref(), df.path()), "/inst/codex");

    // Executable override wins over both instance.program and config.codex_program.
    let ov = serde_json::json!({ "codex-work": "/override/codex-work" }).to_string();
    save_pref(&legacy, EXECUTABLE_OVERRIDES, ov.clone());
    save_pref(&factory, EXECUTABLE_OVERRIDES, ov);
    assert_eq!(
        console_program(legacy.driver("codex-work").unwrap().as_ref(), dl.path()),
        "/override/codex-work"
    );
    assert_eq!(
        console_program(factory.driver("codex-work").unwrap().as_ref(), df.path()),
        "/override/codex-work"
    );

    // all_drivers_with must not duplicate "codex" or "codex-work".
    let ids = |m: &EngineManager| -> Vec<String> {
        m.all_drivers_with(|_| false)
            .unwrap()
            .into_iter()
            .map(|d| d.descriptor().id)
            .collect()
    };
    let (l_ids, f_ids) = (ids(&legacy), ids(&factory));
    assert_eq!(f_ids.iter().filter(|id| *id == "codex").count(), 1);
    assert_eq!(f_ids.iter().filter(|id| *id == "codex-work").count(), 1);
    assert_eq!(l_ids.len(), f_ids.len());
}

#[cfg(unix)]
#[tokio::test]
async fn codex_factory_instance_propagates_base_url_env_and_bound_secrets() {
    let dir = TempDir::new();
    let capture = dir.path().join("capture.txt");
    let script = write_script(
        &dir,
        "fake-codex-env",
        &format!(
            "printf '%s|%s|%s' \"$OPENAI_API_KEY\" \"$PLAIN_SETTING\" \"$*\" > '{}'\nexit 0",
            capture.display()
        ),
    );
    let sec = secrets("g2-codex-env");
    sec.save("codex-work", "OPENAI_API_KEY", "sk-codex-g2")
        .unwrap();
    sec.connection_bindings()
        .set(
            "codex-work",
            Some("https://codex.example"),
            &["OPENAI_API_KEY".to_owned()],
        )
        .unwrap();

    let inst = ProviderInstance {
        id: "codex-work".into(),
        driver: "codex".into(),
        server_url: Some("https://codex.example".into()),
        environment: BTreeMap::from([("PLAIN_SETTING".into(), "plain-g2".into())]),
        ..ProviderInstance::default()
    };
    let json_list = serde_json::to_string(&[inst]).unwrap();

    for sel in [
        KernelDriverSelector::Legacy,
        KernelDriverSelector::Only(vec!["codex".into()]),
    ] {
        let _ = std::fs::remove_file(&capture);
        let root = TempDir::new();
        let mgr = build_manager(&root, sel, &script, sec.clone());
        save_pref(&mgr, "provider_instances", json_list.clone());
        let driver = mgr.driver("codex-work").unwrap();
        assert!(driver.check_launch_available().is_ok());

        let (tx, _rx) = tokio::sync::mpsc::channel(16);
        let handle = driver
            .start_run(run_spec(root.path(), "ping"), tx)
            .await
            .unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(5), handle.task).await;
        let text = std::fs::read_to_string(&capture).expect("fake codex captured env");
        assert!(text.starts_with("sk-codex-g2|plain-g2|"), "{text}");
        assert!(
            text.contains("openai_base_url=\"https://codex.example\""),
            "{text}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn codex_factory_usage_accounting_and_pinned_session_rollback_cancellation() {
    let dir = TempDir::new();
    let script = write_script(
        &dir,
        "fake-codex-app-server",
        r#"while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"id":%s,"result":{}}\n' "$id" ;;
    *'"method":"thread/start"'*) printf '{"id":%s,"result":{"thread":{"id":"th-g2"}}}\n' "$id" ;;
    *'"method":"mcpServerStatus/list"'*) printf '{"id":%s,"result":{"data":[]}}\n' "$id" ;;
    *'"method":"turn/start"'*)
      printf '{"id":%s,"result":{"turn":{"id":"tu-g2"}}}\n' "$id"
      printf '{"method":"turn/started","params":{"threadId":"th-g2","turn":{"id":"tu-g2"}}}\n'
      printf '{"method":"thread/tokenUsage/updated","params":{"threadId":"th-g2","tokenUsage":{"last":{"totalTokens":1234},"modelContextWindow":200000}}}\n'
      case "$line" in
        *'"complete-now"'*) printf '{"method":"turn/completed","params":{"threadId":"th-g2","turn":{"id":"tu-g2","status":"completed"}}}\n' ;;
      esac ;;
    *'"method":"turn/interrupt"'*)
      printf '{"id":%s,"result":{}}\n' "$id"
      printf '{"method":"turn/completed","params":{"threadId":"th-g2","turn":{"id":"tu-g2","status":"interrupted"}}}\n' ;;
  esac
done"#,
    );

    let mgr = build_manager(
        &dir,
        KernelDriverSelector::Only(vec!["codex".into()]),
        &script,
        secrets("g2-s"),
    );
    assert!(mgr.driver_registry().is_active_for("codex"));

    // 1. Factory driver completes a run and reports usage accounting.
    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let handle = mgr
        .driver("codex")
        .unwrap()
        .start_run(run_spec(dir.path(), "complete-now"), tx)
        .await
        .unwrap();
    let (mut saw_usage, mut outcome) = (None, None);
    while let Some(ev) = rx.recv().await {
        match ev {
            EngineEvent::Usage(u) => saw_usage = Some((u.total_tokens, u.context_window)),
            EngineEvent::Finished(o) => {
                outcome = Some(o);
                break;
            }
            _ => {}
        }
    }
    let _ = handle.task.await;
    assert_eq!(saw_usage, Some((Some(1234), Some(200_000))));
    assert_eq!(outcome, Some(EngineOutcome::Completed));

    // 2. Active session stays pinned across force_legacy_drivers() and cancels cleanly.
    let pinned = mgr.driver("codex").unwrap();
    let (tx2, mut rx2) = tokio::sync::mpsc::channel(32);
    let active = pinned
        .start_run(run_spec(dir.path(), "hold-open"), tx2)
        .await
        .unwrap();
    while let Some(ev) = rx2.recv().await {
        if matches!(ev, EngineEvent::Usage(_)) {
            break;
        }
    }

    mgr.force_legacy_drivers();
    assert!(mgr.driver_registry().is_legacy_forced());
    assert!(!mgr.driver_registry().is_active_for("codex"));
    let legacy_after = mgr.driver("codex").unwrap();
    assert!(!Arc::ptr_eq(&pinned, &legacy_after));
    assert_same_descriptor(&pinned.descriptor(), &legacy_after.descriptor());

    active.cancel.cancel();
    let mut cancelled = None;
    while let Some(ev) = rx2.recv().await {
        if let EngineEvent::Finished(o) = ev {
            cancelled = Some(o);
            break;
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(5), active.task).await;
    assert_eq!(cancelled, Some(EngineOutcome::Cancelled));
}
