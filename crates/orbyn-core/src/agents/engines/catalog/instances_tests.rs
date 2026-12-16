use super::*;
use serde_json::json;

fn tier(id: &str) -> Option<EngineTier> {
    match id {
        "claude" => Some(EngineTier::Native),
        "kimi" | "pi" => Some(EngineTier::Acp),
        _ => None,
    }
}

fn list(value: Value) -> Vec<ProviderInstance> {
    parse(&value).unwrap()
}

#[test]
fn a_plain_instance_is_on_unless_it_says_otherwise() {
    let parsed = list(json!([{ "id": "work", "driver": "claude" }]));
    assert!(parsed[0].enabled);
    assert!(check(&parsed, tier).is_ok());
}

#[test]
fn refuses_what_could_not_launch_as_written() {
    let refused = [
        json!([{ "id": "claude", "driver": "claude" }]),
        json!([{ "id": "a", "driver": "nothing" }]),
        json!([{ "id": "a/b", "driver": "claude" }]),
        json!([{ "id": "a", "driver": "claude" }, { "id": "a", "driver": "kimi" }]),
        json!([{ "id": "a", "driver": "claude", "program": " " }]),
        json!([{ "id": "a", "driver": "kimi", "args": ["x\u{0}"] }]),
    ];
    for value in refused {
        assert!(check(&list(value.clone()), tier).is_err(), "{value}");
    }
}

#[test]
fn only_an_acp_style_engine_takes_arguments() {
    let flagged = list(json!([{ "id": "a", "driver": "claude", "args": ["--bare"] }]));
    assert!(check(&flagged, tier).is_err());
    let agent = list(json!([{ "id": "a", "driver": "kimi", "args": ["--profile", "x"] }]));
    assert!(check(&agent, tier).is_ok());
}

#[test]
fn local_acp_instances_keep_their_own_executable_and_literal_arguments() {
    let local = list(json!([{
        "id": "local-work", "driver": "_local_acp", "program": "agent-command",
        "args": ["--profile", "work with spaces", ""]
    }]));
    assert!(check(&local, tier).is_ok());
    assert_eq!(local[0].args, ["--profile", "work with spaces", ""]);
    assert!(
        check(&local, |id| if id == LOCAL_ACP_DRIVER {
            Some(EngineTier::Acp)
        } else {
            tier(id)
        })
        .is_err(),
        "a legacy engine must not be silently reinterpreted"
    );
    for value in [
        json!([{ "id": "work", "driver": "_local_acp" }]),
        json!([{ "id": "work", "driver": "_local_acp", "program": " " }]),
        json!([{ "id": "work", "driver": "_local_acp", "program": "a\u{0}b" }]),
    ] {
        assert!(check(&list(value.clone()), tier).is_err(), "{value}");
    }
}

#[test]
fn auto_compact_window_is_claude_only_and_bounded() {
    let ok = |value: Value| check(&list(value), tier).is_ok();
    for window in ["", "100000", "300000", "999999", "1000000"] {
        assert!(
            ok(json!([{ "id": "a", "driver": "claude", "auto_compact_window": window }])),
            "{window:?}"
        );
    }
    for window in [
        "99999", "1000001", "12345a", "0123456", " 300000", "3e5", "-300000",
    ] {
        assert!(
            !ok(json!([{ "id": "a", "driver": "claude", "auto_compact_window": window }])),
            "{window:?}"
        );
    }
    assert!(!ok(
        json!([{ "id": "a", "driver": "kimi", "auto_compact_window": "300000" }])
    ));
}

#[test]
fn pi_instances_validate_launch_arguments() {
    for args in [
        json!([]),
        json!([
            "--provider",
            "openrouter",
            "--model",
            "deepseek/v4",
            "--thinking=high"
        ]),
        json!(["--account", "work", "--no-extensions", "--offline"]),
    ] {
        let parsed = list(json!([{ "id": "pi-work", "driver": "pi", "args": args }]));
        assert!(check(&parsed, tier).is_ok(), "{args}");
    }

    for args in [
        json!(["--mode", "json"]),
        json!(["--session=/tmp/s.jsonl"]),
        json!(["--api-key", "secret"]),
        json!(["--approve"]),
        json!(["--extension", "/tmp/ext.mjs"]),
        json!(["-e", "/tmp/ext.mjs"]),
        json!(["--extension=/tmp/ext.mjs"]),
        json!(["--provider", "openrouter"]),
        json!(["--", "prompt"]),
        json!(["hello"]),
        json!(["-z"]),
    ] {
        let parsed = list(json!([{ "id": "pi-work", "driver": "pi", "args": args }]));
        assert!(check(&parsed, tier).is_err(), "{args}");
    }

    // Other ACP instances continue to pass their own arbitrary arguments.
    let kimi = list(
        json!([{ "id": "kimi-work", "driver": "kimi", "args": ["--mode", "json", "-e", "x"] }]),
    );
    assert!(check(&kimi, tier).is_ok());
}

