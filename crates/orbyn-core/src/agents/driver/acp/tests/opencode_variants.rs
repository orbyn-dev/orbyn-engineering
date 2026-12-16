//! OpenCode over the ACP path: its session advertises one generic effort list, while each model
//! only accepts the variants it has. The catalog offers only executable values, the chosen value
//! is sent through the config option, and an unsupported value fails the turn rather than being
//! silently substituted.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use orbyn_contracts::{CustomEngine, EngineTier, PermissionMode};
use serde_json::{Value, json};

use super::super::AcpDriver;
use crate::agents::driver::{EngineDriver, EngineEvent, EngineOutcome, RunKind, RunSpec};

const PEER: &str = include_str!("../sessions/peer.cjs");

struct Fixture {
    _dir: crate::testing::TempDir,
    driver: AcpDriver,
    record: PathBuf,
    cwd: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = crate::testing::TempDir::new();
        let script = dir.path().join("peer.cjs");
        std::fs::write(&script, PEER).unwrap();
        let record = dir.path().join("calls.jsonl");
        let cwd = dir.path().join("project");
        std::fs::create_dir(&cwd).unwrap();
        let node = crate::host::process::resolve("node").expect("Node is required");
        let driver = AcpDriver::new(CustomEngine {
            id: "opencode".into(),
            name: "OpenCode".into(),
            tier: EngineTier::Acp,
            target: node.path.to_string_lossy().into_owned(),
            args: vec![
                script.to_string_lossy().into_owned(),
                "opencode".into(),
                record.to_string_lossy().into_owned(),
                cwd.to_string_lossy().into_owned(),
            ],
        });
        Self {
            _dir: dir,
            driver,
            record,
            cwd,
        }
    }

    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.record)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn spec(&self, model: &str, effort: Option<&str>) -> RunSpec {
        RunSpec {
            run_id: "run".into(),
            thread_id: "thread".into(),
            cwd: self.cwd.clone(),
            checkout: self.cwd.clone(),
            library: self.cwd.clone(),
            local_skills: None,
            prompt: "hello".into(),
            user_prompt: "hello".into(),
            context: String::new(),
            kind: RunKind::Turn,
            mode: PermissionMode::Supervised,
            model: Some(model.to_owned()),
            effort: effort.map(str::to_owned),
            options: BTreeMap::new(),
            resume: None,
            mcp_url: None,
            server_url: None,
            run_dir: self.cwd.join("run"),
            confine: None,
            crew_task: None,
            result_schema: None,
            attachments: Vec::new(),
        }
    }

    async fn run(
        &self,
        model: &str,
        effort: Option<&str>,
    ) -> crate::error::Result<Vec<EngineEvent>> {
        let (tx, mut rx) = tokio::sync::mpsc::channel(32);
        let handle = self.driver.start_run(self.spec(model, effort), tx).await?;
        let mut events = Vec::new();
        loop {
            let Some(event) = tokio::time::timeout(Duration::from_secs(20), rx.recv())
                .await
                .expect("the turn did not finish")
            else {
                break;
            };
            let finished = matches!(event, EngineEvent::Finished(_));
            events.push(event);
            if finished {
                break;
            }
        }
        handle.task.await.unwrap();
        Ok(events)
    }

    fn effort_sets(&self) -> Vec<Value> {
        self.calls()
            .into_iter()
            .filter(|call| {
                call["method"] == "session/set_config_option"
                    && call["params"]["configId"] == "effort"
            })
            .map(|call| call["params"]["value"].clone())
            .collect()
    }
}

#[tokio::test]
async fn opencode_acp_offers_only_the_variants_each_model_actually_executes() {
    let f = Fixture::new();
    let catalog = f.driver.models().await.unwrap().expect("a catalog");
    assert_eq!(
        catalog
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["opencode/big-pickle", "opencode/deepseek-v4.1-flash-free"]
    );
    let values = |id: &str| -> Vec<String> {
        catalog
            .models
            .iter()
            .find(|model| model.id == id)
            .unwrap()
            .options
            .iter()
            .find(|option| option.id == "effort")
            .unwrap_or_else(|| panic!("{id} has no effort option"))
            .values
            .iter()
            .map(|value| value.id.clone())
            .collect()
    };
    assert_eq!(values("opencode/big-pickle"), ["default"]);
    assert_eq!(
        values("opencode/deepseek-v4.1-flash-free"),
        ["low", "high", "max", "default"],
        "only the values the model accepted are offered, never the generic list"
    );
    let deep = catalog
        .models
        .iter()
        .find(|model| model.id == "opencode/deepseek-v4.1-flash-free")
        .unwrap();
    let effort = deep
        .options
        .iter()
        .find(|option| option.id == "effort")
        .unwrap();
    assert!(
        effort
            .values
            .iter()
            .any(|value| value.id == "default" && value.default)
    );
    assert!(
        catalog.options.iter().all(|option| option.id != "effort"),
        "the generic session effort list is not left at catalog level: unprobed models cannot claim it"
    );
    assert!(
        !f.calls()
            .iter()
            .any(|call| call["method"] == "session/prompt"),
        "probing sends no prompt"
    );
}

#[tokio::test]
async fn opencode_acp_executes_a_supported_variant_and_refuses_an_unsupported_one() {
    // Supported: low is one of the model's variants and reaches the engine before the prompt.
    let f = Fixture::new();
    let events = f
        .run("opencode/deepseek-v4.1-flash-free", Some("low"))
        .await
        .unwrap();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Finished(EngineOutcome::Completed)))
    );
    let calls = f.calls();
    let effort = calls
        .iter()
        .position(|call| {
            call["method"] == "session/set_config_option" && call["params"]["configId"] == "effort"
        })
        .expect("the effort config option was set");
    assert_eq!(calls[effort]["params"]["value"], "low");
    let prompt = calls
        .iter()
        .position(|call| call["method"] == "session/prompt")
        .expect("a prompt");
    assert!(effort < prompt, "the variant is set before the prompt");

    // Unsupported: the engine rejects it (`effort not found`), the turn fails, and no other
    // variant is silently substituted or prompted.
    let f = Fixture::new();
    let events = f
        .run("opencode/deepseek-v4.1-flash-free", Some("medium"))
        .await
        .unwrap();
    let error = events
        .iter()
        .find_map(|event| match event {
            EngineEvent::Finished(EngineOutcome::Failed(message)) => Some(message.clone()),
            _ => None,
        })
        .expect("the engine rejection is the turn's failure");
    assert!(error.contains("effort"), "{error}");
    assert_eq!(
        f.effort_sets(),
        [json!("medium")],
        "no fallback value was sent: {error}"
    );
    assert!(
        !f.calls()
            .iter()
            .any(|call| call["method"] == "session/prompt")
    );

    // A model with only the default variant refuses a named variant rather than running on it.
    let f = Fixture::new();
    let events = f.run("opencode/big-pickle", Some("low")).await.unwrap();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Finished(EngineOutcome::Failed(_))))
    );
    assert_eq!(f.effort_sets(), [json!("low")]);
    assert!(
        !f.calls()
            .iter()
            .any(|call| call["method"] == "session/prompt")
    );
}
