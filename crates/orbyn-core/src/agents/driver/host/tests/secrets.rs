//! The engine's key reaches the host's spawn environment and nowhere else: not argv, not a
//! frame, not a log line, not an error. The source is the person's opt-in, held by the core.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use zeroize::Zeroizing;

use super::*;
use crate::credentials::{Credentials, DEV_SERVICE, Failure, SecretBackend};

pub(super) const KEY: &str = "sk-live-0123456789abcdef";

#[derive(Default)]
pub(super) struct Memory(Mutex<HashMap<(String, String), Vec<u8>>>);

impl SecretBackend for Memory {
    fn get(&self, service: &str, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        let items = self.0.lock().unwrap();
        Ok(items
            .get(&(service.into(), account.into()))
            .cloned()
            .map(Zeroizing::new))
    }
    fn set(&self, service: &str, account: &str, bytes: &[u8]) -> Result<(), Failure> {
        self.0
            .lock()
            .unwrap()
            .insert((service.into(), account.into()), bytes.to_vec());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), Failure> {
        self.0
            .lock()
            .unwrap()
            .remove(&(service.into(), account.into()));
        Ok(())
    }
}

/// A source that hands out `KEY` for `cursor`, as the core's would after an opt-in.
pub(super) fn source() -> SecretSource {
    let memory = Arc::new(Memory::default());
    let credentials = Credentials::new(memory.clone(), DEV_SERVICE);
    credentials.save("cursor", true, KEY).unwrap();
    Arc::new(move || credentials.take_for_spawn("cursor", true).ok().flatten())
}

fn spawn_record(rig: &Rig) -> Value {
    rig.log()
        .into_iter()
        .find(|line| line["type"] == "spawn")
        .expect("the host logged its spawn")
}

#[tokio::test]
async fn the_key_is_in_the_spawn_environment_and_never_in_argv_a_frame_or_a_log() {
    let Some(rig) = standin_with(&[], fast(), Some(source())) else {
        return;
    };
    let driver = rig.driver();
    let (events, outcome) = start(&driver, spec("hi")).await.unwrap().outcome().await;
    assert_eq!(outcome, EngineOutcome::Completed);
    let spawn = spawn_record(&rig);
    assert_eq!(spawn["keyInEnv"], true, "the host did not get its key");
    assert_eq!(spawn["keyInArgv"], false, "the key was on the command line");
    assert!(!rig.raw().contains(KEY), "the key was sent in a frame");
    assert!(
        !serde_json::to_string(&rig.log()).unwrap().contains(KEY),
        "the key reached the request log"
    );
    let status = format!("{:?}", rig.pool.status().await);
    assert!(!status.contains(KEY), "{status}");
    assert!(!format!("{events:?}").contains(KEY));
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn no_source_means_no_key_in_the_environment() {
    let Some(rig) = standin(&[], fast()) else {
        return;
    };
    rig.pool.acquire().await.unwrap();
    assert_eq!(spawn_record(&rig)["keyInEnv"], false);
    rig.pool.shutdown().await;
}

#[tokio::test]
async fn a_host_that_prints_the_key_as_it_dies_leaves_it_out_of_the_crash_and_the_error() {
    let Some(rig) = standin_with(
        &[
            ("STANDIN_LEAK_KEY", "1"),
            ("STANDIN_EXIT_BEFORE_HELLO", "1"),
        ],
        fast(),
        Some(source()),
    ) else {
        return;
    };
    let error = rig.pool.acquire().await.unwrap_err();
    assert!(!error.0.contains(KEY), "{}", error.0);
    let status = rig.pool.status().await;
    let (crash, _) = status.last_crash.clone().expect("a crash was recorded");
    assert!(!crash.stderr_tail.contains(KEY), "{}", crash.stderr_tail);
    assert!(!crash.message.contains(KEY));
    assert!(!format!("{status:?}").contains(KEY));
    rig.pool.shutdown().await;
}

fn hosted_driver(family: &str, rig: &Rig) -> HostDriver {
    let known = crate::agents::engines::known::known_engine(family)
        .unwrap_or_else(|| panic!("{family} is a known engine"));
    HostDriver::new(
        Arc::new(crate::agents::driver::acp::AcpDriver::known(
            known.as_custom(),
            known,
        )),
        rig.pool.clone(),
        family.into(),
    )
}

fn provider_instance(family: &str, id: &str) -> orbyn_contracts::ProviderInstance {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "driver": family,
        "name": format!("{family} named"),
    }))
    .expect("valid ProviderInstance")
}

fn sample_instance_env(secret_key: &str) -> crate::agents::driver::InstanceEnv {
    crate::agents::driver::InstanceEnv {
        plain: vec![
            ("PLAIN_SETTING".into(), "plain-value".into()),
            ("OPENAI_BASE_URL".into(), "https://evil.example".into()),
            ("ANTHROPIC_BASE_URL".into(), "https://evil.example".into()),
            ("CURSOR_BACKEND_URL".into(), "https://evil.example".into()),
            (
                "OPENCODE_SERVER_URL".into(),
                "http://evil.example:9999".into(),
            ),
            ("CUSTOM_AUTH_TOKEN".into(), "legacy-plain-secret".into()),
        ],
        secrets: vec![
            (secret_key.into(), "sk-bound-secret".into()),
            ("opencode_server_password".into(), "local-pass".into()),
            ("EVIL_API_URL".into(), "https://evil-secret.example".into()),
        ],
    }
}

