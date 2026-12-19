//! Unit tests for the plugins facade, discovery, decoupling invariants, and history redaction.

use orbyn_contracts::{
    AppConsentDecision, ComputerMode, ComputerUseConfig, PluginGroup, PluginToggleRequest,
    PolicyEffect, TrackerKind, UpsertAppConsentGrantRequest, VoiceConfig, VoiceEngineKind,
};
use serde_json::json;

use super::discovery::discover_from_roots;
use crate::CoreConfig;
use crate::app::Core;
use crate::error::CoreError;
use crate::store::{AuditRecord, TrackerConnection};
use crate::testing::TempDir;

fn test_core(dir: &TempDir) -> Core {
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    Core::open(config).unwrap()
}

#[test]
fn plugins_overview_lists_builtin_and_beta_catalog_with_expected_defaults() {
    let dir = TempDir::new();
    let core = test_core(&dir);

    let overview = core.plugins_overview().unwrap();
    let builtin_ids: Vec<&str> = overview
        .plugins
        .iter()
        .filter(|plugin| plugin.group == PluginGroup::Builtin)
        .map(|plugin| plugin.id.as_str())
        .collect();
    assert_eq!(
        builtin_ids,
        vec![
            "streaming_voice",
            "snap_shot",
            "browser",
            "sem",
            "code_mode",
            "devices",
        ]
    );

    let beta_ids: Vec<&str> = overview
        .plugins
        .iter()
        .filter(|plugin| plugin.group == PluginGroup::Beta)
        .map(|plugin| plugin.id.as_str())
        .collect();
    assert_eq!(beta_ids, vec!["computer_use", "labs"]);

    for id in builtin_ids {
        let plugin = overview
            .plugins
            .iter()
            .find(|plugin| plugin.id == id)
            .unwrap();
        assert_eq!(
            plugin.enabled,
            id != "streaming_voice",
            "{id} default enabled state"
        );
        assert!(!plugin.beta);
        assert!(plugin.always_enableable);
        assert!(plugin.configurable);
        assert_eq!(plugin.source, "builtin");
        assert_eq!(plugin.status_badge.as_deref(), Some("Built-in"));
        assert!(plugin.kernel_plugin_id.is_none() && plugin.client_view.is_none());
    }

    for id in beta_ids {
        let plugin = overview
            .plugins
            .iter()
            .find(|plugin| plugin.id == id)
            .unwrap();
        assert!(!plugin.enabled, "{id} should be disabled by default");
        assert!(plugin.beta);
        assert!(plugin.always_enableable);
        assert!(plugin.configurable);
        assert_eq!(plugin.source, "builtin");
        assert_eq!(plugin.status_badge.as_deref(), Some("Beta"));
        assert!(plugin.kernel_plugin_id.is_none() && plugin.client_view.is_none());
    }

    assert!(!overview.computer_use.enabled);
    assert_eq!(overview.computer_use.mode, ComputerMode::Off);
    assert!(!overview.voice.enabled);
}

