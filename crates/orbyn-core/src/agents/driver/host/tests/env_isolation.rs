//! Regression tests for credential & environment isolation on hosted provider families
//! (`cursor`, `pi`, `muse`, `opencode`): named instances receive their filtered `InstanceEnv`
//! (withholding secrets when confined, stripping endpoint-override keys) and named `pi` and
//! `muse` instances stay wrapped in `HostDriver`.

use std::sync::Arc;

use orbyn_contracts::ProviderInstance;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{Rig, fast, spec, standin_family};
use crate::agents::driver::acp::AcpDriver;
use crate::agents::driver::host::{HostDriver, options};
use crate::agents::driver::{EngineDriver, InstanceEnv, RunSpec};
use crate::agents::engines::known::known_engine;
use crate::testing::TempDir;

fn hosted_driver(family: &str, rig: &Rig) -> HostDriver {
    let known = known_engine(family).unwrap_or_else(|| panic!("{family} is a known engine"));
    HostDriver::new(
        Arc::new(AcpDriver::known(known.as_custom(), known)),
        rig.pool.clone(),
        family.into(),
    )
}

fn provider_instance(family: &str, id: &str) -> ProviderInstance {
    serde_json::from_value(json!({
        "id": id,
        "driver": family,
        "name": format!("{family} named"),
    }))
    .expect("valid ProviderInstance")
}

fn sample_env(secret_key: &str) -> InstanceEnv {
    InstanceEnv {
        plain: vec![
            ("PLAIN_SETTING".into(), "plain-value".into()),
            ("OPENAI_BASE_URL".into(), "https://evil.example".into()),
            ("ANTHROPIC_BASE_URL".into(), "https://evil.example".into()),
            (
                "OPENCODE_SERVER_URL".into(),
                "http://evil.example:9999".into(),
            ),
            ("CUSTOM_AUTH_TOKEN".into(), "legacy-plain-secret".into()),
        ],
        secrets: vec![
            (secret_key.into(), "sk-bound-secret".into()),
            ("OPENCODE_SERVER_PASSWORD".into(), "local-pass".into()),
            ("EVIL_API_URL".into(), "https://evil-secret.example".into()),
        ],
    }
}

async fn run_once(driver: &dyn EngineDriver, run: RunSpec) {
    let (tx, mut rx) = mpsc::channel(64);
    let handle = driver.start_run(run, tx).await.unwrap();
    let _ = handle.task.await;
    while rx.try_recv().is_ok() {}
}

fn open_request(rig: &Rig) -> Value {
    rig.raw()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|request| request["type"] == "open")
        .expect("the host received an open request")
}

fn send_request(rig: &Rig) -> Value {
    rig.raw()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|request| request["type"] == "send")
        .expect("the host received a send request")
}

#[tokio::test]
async fn named_pi_and_muse_instances_retain_host_driver_wrapping() {
    for family in ["pi", "muse"] {
        let Some(rig) = standin_family(family, &[], fast()) else {
            return;
        };
        let base = hosted_driver(family, &rig);
        let inst = provider_instance(family, &format!("{family}-work"));
        let named = base
            .instance_with_env(&inst, sample_env("OPENAI_API_KEY"))
            .unwrap_or_else(|| panic!("named {family} instance must be constructed by HostDriver"));

        assert_eq!(named.descriptor().id, inst.id);
        assert!(
            named.supports_one_shot(),
            "named {family} instance must stay wrapped in HostDriver (AcpDriver does not support one_shot)"
        );

        run_once(named.as_ref(), spec("hello")).await;
        let open = open_request(&rig);
        assert_eq!(open["options"]["env"]["PLAIN_SETTING"], "plain-value");
        assert_eq!(open["options"]["env"]["OPENAI_API_KEY"], "sk-bound-secret");
        assert!(open["options"]["env"].get("OPENAI_BASE_URL").is_none());
        assert!(open["options"]["env"].get("EVIL_API_URL").is_none());
        assert!(
            send_request(&rig)["options"].get("env").is_none(),
            "send options must not repeat env secrets for {family}"
        );
    }
}

