//! Restart-durability regression tests for disabled plugins and `computer_tool_specs`.

use orbyn_contracts::{ComputerMode, ComputerUseConfig, PluginToggleRequest};

use crate::CoreConfig;
use crate::agents::antigravity::profile::{DEFAULT_INSTANCE_ID, resolve_instance_dirs};
use crate::app::Core;
use crate::testing::TempDir;
use crate::tools::mcp::computer::computer_tool_specs;

fn open_core(dir: &TempDir) -> Core {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    Core::open(config).unwrap()
}

#[test]
fn disabled_plugins_and_empty_computer_tool_specs_persist_across_restart() {
    let dir = TempDir::new();
    let profile = resolve_instance_dirs(&dir.path().join("data"), DEFAULT_INSTANCE_ID).profile;
    let installed_dir = profile.join("config/plugins/code-helper/.antigravity-plugin");
    std::fs::create_dir_all(&installed_dir).unwrap();
    std::fs::write(
        installed_dir.join("plugin.json"),
        r#"{"name":"Code Helper","description":"Helps write code"}"#,
    )
    .unwrap();

    let core = open_core(&dir);
    let cu_on = core
        .set_computer_use_config(ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            ..ComputerUseConfig::default()
        })
        .unwrap();
    assert!(!computer_tool_specs(&cu_on).is_empty());
    for id in ["computer_use", "streaming_voice", "antigravity:code-helper"] {
        let toggled = core
            .toggle_plugin(
                id,
                PluginToggleRequest {
                    enabled: false,
                    config: None,
                },
            )
            .unwrap();
        assert!(!toggled.enabled, "{id} should be disabled before restart");
    }
    drop(core);

    let reopened = open_core(&dir);
    let overview = reopened.plugins_overview().unwrap();
    for id in ["computer_use", "streaming_voice", "antigravity:code-helper"] {
        let plugin = overview
            .plugins
            .iter()
            .find(|p| p.id == id)
            .unwrap_or_else(|| panic!("missing plugin {id} after restart"));
        assert!(!plugin.enabled, "{id} must stay disabled after restart");
    }
    let cu_after = reopened.computer_use_config().unwrap();
    assert!(!cu_after.enabled);
    assert_eq!(cu_after.mode, ComputerMode::Off);
    assert!(computer_tool_specs(&cu_after).is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn computer_use_toggle_and_config_update_invalidate_warm_engines() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::agents::driver::stand_in_warm;
    use crate::agents::engines::warm::WarmEntry;

    let dir = TempDir::new();
    let core = open_core(&dir);
    let revoked = Arc::new(AtomicUsize::new(0));
    let park = |thread_id: &str| {
        let counter = revoked.clone();
        let entry = WarmEntry::new(
            "claude".into(),
            "run-1".into(),
            orbyn_contracts::ChiefCommsMode::Standard,
            ("tok".into(), "http://127.0.0.1:1/mcp".into()),
            stand_in_warm("test").unwrap(),
            Box::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
        );
        assert!(core.engines.park_warm(thread_id, entry));
        assert!(core.engines.has_warm(thread_id));
    };

    park("thread-toggle");
    core.toggle_plugin(
        "computer_use",
        PluginToggleRequest {
            enabled: true,
            config: None,
        },
    )
    .unwrap();
    assert!(!core.engines.has_warm("thread-toggle"));
    assert_eq!(revoked.load(Ordering::SeqCst), 1);

    park("thread-config");
    core.set_computer_use_config(ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::Controlled,
        ..ComputerUseConfig::default()
    })
    .unwrap();
    assert!(!core.engines.has_warm("thread-config"));
    assert_eq!(revoked.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn computer_permissions_reflects_reported_shell_facts_and_native_fallback() {
    let dir = TempDir::new();
    let core = open_core(&dir);

    let initial = core.computer_permissions().await;
    assert_eq!(initial.platform, std::env::consts::OS);
    assert!(!initial.microphone);
    if let Ok(diag) = orbyn_computer::native_driver().permissions().await {
        let expected = crate::governance::computer::native::permissions_to_contract(&diag);
        assert_eq!(initial, expected);
    } else {
        assert!(!initial.accessibility && !initial.screen_recording && initial.detail.is_some());
    }

    assert!(core.shell.on_line(
        r#"{"type":"shell_facts","permissions":[{"id":"accessibility","granted":true},{"id":"screen_recording","granted":false},{"id":"microphone","granted":true}]}"#
    ));
    let reported = core.computer_permissions().await;
    assert!(reported.accessibility && !reported.screen_recording && reported.microphone);
    assert!(reported.detail.is_none());
}

#[test]
fn computer_use_prompt_is_server_name_agnostic() {
    for mode in [ComputerMode::GuideOnly, ComputerMode::Controlled] {
        let cfg = ComputerUseConfig {
            enabled: true,
            mode,
            ..Default::default()
        };
        let block = super::computer_use_prompt_block_for(&cfg, false).unwrap();
        assert!(!block.contains("orbyn_engineering"), "{block}");
        assert!(block.contains("`computer_*`"), "{block}");
    }
}