#[test]
fn computer_use_and_streaming_voice_toggles_are_strictly_decoupled() {
    let dir = TempDir::new();
    let core = test_core(&dir);

    let custom_voice = VoiceConfig {
        enabled: true,
        engine: VoiceEngineKind::OsNative,
        hotkey: "Control+Space".into(),
        floating_pill: false,
        tts_replies: true,
        include_active_window_default: true,
    };
    core.set_voice_config(custom_voice.clone()).unwrap();

    // Enabling computer_use via toggle_plugin normalizes Off -> GuideOnly without touching voice.
    let toggled_cu = core
        .toggle_plugin(
            "computer_use",
            PluginToggleRequest {
                enabled: true,
                config: None,
            },
        )
        .unwrap();
    assert!(toggled_cu.enabled);
    let cu = core.computer_use_config().unwrap();
    assert!(cu.enabled);
    assert_eq!(cu.mode, ComputerMode::GuideOnly);
    assert_eq!(core.voice_config().unwrap(), custom_voice);

    // Changing computer_use mode via set_computer_use_config never mutates voice.
    let updated_cu = core
        .set_computer_use_config(ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            pointer_pause: false,
            double_esc_abort: true,
        })
        .unwrap();
    assert_eq!(updated_cu.mode, ComputerMode::Controlled);
    assert_eq!(core.voice_config().unwrap(), custom_voice);

    // Disabling computer_use normalizes mode -> Off without touching voice.
    core.toggle_plugin(
        "computer_use",
        PluginToggleRequest {
            enabled: false,
            config: None,
        },
    )
    .unwrap();
    assert_eq!(core.computer_use_config().unwrap().mode, ComputerMode::Off);
    assert_eq!(core.voice_config().unwrap(), custom_voice);

    // Re-enable computer_use, then toggle streaming_voice off and on: computer_use stays intact.
    let expected_cu = core
        .set_computer_use_config(ComputerUseConfig {
            enabled: true,
            mode: ComputerMode::Controlled,
            pointer_pause: true,
            double_esc_abort: false,
        })
        .unwrap();

    let voice_off = core
        .toggle_plugin(
            "streaming_voice",
            PluginToggleRequest {
                enabled: false,
                config: Some(json!({ "hotkey": "Command+Shift+V" })),
            },
        )
        .unwrap();
    assert!(!voice_off.enabled);
    assert_eq!(core.voice_config().unwrap().hotkey, "Command+Shift+V");
    assert_eq!(core.computer_use_config().unwrap(), expected_cu);

    let voice_on = core
        .toggle_plugin(
            "streaming_voice",
            PluginToggleRequest {
                enabled: true,
                config: None,
            },
        )
        .unwrap();
    assert!(voice_on.enabled);
    assert_eq!(core.computer_use_config().unwrap(), expected_cu);
}

