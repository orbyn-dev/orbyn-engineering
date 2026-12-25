use std::sync::Arc;

use orbyn_contracts::{CustomEngine, EngineTier};

use super::codex_factory::{assert_same_descriptor as same_desc, save_pref};
use super::*;
use crate::agents::driver::host::{HostConfig, Timings};
use crate::agents::engines::factory::{DriverFactory, KernelDriverSelector, custom};
use crate::agents::engines::instances::LOCAL_ACP_DRIVER;
use crate::agents::engines::known::{KNOWN_ENGINES, effort_launch, known_engine};
use crate::credentials::{Credentials, DEV_SERVICE, MemoryBackend};
use crate::settings::preferences::EXECUTABLE_OVERRIDES;
use crate::testing::TempDir;

fn mgr(dir: &TempDir, sel: KernelDriverSelector, hosted: bool) -> EngineManager {
    let engine_host = hosted.then(|| HostConfig {
        program: "no-host".into(),
        cursor: false,
        acp: true,
        pi: true,
        timings: Timings::default(),
    });
    let cfg = EngineConfig {
        lookup_latest: false,
        engine_host,
        kernel_drivers: sel,
        ..Default::default()
    };
    let store = Arc::new(Store::open(&dir.path().join("s.sqlite3"), "test").unwrap());
    let creds = Credentials::new(Arc::new(MemoryBackend::default()), DEV_SERVICE);
    EngineManager::new(store, Arc::default(), reqwest::Client::new(), cfg).with_credentials(creds)
}

fn save_ce(m: &EngineManager, id: &str, tier: EngineTier, target: &str) {
    let eng = CustomEngine {
        id: id.into(),
        name: id.into(),
        tier,
        target: target.into(),
        args: Vec::new(),
    };
    m.store.save_custom_engine(&eng, "test").unwrap();
}