#[test]
fn environment_rejects_dangerous_and_secret_like_keys_and_enforces_caps() {
    let ok = list(json!([{
        "id": "work",
        "driver": "kimi",
        "environment": { "OLLAMA_HOST": "http://127.0.0.1:11434", "LOG_LEVEL": "debug" }
    }]));
    assert!(check(&ok, tier).is_ok());

    for dangerous in [
        "PATH",
        "HOME",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "ORBYN_API_URL",
        "NODE_OPTIONS",
        "PYTHONPATH",
        "CURSOR_API_KEY",
    ] {
        let parsed = list(json!([{
            "id": "work",
            "driver": "kimi",
            "environment": { dangerous: "val" }
        }]));
        assert!(check(&parsed, tier).is_err(), "expected reject {dangerous}");
    }

    for secret_key in [
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "GITHUB_TOKEN",
        "CLIENT_SECRET",
        "OPENCODE_SERVER_PASSWORD",
        "SERVER_PASSWORD",
        "MY_CREDENTIAL",
        "SSH_PRIVATE_KEY",
        "AUTHORIZATION",
        "COOKIE",
    ] {
        let parsed = list(json!([{
            "id": "work",
            "driver": "kimi",
            "environment": { secret_key: "super-secret-value" }
        }]));
        let err = check(&parsed, tier).unwrap_err();
        assert!(
            !err.to_string().contains("super-secret-value"),
            "error must never echo secret value"
        );
    }

    // Value length cap and NUL byte rejection.
    let nul_val = list(json!([{
        "id": "work",
        "driver": "kimi",
        "environment": { "CUSTOM_OPT": "a\u{0}b" }
    }]));
    assert!(check(&nul_val, tier).is_err());

    let too_many: serde_json::Map<String, Value> = (0..=MAX_ENV_VARS)
        .map(|i| (format!("OPT_{i}"), json!("v")))
        .collect();
    let capped = list(json!([{
        "id": "work",
        "driver": "kimi",
        "environment": too_many
    }]));
    assert!(check(&capped, tier).is_err());
}

#[test]
fn extended_fields_validate_bounds_and_formats() {
    let valid = list(json!([{
        "id": "enterprise-oc",
        "driver": "kimi",
        "projects": ["proj-a", "proj-b"],
        "server_url": "https://opencode.internal:4096/api",
        "auth_method": "device_code",
        "gcp_project": "example.com:my-proj-1",
        "gcp_location": "us-central1",
        "launch_args": ["--verbose"]
    }]));
    assert!(check(&valid, tier).is_ok());

    for bad_url in [
        "ftp://example.com",
        "https://user:pass@example.com",
        "https://token@example.com",
        "http://@example.com",
        "http://example.com/with space",
        "",
    ] {
        let parsed = list(json!([{
            "id": "oc",
            "driver": "kimi",
            "server_url": bad_url
        }]));
        assert!(check(&parsed, tier).is_err(), "expected reject {bad_url:?}");
    }

    for bad_auth in ["", "OAuth", "api key", "a/b", &"a".repeat(33)] {
        let parsed = list(json!([{
            "id": "oc",
            "driver": "kimi",
            "auth_method": bad_auth
        }]));
        assert!(
            check(&parsed, tier).is_err(),
            "expected reject {bad_auth:?}"
        );
    }

    // Native engines reject launch_args just like args.
    let native_launch = list(json!([{
        "id": "cl",
        "driver": "claude",
        "launch_args": ["--bare"]
    }]));
    assert!(check(&native_launch, tier).is_err());

    // Projects cap.
    let too_many_projects: Vec<String> = (0..=MAX_PROJECTS).map(|i| format!("p-{i}")).collect();
    let proj_cap = list(json!([{
        "id": "oc",
        "driver": "kimi",
        "projects": too_many_projects
    }]));
    assert!(check(&proj_cap, tier).is_err());

    // GCP project and location validation.
    let bad_gcp = list(json!([{
        "id": "ag",
        "driver": "kimi",
        "gcp_project": "bad project!"
    }]));
    assert!(check(&bad_gcp, tier).is_err());

    let bad_loc = list(json!([{
        "id": "ag",
        "driver": "kimi",
        "gcp_location": "us/central1"
    }]));
    assert!(check(&bad_loc, tier).is_err());
}

#[test]
fn claude_config_dir_and_base_url_are_validated_and_claude_only() {
    let ok = |value: Value| check(&list(value), tier).is_ok();
    assert!(ok(json!([{
        "id": "work",
        "driver": "claude",
        "config_dir": "~/.claude-work",
        "base_url": "https://openrouter.ai/api"
    }])));
    assert!(ok(json!([{
        "id": "local-proxy",
        "driver": "claude",
        "base_url": "http://localhost:8787"
    }])));
    assert!(ok(json!([{
        "id": "local-ip",
        "driver": "claude",
        "base_url": "http://127.0.0.1:4000/v1"
    }])));

    for bad in [
        json!([{ "id": "work", "driver": "kimi", "config_dir": "~/.claude-work" }]),
        json!([{ "id": "work", "driver": "claude", "config_dir": "   " }]),
        json!([{ "id": "work", "driver": "claude", "config_dir": "/tmp/a\u{0}b" }]),
        json!([{ "id": "work", "driver": "kimi", "base_url": "https://example.com" }]),
        json!([{ "id": "work", "driver": "claude", "base_url": "http://example.com" }]),
        json!([{ "id": "work", "driver": "claude", "base_url": "ftp://example.com" }]),
        json!([{ "id": "work", "driver": "claude", "base_url": "https://user:pass@example.com" }]),
        json!([{ "id": "work", "driver": "claude", "base_url": "" }]),
    ] {
        assert!(!ok(bad.clone()), "{bad}");
    }
}