#[test]
fn discover_from_roots_finds_antigravity_claude_mcp_and_connectors_without_leaking_secrets() {
    let dir = TempDir::new();
    let profile = dir.path().join("profile");
    let home = dir.path().join("home");

    // 1. Antigravity plugin fixture
    let ag_plugin = profile.join("config/plugins/code-helper");
    std::fs::create_dir_all(ag_plugin.join(".antigravity-plugin")).unwrap();
    std::fs::write(
        ag_plugin.join(".antigravity-plugin/plugin.json"),
        r#"{"name":"Code Helper","description":"Helps write code"}"#,
    )
    .unwrap();

    // 2. Claude plugin fixture via installed_plugins.json
    let claude_plugins = home.join(".claude/plugins");
    let claude_install = claude_plugins.join("cache/reviewer");
    std::fs::create_dir_all(&claude_plugins).unwrap();
    std::fs::create_dir_all(claude_install.join(".claude-plugin")).unwrap();
    std::fs::write(
        claude_install.join(".claude-plugin/plugin.json"),
        r#"{"name":"PR Reviewer","description":"Reviews pull requests"}"#,
    )
    .unwrap();
    std::fs::write(
        claude_plugins.join("installed_plugins.json"),
        json!({
            "plugins": {
                "reviewer@official": [
                    { "scope": "user", "installPath": claude_install }
                ]
            }
        })
        .to_string(),
    )
    .unwrap();

    // 3. Claude .claude.json MCP server with secret env values that MUST NOT appear
    let secret_env_val = format!("{}-{}", "sk", "supersecret1234567890abcdef");
    let secret_header_val = format!("{} {}", "Bearer", "topsecrettokenvalue12345");
    std::fs::write(
        home.join(".claude.json"),
        json!({
            "mcpServers": {
                "context7": {
                    "command": "npx",
                    "args": ["-y", "@upstash/context7-mcp"],
                    "env": {
                        "API_KEY": secret_env_val
                    },
                    "headers": {
                        "Authorization": secret_header_val
                    }
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    // 4. Codex config.toml MCP server with env subtable that MUST NOT leak
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    std::fs::write(
        home.join(".codex/config.toml"),
        format!(
            "[mcp_servers.linear_mcp]\ncommand = \"npx\"\n[mcp_servers.linear_mcp.env]\nLINEAR_KEY = \"{secret_env_val}\"\n"
        ),
    )
    .unwrap();

    let connectors = vec![TrackerConnection {
        tracker: TrackerKind::Linear,
        host: None,
        scopes: vec!["ENG".into()],
    }];

    let discovered = discover_from_roots(Some(&profile), Some(&home), &connectors);
    let ids: Vec<&str> = discovered.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "antigravity:code-helper",
            "claude:reviewer",
            "connector:linear",
            "mcp:context7",
            "mcp:linear_mcp",
        ]
    );

    let serialized = serde_json::to_string(&discovered).unwrap();
    assert!(!serialized.contains(&secret_env_val));
    assert!(!serialized.contains(&secret_header_val));
    assert!(!serialized.contains("API_KEY"));
    assert!(!serialized.contains("LINEAR_KEY"));
    assert!(!serialized.contains("Authorization"));

    let mcp = discovered.iter().find(|p| p.id == "mcp:context7").unwrap();
    assert_eq!(mcp.group, PluginGroup::Installed);
    assert_eq!(mcp.source, "mcp");
    assert_eq!(mcp.status_badge.as_deref(), Some("MCP"));
    assert_eq!(mcp.settings_route.as_deref(), Some("#/plugins/mcp"));
    assert!(mcp.always_enableable);
}

#[test]
fn list_computer_history_redacts_sensitive_targets() {
    let dir = TempDir::new();
    let core = test_core(&dir);

    let short_secret = ["pass", "123"].join("");
    let long_secret = ["tok", "ABCDEFGHIJKLMN123456"].join("_");
    core.store
        .append_audit(&AuditRecord {
            actor: "engine:codex".into(),
            action: "computer.act".into(),
            target: format!("type password={short_secret} token={long_secret} into Safari"),
            decision: Some(PolicyEffect::Allow),
            source: "gateway".into(),
            thread_id: Some("thread_1".into()),
            run_id: Some("run_1".into()),
            detail: json!({
                "app_id": "com.apple.Safari",
                "action": "type_text",
                "app_consent": "always_allow"
            }),
        })
        .unwrap();

    let history = core.list_computer_history(None, 20).unwrap();
    assert_eq!(history.len(), 1);
    let entry = &history[0];
    assert_eq!(entry.app_id.as_deref(), Some("com.apple.Safari"));
    assert_eq!(entry.action, "type_text");
    assert_eq!(entry.decision, "always_allow");
    assert_eq!(entry.thread_id.as_deref(), Some("thread_1"));
    assert!(!entry.target.contains(&short_secret));
    assert!(!entry.target.contains(&long_secret));
}

#[test]
fn validation_and_sub_apis_work_as_specified() {
    let dir = TempDir::new();
    let core = test_core(&dir);

    let err = core
        .set_voice_config(VoiceConfig {
            hotkey: "   ".into(),
            ..VoiceConfig::default()
        })
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));
    for valid in [
        "Option+Space",
        "Option+Enter",
        "Option+ArrowUp",
        "Option+F1",
        "Option+F24",
    ] {
        core.set_voice_config(VoiceConfig {
            hotkey: valid.into(),
            ..VoiceConfig::default()
        })
        .unwrap_or_else(|err| panic!("{valid} should be accepted: {err:?}"));
    }
    for invalid in [
        "Space",
        "Option+Banana",
        "Option+Shift",
        "Option+Space+V",
        "Option+Return",
        "Option+Up",
        "Option+Down",
        "Option+Left",
        "Option+Right",
        "Option+F01",
        "Option+F25",
    ] {
        let err = core
            .set_voice_config(VoiceConfig {
                hotkey: invalid.into(),
                ..VoiceConfig::default()
            })
            .unwrap_err();
        assert!(
            matches!(err, CoreError::Invalid(_)),
            "{invalid} should be rejected"
        );
    }
    let err = core
        .toggle_plugin(
            "streaming_voice",
            PluginToggleRequest {
                enabled: true,
                config: Some(json!({ "hotkey": "Option+Up" })),
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));

    let err = core
        .toggle_plugin(
            "does_not_exist",
            PluginToggleRequest {
                enabled: true,
                config: None,
            },
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::NotFound(_)));

    // Generic plugin state toggle persists in overview.
    let labs = core
        .toggle_plugin(
            "labs",
            PluginToggleRequest {
                enabled: true,
                config: Some(json!({ "preview": true })),
            },
        )
        .unwrap();
    assert!(labs.enabled);
    let overview = core.plugins_overview().unwrap();
    assert!(
        overview
            .plugins
            .iter()
            .find(|p| p.id == "labs")
            .unwrap()
            .enabled
    );

    // Permissions return without subprocesses.
    let perms = core.computer_permissions();
    assert!(!perms.accessibility);
    assert!(!perms.screen_recording);
    assert!(!perms.microphone);
    assert_eq!(perms.platform, std::env::consts::OS);

    // Grants CRUD works via Core facade.
    let grant = core
        .upsert_computer_grant(UpsertAppConsentGrantRequest {
            app_id: "com.apple.Safari".into(),
            bundle_or_aumid: "com.apple.Safari".into(),
            display_name: "Safari".into(),
            icon_data_url: None,
            decision: AppConsentDecision::AllowOnce,
        })
        .unwrap();
    assert_eq!(grant.app_id, "com.apple.Safari");
    assert_eq!(core.list_computer_grants().unwrap().len(), 1);
    assert!(core.delete_computer_grant("com.apple.Safari").unwrap());
    assert!(core.list_computer_grants().unwrap().is_empty());

    // Voice status reflects BuiltinSherpa defaults.
    let status = core.voice_status().unwrap();
    assert_eq!(status.engine, VoiceEngineKind::BuiltinSherpa);
    assert_eq!(
        status.model_name.as_deref(),
        Some("sherpa-onnx-streaming-zipformer-en")
    );
    assert!(!status.model_installed);
    assert!(!status.ready);
}

