use std::path::Path;

use orbyn_contracts::PermissionMode;
use serde_json::json;

use super::{claude, muse};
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
        assert_eq!(claude(&spec, None)["sdk"]["permissionMode"], "default");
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
fn muse_options_are_model_and_effort_only() {
    let mut spec = run_spec();
    spec.model = Some("muse-spark-1.3-contributor".into());
    assert_eq!(
        muse(&spec),
        json!({"model": "muse-spark-1.3-contributor", "effort": "high"})
    );

    spec.mode = PermissionMode::FullAccess;
    let options = muse(&spec);
    assert!(
        options.get("mode").is_none(),
        "the host states the ask mode; the core never sends one that skips approvals"
    );
}

#[test]
fn pi_options_validate_launch_arguments() {
    let mut spec = run_spec();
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
