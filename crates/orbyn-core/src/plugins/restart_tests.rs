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