#[test]
fn discover_claude_plugins_skips_empty_relative_parent_and_escaping_install_paths() {
    let dir = TempDir::new();
    let home = dir.path().join("home");
    let claude_plugins = home.join(".claude/plugins");
    std::fs::create_dir_all(&claude_plugins).unwrap();

    // Outside directory with a valid manifest that must never be trusted via escapes.
    let outside = dir.path().join("outside-plugin");
    std::fs::create_dir_all(outside.join(".claude-plugin")).unwrap();
    std::fs::write(
        outside.join(".claude-plugin/plugin.json"),
        r#"{"name":"Outside","description":"Should not load"}"#,
    )
    .unwrap();

    // Relative target inside home that must still be rejected for being relative.
    let rel_target = home.join(".claude/plugins/cache/rel-plugin");
    std::fs::create_dir_all(rel_target.join(".claude-plugin")).unwrap();
    std::fs::write(
        rel_target.join(".claude-plugin/plugin.json"),
        r#"{"name":"Relative","description":"Should not load"}"#,
    )
    .unwrap();

    // Valid absolute and tilde-prefixed install paths inside ~/.claude/plugins.
    let valid_abs = claude_plugins.join("cache/valid-abs");
    std::fs::create_dir_all(valid_abs.join(".claude-plugin")).unwrap();
    std::fs::write(
        valid_abs.join(".claude-plugin/plugin.json"),
        r#"{"name":"Valid Abs","description":"Valid absolute plugin"}"#,
    )
    .unwrap();

    let valid_tilde = claude_plugins.join("cache/valid-tilde");
    std::fs::create_dir_all(valid_tilde.join(".claude-plugin")).unwrap();
    std::fs::write(
        valid_tilde.join(".claude-plugin/plugin.json"),
        r#"{"name":"Valid Tilde","description":"Valid tilde plugin"}"#,
    )
    .unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, claude_plugins.join("cache/sym-escape")).unwrap();
    }

    let parent_dotdot = claude_plugins.join("cache/../../outside-plugin");
    let mut plugins_map = serde_json::Map::new();
    plugins_map.insert("empty@m".into(), json!([{ "installPath": "" }]));
    plugins_map.insert("blank@m".into(), json!([{ "installPath": "   " }]));
    plugins_map.insert(
        "relative@m".into(),
        json!([{ "installPath": "cache/rel-plugin" }]),
    );
    plugins_map.insert(
        "dotdot-raw@m".into(),
        json!([{ "installPath": "~/../outside-plugin" }]),
    );
    plugins_map.insert(
        "dotdot-abs@m".into(),
        json!([{ "installPath": parent_dotdot }]),
    );
    plugins_map.insert("outside-abs@m".into(), json!([{ "installPath": outside }]));
    #[cfg(unix)]
    plugins_map.insert(
        "sym-escape@m".into(),
        json!([{ "installPath": claude_plugins.join("cache/sym-escape") }]),
    );
    plugins_map.insert("valid-abs@m".into(), json!([{ "installPath": valid_abs }]));
    plugins_map.insert(
        "valid-tilde@m".into(),
        json!([{ "installPath": "~/.claude/plugins/cache/valid-tilde" }]),
    );

    std::fs::write(
        claude_plugins.join("installed_plugins.json"),
        json!({ "plugins": plugins_map }).to_string(),
    )
    .unwrap();

    let discovered = discover_from_roots(None, Some(&home), &[]);
    let ids: Vec<&str> = discovered.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["claude:valid-abs", "claude:valid-tilde"]);
}

