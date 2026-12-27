#[cfg(unix)]
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
use orbyn_contracts::ProviderInstance;
use orbyn_contracts::{CustomEngine, EngineTier};

use super::codex_factory::{assert_same_descriptor as same_desc, save_pref, secrets};
#[cfg(unix)]
use super::codex_factory::{run_spec, write_script};
use super::*;
use crate::agents::driver::host::{HostConfig, Timings};
#[cfg(unix)]
use crate::agents::driver::{EngineEvent, EngineOutcome};
use crate::agents::engines::factory::{DriverFactory, KernelDriverSelector, claude, cursor};
use crate::credentials::{Credentials, DEV_SERVICE, InstanceSecrets, MemoryBackend};
use crate::settings::preferences::EXECUTABLE_OVERRIDES;
use crate::testing::TempDir;

fn mgr(
    dir: &TempDir,
    sel: KernelDriverSelector,
    prog: &str,
    hosted: bool,
    sec: InstanceSecrets,
) -> EngineManager {
    let engine_host = hosted.then(|| HostConfig {
        program: PathBuf::from("nonexistent-engine-host"),
        cursor: true,
        acp: false,
        pi: false,
        timings: Timings::default(),
    });
    let cfg = EngineConfig {
        claude_program: prog.to_owned(),
        cache_dir: Some(dir.path().join("model-cache")),
        lookup_latest: false,
        engine_host,
        kernel_drivers: sel,
        ..EngineConfig::default()
    };
    let store = Arc::new(Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
    let terms = Arc::new(TerminalManager::default());
    let creds = Credentials::new(Arc::new(MemoryBackend::default()), DEV_SERVICE);
    EngineManager::new(store, terms, reqwest::Client::new(), cfg)
        .with_credentials(creds)
        .with_instance_secrets(sec)
}

fn ids_of(m: &EngineManager, cursor_installed: bool) -> Vec<String> {
    let list = m.all_drivers_with(|k| cursor_installed && k.id == "cursor");
    let mut ids: Vec<String> = list
        .unwrap()
        .into_iter()
        .map(|d| d.descriptor().id)
        .collect();
    ids.sort();
    ids
}

#[test]
fn claude_cursor_parity_selective_listing_and_shadowing() {
    let (a, b) = (claude::ClaudeDriverFactory, cursor::CursorDriverFactory);
    assert_eq!(a.id(), claude::CLAUDE_FACTORY_ID);
    assert_eq!(a.family(), claude::CLAUDE_FAMILY);
    assert_eq!(b.id(), cursor::CURSOR_FACTORY_ID);
    assert_eq!(b.family(), cursor::CURSOR_FAMILY);
    let sec = secrets("g2b-parity");
    for (host, inst) in [(false, false), (false, true), (true, false)] {
        let (dl, dp, dr) = (TempDir::new(), TempDir::new(), TempDir::new());
        let leg = mgr(
            &dl,
            KernelDriverSelector::Legacy,
            "claude",
            host,
            sec.clone(),
        );
        let pair = mgr(
            &dp,
            KernelDriverSelector::Only(vec!["claude".into(), "cursor".into()]),
            "claude",
            host,
            sec.clone(),
        );
        let reg = mgr(
            &dr,
            KernelDriverSelector::RegisteredAll,
            "claude",
            host,
            sec.clone(),
        );
        for id in ["claude", "cursor"] {
            let ld = leg.driver(id).unwrap().descriptor();
            same_desc(&ld, &pair.driver(id).unwrap().descriptor());
            same_desc(&ld, &reg.driver(id).unwrap().descriptor());
        }
        let got = ids_of(&pair, inst);
        assert_eq!(ids_of(&leg, inst), got);
        assert_eq!(ids_of(&reg, inst), got);
        if !inst && leg.host().is_none() {
            assert!(!got.iter().any(|id| id == "cursor"));
        }
    }
    let (d1, d2, d3) = (TempDir::new(), TempDir::new(), TempDir::new());
    let only = mgr(
        &d1,
        KernelDriverSelector::Only(vec!["claude".into()]),
        "claude",
        true,
        sec.clone(),
    );
    assert!(only.driver_registry().is_active_for("claude"));
    assert!(
        !only.host().unwrap().runs_on_host("claude"),
        "Claude is never wrapped by the engine host, even with the host configured"
    );
    assert!(!only.driver_registry().is_active_for("codex"));
    assert!(!only.driver_registry().is_active_for("cursor"));
    for id in ["codex", "cursor"] {
        let (a, b) = (only.driver(id).unwrap(), only.driver(id).unwrap());
        assert!(Arc::ptr_eq(&a, &b));
    }
    let ov_mgr = mgr(
        &d2,
        KernelDriverSelector::Only(vec!["cursor".into()]),
        "claude",
        false,
        sec.clone(),
    );
    let ov = r#"{"cursor":"/opt/c"}"#.to_owned();
    save_pref(&ov_mgr, EXECUTABLE_OVERRIDES, ov);
    let ov_ids = ids_of(&ov_mgr, false);
    assert_eq!(ov_ids.iter().filter(|id| *id == "cursor").count(), 1);
    let sh_mgr = mgr(
        &d3,
        KernelDriverSelector::Only(vec!["cursor".into()]),
        "claude",
        false,
        sec,
    );
    let row = CustomEngine {
        id: "cursor".into(),
        name: "My Cursor".into(),
        tier: EngineTier::Terminal,
        target: "/bin/sh".into(),
        args: Vec::new(),
    };
    sh_mgr.store.save_custom_engine(&row, "test").unwrap();
    let drv = sh_mgr.driver("cursor").unwrap();
    assert_eq!(drv.descriptor().tier, EngineTier::Terminal);
    let sh_ids = ids_of(&sh_mgr, true);
    assert_eq!(sh_ids.iter().filter(|id| *id == "cursor").count(), 1);
}

#[cfg(unix)]
async fn wait_finish(
    rx: &mut tokio::sync::mpsc::Receiver<EngineEvent>,
) -> (Option<u64>, Option<EngineOutcome>) {
    let (mut tokens, mut outcome) = (None, None);
    while let Some(ev) = rx.recv().await {
        if let EngineEvent::Usage(u) = ev {
            tokens = u.total_tokens;
        } else if let EngineEvent::Finished(o) = ev {
            outcome = Some(o);
            break;
        }
    }
    (tokens, outcome)
}

#[cfg(unix)]
#[tokio::test]
async fn claude_factory_env_path_usage_cancel_and_pinned_rollback() {
    let dir = TempDir::new();
    let cap = dir.path().join("cap.txt");
    let body = format!(
        "printf '%s|%s|%s' \"$ANTHROPIC_BASE_URL\" \"$BOUND_KEY\" \"$PLAIN_VAR\" > '{}'\n\
         printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-g2b\"}}\\n'\n\
         IFS= read -r first\ncase \"$first\" in *hold*) sleep 30 ;; esac\n\
         printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"ok\",\"usage\":{{\"input_tokens\":40,\"output_tokens\":10}}}}\\n'",
        cap.display()
    );
    let prog = write_script(&dir, "fake-claude", &body);
    let sec = secrets("g2b-claude");
    sec.save("claude-work", "BOUND_KEY", "sk-bound").unwrap();
    let url = Some("https://claude.example");
    let keys = ["BOUND_KEY".to_owned()];
    let binds = sec.connection_bindings();
    binds.set("claude-work", url, &keys).unwrap();
    let inst = ProviderInstance {
        id: "claude-work".into(),
        driver: "claude".into(),
        base_url: url.map(str::to_owned),
        environment: BTreeMap::from([("PLAIN_VAR".into(), "plain-val".into())]),
        ..ProviderInstance::default()
    };
    let m = mgr(
        &dir,
        KernelDriverSelector::Only(vec!["claude".into()]),
        &prog,
        true,
        sec,
    );
    let json = serde_json::to_string(&[inst]).unwrap();
    save_pref(&m, "provider_instances", json);
    let (tx, mut rx) = tokio::sync::mpsc::channel(32);
    let drv = m.driver("claude-work").unwrap();
    let done = run_spec(dir.path(), "done");
    let h = drv.start_run(done, tx).await.unwrap();
    let (tokens, outcome) = wait_finish(&mut rx).await;
    let _ = tokio::time::timeout(Duration::from_secs(5), h.task).await;
    let got = std::fs::read_to_string(&cap).unwrap();
    assert_eq!(got, "https://claude.example|sk-bound|plain-val");
    assert_eq!(tokens, Some(50));
    assert_eq!(outcome, Some(EngineOutcome::Completed));
    let pinned = m.driver("claude").unwrap();
    let (tx2, mut rx2) = tokio::sync::mpsc::channel(32);
    let hold = run_spec(dir.path(), "hold");
    let active = pinned.start_run(hold, tx2).await.unwrap();
    while let Some(ev) = rx2.recv().await {
        if matches!(ev, EngineEvent::Session(_)) {
            break;
        }
    }
    m.force_legacy_drivers();
    assert!(!m.driver_registry().is_active_for("claude"));
    let legacy = m.driver("claude").unwrap();
    assert!(!Arc::ptr_eq(&pinned, &legacy));
    same_desc(&pinned.descriptor(), &legacy.descriptor());
    active.cancel.cancel();
    let (_, cancelled) = wait_finish(&mut rx2).await;
    let _ = tokio::time::timeout(Duration::from_secs(5), active.task).await;
    assert_eq!(cancelled, Some(EngineOutcome::Cancelled));
}
