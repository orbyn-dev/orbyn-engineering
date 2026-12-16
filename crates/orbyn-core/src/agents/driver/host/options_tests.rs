use std::path::Path;

use orbyn_contracts::PermissionMode;
use serde_json::json;

use super::{ClaudeAccountOptions, claude, claude_with, muse};
use crate::agents::driver::host::support::run_spec;

#[test]
fn claude_options_carry_model_effort_mode_mcp_and_context() {
    let spec = run_spec();
    let options = claude(&spec, Some(Path::new("/usr/local/bin/claude")));
    let sdk = &options["sdk"];
    assert_eq!(sdk["model"], "sonnet");
    assert_eq!(sdk["effort"], "high");
    assert_eq!(sdk["permissionMode"], "default");
    assert_eq!(
        sdk["mcpServers"]["orbyn_engineering"],
        json!({"type":"http","url":"http://127.0.0.1:1/mcp/x"})
    );
    assert_eq!(sdk["systemPrompt"]["append"], "context");
    assert_eq!(options["claudePath"], "/usr/local/bin/claude");
}

#[test]
fn nothing_ever_skips_asking() {
    let mut spec = run_spec();
    for mode in orbyn_contracts::PermissionMode::ALL.iter().copied() {
        spec.mode = mode;
        let expected = if mode == PermissionMode::Auto
            && !crate::agents::driver::claude::parity::auto_mode::is_auto_mode_disabled(
                &spec.cwd, None,
            ) {
            "auto"
        } else {
            "default"
        };
        assert_eq!(claude(&spec, None)["sdk"]["permissionMode"], expected);
    }
}

#[test]
fn absent_choices_are_left_out_and_extra_folders_are_the_library() {
    let mut spec = run_spec();
    spec.model = None;
    spec.effort = None;
    spec.mcp_url = None;
    spec.context = "  ".into();
    let options = claude(&spec, None);
    let sdk = options["sdk"].as_object().unwrap();
    for key in ["model", "effort", "mcpServers", "systemPrompt"] {
        assert!(!sdk.contains_key(key), "{key} should be absent");
    }
    assert_eq!(sdk["additionalDirectories"], json!(["/workspace"]));
    assert!(options.get("claudePath").is_none());
}

#[test]
fn cursor_options_carry_model_mode_runtime_policy_and_mcp() {
    let mut spec = run_spec();
    spec.model = Some("composer-2.5".into());
    spec.mode = PermissionMode::Supervised;
    let options = super::cursor(&spec);
    assert_eq!(options["model"], json!({"id": "composer-2.5"}));
    assert_eq!(options["mode"], "agent");
    assert_eq!(options["runtimeMode"], "supervised");
    assert_eq!(options["autoReview"], true);
    assert_eq!(options["expandWorkspaceMcp"], false);
    assert_eq!(
        options["local"]["sandboxOptions"]["enabled"],
        json!(!cfg!(windows))
    );
    assert_eq!(
        options["mcpServers"]["orbyn_engineering"],
        json!({"type": "http", "url": "http://127.0.0.1:1/mcp/x"})
    );
    assert!(
        options.get("context").is_none(),
        "the Cursor SDK takes no context option"
    );

    spec.mcp_url = None;
    assert!(super::cursor(&spec).get("mcpServers").is_none());
}

#[test]
fn muse_options_carry_model_effort_mode_sandbox_and_mcp_url() {
    let mut spec = run_spec();
    spec.model = Some("muse-spark-1.3-contributor".into());
    spec.mode = PermissionMode::Supervised;
    assert_eq!(
        muse(&spec),
        json!({
            "model": "muse-spark-1.3-contributor",
            "effort": "high",
            "mode": "supervised",
            "disableSandbox": false,
            "mcpUrl": "http://127.0.0.1:1/mcp/x",
        })
    );

    spec.mode = PermissionMode::Auto;
    let auto_opts = muse(&spec);
    assert_eq!(auto_opts["mode"], "auto");
    assert_eq!(auto_opts["disableSandbox"], false);

    spec.mode = PermissionMode::FullAccess;
    spec.mcp_url = None;
    let full_opts = muse(&spec);
    assert_eq!(full_opts["mode"], "full-access");
    assert_eq!(full_opts["disableSandbox"], true);
    assert!(full_opts.get("mcpUrl").is_none());
}