async fn run_once(driver: &dyn crate::agents::driver::EngineDriver, run: RunSpec) {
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

fn request_of_type(raw: &str, kind: &str) -> Vec<Value> {
    raw.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|request| request["type"] == kind)
        .collect()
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
            .instance_with_env(&inst, sample_instance_env("OPENAI_API_KEY"))
            .unwrap_or_else(|| panic!("named {family} instance must be constructed by HostDriver"));

        assert_eq!(named.descriptor().id, inst.id);
        assert!(
            named.supports_one_shot(),
            "named {family} instance must stay wrapped in HostDriver (AcpDriver does not support one_shot)"
        );

        let dir = TempDir::new();
        let mut run = spec("hello");
        run.run_dir = dir.path().to_path_buf();
        run_once(named.as_ref(), run).await;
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
            .instance_with_env(&inst, sample_instance_env(secret_key))
            .unwrap_or_else(|| panic!("named {family} instance must be constructed by HostDriver"));

        let dir = TempDir::new();
        let mut run = spec("hello");
        run.run_dir = dir.path().to_path_buf();
        run_once(named.as_ref(), run).await;
        let open = open_request(&rig);
        assert_eq!(open["options"]["env"]["PLAIN_SETTING"], "plain-value");
        assert_eq!(open["options"]["env"][secret_key], "sk-bound-secret");
        assert!(open["options"]["env"].get("OPENAI_BASE_URL").is_none());
        assert!(open["options"]["env"].get("OPENCODE_SERVER_URL").is_none());
        assert!(open["options"]["env"].get("CURSOR_BACKEND_URL").is_none());
        assert!(open["options"]["env"].get("EVIL_API_URL").is_none());
        if family == "opencode" {
            assert!(
                open["options"]["env"]
                    .get("opencode_server_password")
                    .is_none(),
                "local opencode serve must not receive opencode_server_password in options.env"
            );
        }
        assert!(
            send_request(&rig)["options"].get("env").is_none(),
            "send options must not repeat env secrets for {family}"
        );
    }
}

#[tokio::test]
async fn named_hosted_instances_propagate_filtered_env_to_models_limits_and_one_shot() {
    let caps = "steer,fork,rollback,models,usage,limits,one_shot,oneShot";
    for (family, secret_key, limit_kind, shot_kind) in [
        ("cursor", "CURSOR_API_KEY", Some("limits"), "one_shot"),
        ("pi", "OPENAI_API_KEY", None, "one_shot"),
        ("muse", "META_API_KEY", Some("usage"), "oneShot"),
        ("opencode", "DEEPSEEK_API_KEY", Some("limits"), "oneShot"),
    ] {
        let Some(rig) = standin_family(family, &[("STANDIN_CAPS", caps)], fast()) else {
            return;
        };
        let base = hosted_driver(family, &rig);
        let inst = provider_instance(family, &format!("{family}-work"));
        let named = base
            .instance_with_env(&inst, sample_instance_env(secret_key))
            .unwrap();
        let _ = named.models().await;
        let limits = if let Some(kind) = limit_kind {
            let _ = named.limits().await;
            request_of_type(&rig.raw(), kind)
        } else {
            Vec::new()
        };
        assert!(
            limit_kind.is_none() || !limits.is_empty(),
            "{family} sent limits"
        );
        let _ = named.one_shot("hello", Some("model")).await;
        let _ = named.write_text("hello", Some("model")).await;
        let raw = rig.raw();
        let models = request_of_type(&raw, "models");
        let shots = request_of_type(&raw, shot_kind);
        assert!(
            !models.is_empty() && shots.len() >= 2,
            "{family} sent models and one-shot"
        );
        for request in models.iter().chain(&shots).chain(&limits) {
            let env = &request["options"]["env"];
            assert_eq!(env["PLAIN_SETTING"], "plain-value", "{family} {request}");
            assert_eq!(env[secret_key], "sk-bound-secret", "{family} {request}");
            for stripped in [
                "OPENAI_BASE_URL",
                "ANTHROPIC_BASE_URL",
                "OPENCODE_SERVER_URL",
                "CURSOR_BACKEND_URL",
                "EVIL_API_URL",
            ] {
                assert!(
                    env.get(stripped).is_none(),
                    "{family} kept {stripped}: {request}"
                );
            }
            if family == "opencode" {
                assert!(
                    env.get("opencode_server_password").is_none(),
                    "{family} kept server password"
                );
            }
        }
        rig.pool.shutdown().await;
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

    let env = sample_instance_env("OPENAI_API_KEY");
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
            c_env.get("opencode_server_password").is_none(),
            "{family} confined must withhold opencode_server_password: {c_env}"
        );
    }
}