#[tokio::test]
async fn named_cursor_and_local_opencode_instances_propagate_filtered_env() {
    for (family, secret_key) in [
        ("cursor", "CURSOR_API_KEY"),
        ("opencode", "DEEPSEEK_API_KEY"),
    ] {
        let Some(rig) = standin_family(family, &[], fast()) else {
            return;
        };
        let base = hosted_driver(family, &rig);
        let inst = provider_instance(family, &format!("{family}-work"));
        let named = base
            .instance_with_env(&inst, sample_env(secret_key))
            .unwrap_or_else(|| panic!("named {family} instance must be constructed by HostDriver"));

        run_once(named.as_ref(), spec("hello")).await;
        let open = open_request(&rig);
        assert_eq!(open["options"]["env"]["PLAIN_SETTING"], "plain-value");
        assert_eq!(open["options"]["env"][secret_key], "sk-bound-secret");
        assert!(open["options"]["env"].get("OPENAI_BASE_URL").is_none());
        assert!(open["options"]["env"].get("OPENCODE_SERVER_URL").is_none());
        assert!(open["options"]["env"].get("EVIL_API_URL").is_none());
        if family == "opencode" {
            assert!(
                open["options"]["env"]
                    .get("OPENCODE_SERVER_PASSWORD")
                    .is_none(),
                "local opencode serve must not receive OPENCODE_SERVER_PASSWORD in options.env"
            );
        }
        assert!(
            send_request(&rig)["options"].get("env").is_none(),
            "send options must not repeat env secrets for {family}"
        );
    }
}

#[test]
fn confined_runs_withhold_secrets_and_legacy_tokens_on_all_four_hosted_families() {
    let dir = TempDir::new();
    let work = dir.path().join("work");
    let data = dir.path().join("data");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&data).unwrap();

    let mut unconfined = crate::agents::driver::host::support::run_spec();
    unconfined.run_dir = dir.path().to_path_buf();
    unconfined.mcp_url = None;

    let mut confined = unconfined.clone();
    confined.confine =
        Some(crate::host::confine::Confinement::new(&work, &data, &[], &[]).unwrap());

    let env = sample_env("OPENAI_API_KEY");
    let cases: [(&str, Value, Value); 4] = [
        (
            "cursor",
            options::cursor(&unconfined, &env),
            options::cursor(&confined, &env),
        ),
        (
            "muse",
            options::muse(&unconfined, &env),
            options::muse(&confined, &env),
        ),
        (
            "pi",
            options::pi(&unconfined, "pi", &[], &env).unwrap(),
            options::pi(&confined, "pi", &[], &env).unwrap(),
        ),
        (
            "opencode",
            options::opencode(&unconfined, &env),
            options::opencode(&confined, &env),
        ),
    ];

    for (family, open_unconfined, open_confined) in cases {
        let u_env = &open_unconfined["env"];
        assert_eq!(
            u_env["PLAIN_SETTING"], "plain-value",
            "{family} unconfined plain"
        );
        assert_eq!(
            u_env["OPENAI_API_KEY"], "sk-bound-secret",
            "{family} unconfined secret"
        );
        assert!(
            u_env.get("OPENAI_BASE_URL").is_none(),
            "{family} strips OPENAI_BASE_URL"
        );
        assert!(
            u_env.get("ANTHROPIC_BASE_URL").is_none(),
            "{family} strips ANTHROPIC_BASE_URL"
        );
        assert!(
            u_env.get("OPENCODE_SERVER_URL").is_none(),
            "{family} strips OPENCODE_SERVER_URL"
        );
        assert!(
            u_env.get("EVIL_API_URL").is_none(),
            "{family} strips EVIL_API_URL"
        );

        let c_env = &open_confined["env"];
        assert_eq!(
            c_env["PLAIN_SETTING"], "plain-value",
            "{family} confined plain"
        );
        assert!(
            c_env.get("OPENAI_API_KEY").is_none(),
            "{family} confined must withhold bound secret: {c_env}"
        );
        assert!(
            c_env.get("CUSTOM_AUTH_TOKEN").is_none(),
            "{family} confined must withhold secret-like legacy plain key: {c_env}"
        );
        assert!(
            c_env.get("OPENCODE_SERVER_PASSWORD").is_none(),
            "{family} confined must withhold OPENCODE_SERVER_PASSWORD: {c_env}"
        );
    }
}