#[tokio::test]
async fn remaining_known_and_custom_factories_parity_guardrails_and_rollback() {
    let d = [(); 5].map(|_| TempDir::new());
    let (leg, reg) = (
        mgr(&d[0], KernelDriverSelector::Legacy, true),
        mgr(&d[1], KernelDriverSelector::RegisteredAll, true),
    );
    let (off, fac) = (
        mgr(&d[2], KernelDriverSelector::RegisteredAll, false),
        mgr(
            &d[3],
            KernelDriverSelector::Only(vec!["custom".into()]),
            false,
        ),
    );
    assert_eq!(KNOWN_ENGINES.len(), 21);
    for k in KNOWN_ENGINES.iter().filter(|k| k.id != "cursor") {
        let (ld, rd) = (leg.driver(k.id).unwrap(), reg.driver(k.id).unwrap());
        assert!(reg.driver_registry().is_active_for(k.id) && ld.family() == rd.family());
        same_desc(&ld.descriptor(), &rd.descriptor());
        let no_ask = matches!(k.id, "droid" | "glm" | "kiro" | "mistral-vibe" | "omp");
        assert!(k.asks == !no_ask && rd.descriptor().capabilities.approvals == !no_ask);
    }
    let nf = |id| known_engine(id).unwrap().not_from;
    assert_eq!(nf("fx"), ["node_modules/fx", "Cellar/fx"]);
    assert_eq!(nf("grok"), ["@vibe-kit/grok-cli"]);
    assert_eq!(effort_launch("cline").map(|e| e.flag), Some("--thinking"));
    let ds_ov = r#"{"deepseek":"/fake/dsh"}"#.into();
    save_pref(&reg, EXECUTABLE_OVERRIDES, ds_ov);
    let (ds, ds_all) = (reg.driver("deepseek").unwrap(), reg.all_drivers().unwrap());
    assert!(ds.check_launch_available().is_err());
    assert!(ds_all.iter().any(|d| d.descriptor().id == "deepseek"));
    let oc = r#"[{"id":"oc-r","driver":"opencode","server_url":"https://opencode.example"}]"#;
    save_pref(&off, "provider_instances", oc.into());
    let oc_err = off.driver("oc-r");
    assert!(matches!(oc_err, Err(CoreError::EngineUnavailable(_))));
    for id in ["pi", "muse"] {
        assert!(matches!(off.driver(id), Err(CoreError::NotFound(_))) && reg.driver(id).is_ok());
    }
    let has_pm = |d: &Arc<dyn EngineDriver>| matches!(d.descriptor().id.as_str(), "pi" | "muse");
    assert!(!off.all_drivers_with(|_| true).unwrap().iter().any(has_pm));
    let bad_pi = r#"[{"id":"pi-bad","driver":"pi","args":["--mode","json"]}]"#;
    save_pref(&reg, "provider_instances", bad_pi.into());
    assert!(matches!(reg.driver("pi-bad"), Err(CoreError::Invalid(_))));
    assert_eq!(custom::CustomTierFactory.id(), custom::CUSTOM_FACTORY_ID);
    assert_eq!(custom::CustomTierFactory.family(), custom::CUSTOM_FAMILY);
    let fr = fac.driver_registry();
    assert!(fr.is_active_for("custom") && fr.is_active_for(LOCAL_ACP_DRIVER));
    assert!(!fr.is_active_for("gemini"));
    let json = r#"[{"id":"local-1","driver":"_local_acp","program":"/usr/bin/env"},{"id":"local-bad","driver":"_local_acp","program":" "}]"#;
    let leg_off = mgr(&d[4], KernelDriverSelector::Legacy, false);
    for m in [&leg_off, &fac] {
        save_ce(m, "my-term", EngineTier::Terminal, "/bin/sh");
        save_ce(m, "my-agui", EngineTier::Agui, "http://127.0.0.1:9");
        save_pref(m, "provider_instances", json.into());
    }
    for id in ["my-term", "my-agui", "local-1"] {
        let (a, b) = (leg_off.driver(id).unwrap(), fac.driver(id).unwrap());
        same_desc(&a.descriptor(), &b.descriptor());
    }
    let bad_err = fac.driver("local-bad");
    assert!(matches!(bad_err, Err(CoreError::Invalid(_))));
    for m in [&reg, &fac] {
        let missing = m.driver(LOCAL_ACP_DRIVER);
        assert!(matches!(missing, Err(CoreError::NotFound(_))));
    }
    #[cfg(unix)]
    {
        use super::codex_factory::{run_spec, write_script};
        use crate::agents::driver::{EngineEvent, EngineOutcome};
        let script = write_script(&d[3], "h", "sleep 30");
        save_ce(&fac, "my-term", EngineTier::Terminal, &script);
        let pinned = fac.driver("my-term").unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(32);
        let spec = run_spec(d[3].path(), "go");
        let active = pinned.start_run(spec, tx).await.unwrap();
        fac.force_legacy_drivers();
        assert!(!fac.driver_registry().is_active_for(LOCAL_ACP_DRIVER));
        assert!(!Arc::ptr_eq(&pinned, &fac.driver("my-term").unwrap()));
        active.cancel.cancel();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), active.task).await;
        let is_c = |e| matches!(e, EngineEvent::Finished(EngineOutcome::Cancelled));
        assert!(std::iter::from_fn(|| rx.try_recv().ok()).any(is_c));
    }
}

#[test]
fn a_dsh_on_path_is_discovered_as_deepseek() {
    let dir = TempDir::new();
    let dsh = dir
        .path()
        .join(if cfg!(windows) { "dsh.exe" } else { "dsh" });
    std::fs::copy(std::env::current_exe().unwrap(), &dsh).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dsh, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let search = std::env::join_paths([dir.path()]).unwrap();
    let deepseek = known_engine("deepseek").unwrap();
    assert!(deepseek.found_in(&search));
    assert_eq!(deepseek.program_in(&search), "dsh");
}

#[test]
fn custom_engine_still_wins_over_known_engine_with_executable_override() {
    let dir = TempDir::new();
    let legacy = mgr(&dir, KernelDriverSelector::Legacy, false);
    save_ce(&legacy, "gemini", EngineTier::Terminal, "/bin/sh");
    save_pref(
        &legacy,
        EXECUTABLE_OVERRIDES,
        r#"{"gemini":"/custom/override/gemini"}"#.into(),
    );
    let driver = legacy.driver("gemini").unwrap();
    assert_eq!(
        driver.descriptor().tier,
        EngineTier::Terminal,
        "custom engine must win over known engine even when an executable override is set"
    );
}