#[test]
fn opencode_options_carry_model_effort_mcp_disabled_skills_and_compaction() {
    let mut spec = run_spec();
    spec.model = Some("anthropic/claude-sonnet-4".into());
    let options = super::opencode(&spec);
    assert_eq!(
        options,
        json!({
            "model": "anthropic/claude-sonnet-4",
            "effort": "high",
            "mcpUrl": "http://127.0.0.1:1/mcp/x",
            "disableBackgroundCompaction": true,
        })
    );
    assert!(options.get("disabledSkills").is_none());

    spec.options
        .insert("disabledSkills".into(), "skill-a, skill-b".into());
    spec.options
        .insert("disableBackgroundCompaction".into(), "false".into());
    spec.mcp_url = None;
    let custom = super::opencode(&spec);
    assert_eq!(custom["disabledSkills"], json!(["skill-a", "skill-b"]));
    assert_eq!(custom["disableBackgroundCompaction"], false);
    assert!(custom.get("mcpUrl").is_none());
}

#[test]
fn opencode_options_carry_a_connections_server_url_only_when_declared() {
    let mut spec = run_spec();
    spec.mcp_url = None;
    assert!(
        super::opencode(&spec).get("serverUrl").is_none(),
        "an unbound OpenCode connection leaves serverUrl out so the host starts its local server"
    );
    spec.server_url = Some(" http://127.0.0.1:4096 ".into());
    assert_eq!(
        super::opencode(&spec)["serverUrl"],
        "http://127.0.0.1:4096",
        "a declared server URL reaches the OpenCode open options"
    );
    spec.server_url = Some("   ".into());
    assert!(
        super::opencode(&spec).get("serverUrl").is_none(),
        "a blank URL is not a declared server"
    );
}

#[test]
fn claude_options_carry_a_connections_env_over_the_account_defaults() {
    let spec = run_spec();
    let cfg = crate::testing::TempDir::new();
    let env = vec![
        (
            "ANTHROPIC_API_KEY".to_owned(),
            "sk-instance-test".to_owned(),
        ),
        ("PLAIN_SETTING".to_owned(), "plain-value".to_owned()),
    ];
    let options = claude_with(
        &spec,
        None,
        false,
        None,
        ClaudeAccountOptions {
            config_dir: Some(cfg.path()),
            base_url: Some("https://router.example"),
            router_token: Some("robot-token"),
            extra_env: &env,
        },
    );
    let sdk = &options["sdk"]["env"];
    assert_eq!(
        sdk["ANTHROPIC_API_KEY"], "sk-instance-test",
        "the connection's own API key secret wins over the router's empty key"
    );
    assert_eq!(sdk["PLAIN_SETTING"], "plain-value");
    assert_eq!(sdk["ANTHROPIC_AUTH_TOKEN"], "robot-token");
}

#[test]
fn pi_options_validate_launch_arguments() {
    let dir = crate::testing::TempDir::new();
    let mut spec = run_spec();
    spec.run_dir = dir.path().to_path_buf();
    spec.mcp_url = None;
    let valid = vec!["--account".into(), "work".into(), "--offline".into()];
    let options = super::pi(&spec, "/people/bin/pi", &valid).unwrap();
    assert_eq!(options["args"], json!(["--account", "work", "--offline"]));

    for bad in [
        vec!["--mode".into(), "json".into()],
        vec!["-e".into(), "/tmp/ext.mjs".into()],
        vec!["--provider".into(), "openrouter".into()],
    ] {
        assert!(super::pi(&spec, "pi", &bad).is_err(), "{bad:?}");
    }
}