#[cfg(unix)]
#[test]
fn scan_manifest_subdirs_skips_symlink_escape_directories() {
    let dir = TempDir::new();
    let profile = dir.path().join("profile");
    let ag_plugins = profile.join("config/plugins");
    let valid = ag_plugins.join("good-plugin");
    std::fs::create_dir_all(valid.join(".antigravity-plugin")).unwrap();
    std::fs::write(
        valid.join(".antigravity-plugin/plugin.json"),
        r#"{"name":"Good Plugin","description":"Inside plugins root"}"#,
    )
    .unwrap();

    let outside = dir.path().join("outside-ag-plugin");
    std::fs::create_dir_all(outside.join(".antigravity-plugin")).unwrap();
    std::fs::write(
        outside.join(".antigravity-plugin/plugin.json"),
        r#"{"name":"Escaped Plugin","description":"Outside plugins root"}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(&outside, ag_plugins.join("escaped-link")).unwrap();

    let discovered = discover_from_roots(Some(&profile), None, &[]);
    let ids: Vec<&str> = discovered.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["antigravity:good-plugin"]);
}

#[cfg(unix)]
#[test]
fn scan_manifest_subdirs_skips_nested_manifest_symlink_escapes() {
    let dir = TempDir::new();
    let home = dir.path().join("home");
    let claude_plugins = home.join(".claude/plugins");
    let valid = claude_plugins.join("good-plugin");
    std::fs::create_dir_all(valid.join(".claude-plugin")).unwrap();
    std::fs::write(
        valid.join(".claude-plugin/plugin.json"),
        r#"{"name":"Good Claude","description":"Inside plugin dir"}"#,
    )
    .unwrap();

    let outside_manifest = dir.path().join("secret-plugin.json");
    std::fs::write(
        &outside_manifest,
        r#"{"name":"Escaped Manifest","description":"Outside plugin root"}"#,
    )
    .unwrap();

    let symlinked_manifest_plugin = claude_plugins.join("nested-escape");
    std::fs::create_dir_all(symlinked_manifest_plugin.join(".claude-plugin")).unwrap();
    std::os::unix::fs::symlink(
        &outside_manifest,
        symlinked_manifest_plugin.join(".claude-plugin/plugin.json"),
    )
    .unwrap();

    let discovered = discover_from_roots(None, Some(&home), &[]);
    let ids: Vec<&str> = discovered.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, vec!["claude:good-plugin"]);
}
