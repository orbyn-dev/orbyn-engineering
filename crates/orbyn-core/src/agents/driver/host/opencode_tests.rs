//! Spawn capture for the engine host's native OpenCode family: the URL a connection declares
//! must reach the run's `open` options, and an unbound run must leave it out so the host
//! starts OpenCode's own local server.

use super::tests::{Rig, fast, spec, standin_family, start};
use super::*;
use crate::agents::driver::acp::AcpDriver;
use crate::agents::engines::known::known_engine;
use serde_json::Value;

fn opencode_driver(pool: &Arc<Pool>) -> HostDriver {
    let known = known_engine("opencode").expect("OpenCode is a known engine");
    HostDriver::new(
        Arc::new(AcpDriver::known(known.as_custom(), known)),
        pool.clone(),
        "opencode".into(),
    )
}

fn open_request(rig: &Rig) -> Value {
    rig.raw()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|request| request["type"] == "open")
        .expect("the host received an open request")
}

#[tokio::test]
async fn a_declared_server_url_reaches_the_opencode_open_options() {
    let Some(rig) = standin_family("opencode", &[], fast()) else {
        return;
    };
    let driver = opencode_driver(&rig.pool);
    let mut run = spec("hello");
    run.server_url = Some("http://127.0.0.1:4096".into());
    let started = start(&driver, run).await.unwrap();
    let _ = started.finish().await;
    let open = open_request(&rig);
    assert_eq!(
        open["options"]["serverUrl"], "http://127.0.0.1:4096",
        "the declared server URL is what the host attaches to"
    );
    assert_eq!(open["operation"], "create");
}

#[tokio::test]
async fn an_unbound_opencode_run_leaves_the_server_url_out() {
    let Some(rig) = standin_family("opencode", &[], fast()) else {
        return;
    };
    let driver = opencode_driver(&rig.pool);
    let run = spec("hello");
    assert!(run.server_url.is_none());
    let started = start(&driver, run).await.unwrap();
    let _ = started.finish().await;
    let open = open_request(&rig);
    assert!(
        open["options"].get("serverUrl").is_none(),
        "an unbound connection must not attach to a server: {open}"
    );
    assert_eq!(open["operation"], "create");
}

#[tokio::test]
async fn a_bound_server_password_reaches_the_opencode_open_options() {
    let Some(rig) = standin_family("opencode", &[], fast()) else {
        return;
    };
    let driver = opencode_driver(&rig.pool).with_instance_env(crate::agents::driver::InstanceEnv {
        plain: vec![("PLAIN_SETTING".into(), "plain-value".into())],
        secrets: vec![
            ("OPENCODE_SERVER_PASSWORD".into(), "server-pass".into()),
            ("OPENAI_API_KEY".into(), "sk-other-binding".into()),
        ],
    });
    let mut run = spec("hello");
    run.server_url = Some("http://127.0.0.1:4096".into());
    let started = start(&driver, run).await.unwrap();
    let _ = started.finish().await;
    let open = open_request(&rig);
    assert_eq!(
        open["options"]["serverPassword"], "server-pass",
        "a bound server password reaches the host's external attach"
    );
    let text = open.to_string();
    assert!(
        !text.contains("sk-other-binding"),
        "other secrets are not sent"
    );
    assert!(
        !text.contains("plain-value"),
        "plain environment is not an open option"
    );
}

#[tokio::test]
async fn an_opencode_run_reports_the_host_usage_context_window() {
    use crate::agents::driver::EngineEvent;
    let Some(rig) = standin_family("opencode", &[], fast()) else {
        return;
    };
    let driver = opencode_driver(&rig.pool);
    let started = start(&driver, spec("[opencode-usage]")).await.unwrap();
    let (events, _outcome) = started.outcome().await;
    let usage = events
        .iter()
        .find_map(|event| match event {
            EngineEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .expect("one usage event");
    assert_eq!(
        usage.total_tokens,
        Some(130),
        "100 input + 10 cache read + 20 output from the cumulative update"
    );
    assert_eq!(
        usage.context_window,
        Some(200_000),
        "runDone has no context figure; the host usage RPC's maxTokens supplies it"
    );
    assert_eq!(usage.raw["costUsd"].as_f64(), Some(0.01));
    // The RPC asks about the run's own host session, while that session is still open.
    let raw = rig.raw();
    let open = raw
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|request| request["type"] == "open")
        .expect("open request");
    let usage_request = raw
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|request| request["type"] == "usage")
        .expect("the host received a usage RPC request");
    assert_eq!(
        usage_request["sessionId"], open["sessionId"],
        "the usage RPC names the run's host session"
    );
}

#[test]
fn opencode_handshake_facts_drive_and_refresh_the_compaction_route() {
    use crate::agents::context_recovery::CompactionOwner;
    let Some(rig) = standin_family("opencode", &[], fast()) else {
        return;
    };
    let driver = opencode_driver(&rig.pool);
    let undecided = driver.host_compaction_route();
    assert_eq!(undecided.owner, CompactionOwner::Unsupported);
    assert_eq!(undecided.version, "opencode-server:unknown");
    // Another family's open must not select OpenCode's owner.
    driver.note_opencode_handshake(
        "claude",
        &serde_json::json!({"supportsDisableBackgroundCompaction": true, "serverVersion": "2.3.1"}),
    );
    assert_eq!(
        driver.host_compaction_route().owner,
        CompactionOwner::Unsupported
    );
    driver.note_opencode_handshake(
        "opencode",
        &serde_json::json!({"supportsDisableBackgroundCompaction": true, "serverVersion": "2.3.1"}),
    );
    let hosted = driver.host_compaction_route();
    assert_eq!(hosted.owner, CompactionOwner::HostTriggered);
    assert_eq!(hosted.version, "opencode-server:2.3.1");
    assert!(!hosted.auto);
    driver.note_opencode_handshake(
        "opencode",
        &serde_json::json!({"supportsDisableBackgroundCompaction": false, "serverVersion": "2.2.4"}),
    );
    let native = driver.host_compaction_route();
    assert_eq!(native.owner, CompactionOwner::NativeAuto);
    assert_eq!(native.version, "opencode-server:2.2.4");
    assert!(native.auto);
    // A newer reply without the flag refreshes the cache instead of keeping the stale owner.
    driver.note_opencode_handshake("opencode", &serde_json::json!({"serverVersion": "9.9.9"}));
    let undecided = driver.host_compaction_route();
    assert_eq!(undecided.owner, CompactionOwner::Unsupported);
    assert_eq!(undecided.version, "opencode-server:unknown");
}