#[test]
fn deepseek_acp_options_emit_permission_mode_env_model_effort_and_mcp_servers() {
    let known = crate::agents::engines::known::known_engine("deepseek").unwrap();
    let mut custom = known.as_custom();
    custom.target = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let agent = crate::agents::driver::host::acp::HostAcpAgent::for_engine(&custom, Some(known));
    let mut spec = run_spec();
    spec.model = Some("deepseek-reasoner".into());
    spec.effort = Some("xhigh".into());

    for (mode, expected_env) in [
        (PermissionMode::Supervised, "workspace-write"),
        (PermissionMode::AutoEdits, "workspace-write"),
        (PermissionMode::Auto, "workspace-write"),
        (PermissionMode::FullAccess, "danger-full-access"),
    ] {
        spec.mode = mode;
        let options = super::acp(&spec, &agent).unwrap();
        assert_eq!(options["agent"]["id"], "deepseek");
        assert_eq!(options["agent"]["args"], json!(["--profile", "acp"]));
        assert_eq!(
            options["agent"]["env"]["DSH_PERMISSION_MODE"], expected_env,
            "{mode:?}"
        );
        assert_eq!(options["model"], "deepseek-reasoner");
        assert_eq!(options["effort"], "xhigh");
        let mcp = options["mcpServers"].as_array().unwrap();
        assert_eq!(mcp.len(), 1);
        assert_eq!(mcp[0]["name"], "orbyn_engineering");
    }
}

#[test]
fn claude_with_sets_config_dir_and_router_env_in_sdk_env() {
    let dir = crate::testing::TempDir::new();
    let cfg = dir.path().join("claude-work");
    std::fs::create_dir_all(&cfg).unwrap();

    let spec = run_spec();
    let options = claude_with(
        &spec,
        None,
        false,
        None,
        ClaudeAccountOptions {
            config_dir: Some(&cfg),
            base_url: Some("https://openrouter.ai/api"),
            router_token: Some("sk-router-test"),
            ..Default::default()
        },
    );
    let sdk = &options["sdk"];
    assert_eq!(
        sdk["env"]["CLAUDE_CONFIG_DIR"],
        cfg.to_string_lossy().as_ref()
    );
    assert_eq!(
        sdk["env"]["ANTHROPIC_BASE_URL"],
        "https://openrouter.ai/api"
    );
    assert_eq!(sdk["env"]["ANTHROPIC_API_KEY"], "");
    assert_eq!(sdk["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-router-test");
    assert!(
        !sdk["settings"].to_string().contains("sk-router-test"),
        "router token must never be serialized into settings"
    );

    let work = dir.path().join("work");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&data).unwrap();
    let mut confined_spec = run_spec();
    confined_spec.confine =
        Some(crate::host::confine::Confinement::new(&work, &data, &[], &[]).unwrap());
    let confined = claude_with(
        &confined_spec,
        None,
        false,
        None,
        ClaudeAccountOptions {
            config_dir: Some(&cfg),
            base_url: Some("https://openrouter.ai/api"),
            router_token: Some("sk-router-test"),
            ..Default::default()
        },
    );
    assert_eq!(
        confined["sdk"]["env"]["ANTHROPIC_BASE_URL"],
        "https://openrouter.ai/api"
    );
    assert_eq!(confined["sdk"]["env"]["ANTHROPIC_API_KEY"], "");
    assert!(
        confined["sdk"]["env"].get("ANTHROPIC_AUTH_TOKEN").is_none(),
        "confined runs must never receive ANTHROPIC_AUTH_TOKEN"
    );
}

#[test]
fn acp_options_forward_config_mode_for_kiro_agent_picker() {
    let known = crate::agents::engines::known::known_engine("kiro").unwrap();
    let mut custom = known.as_custom();
    custom.target = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let agent = crate::agents::driver::host::acp::HostAcpAgent::for_engine(&custom, Some(known));
    let mut spec = run_spec();
    spec.options.insert("config:mode".into(), "reviewer".into());
    let options = super::acp(&spec, &agent).unwrap();
    assert_eq!(options["mode"], "reviewer");

    spec.options
        .insert(crate::agents::selection::MODE.into(), "architect".into());
    let options = super::acp(&spec, &agent).unwrap();
    assert_eq!(options["mode"], "architect");
}
