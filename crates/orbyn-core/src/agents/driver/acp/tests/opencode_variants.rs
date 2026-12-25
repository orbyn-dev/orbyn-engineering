//! OpenCode over the ACP path: its session advertises one generic effort list, while each model
//! only accepts the variants it has. The catalog offers only executable values, the chosen value
//! is sent through the config option, and an unsupported value fails the turn rather than being
//! silently substituted.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use orbyn_contracts::{
    CustomEngine, EngineModels, EngineTier, ModelSelection, PermissionMode,
    SelectionResolveRequest, SetProviderBehavior,
};
use serde_json::{Value, json};

use super::super::AcpDriver;
use crate::agents::driver::{
    EngineDriver, EngineEvent, EngineOutcome, ModelCatalog, RunKind, RunSpec,
};
use crate::app::{Core, CoreConfig};
const PEER: &str = include_str!("../sessions/peer.cjs");
struct Fixture {
    _dir: crate::testing::TempDir,
    driver: AcpDriver,
    record: PathBuf,
    cwd: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        Self::with_scenario("opencode")
    }
    fn with_scenario(scenario: &str) -> Self {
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
                scenario.into(),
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
            forge_identity: None,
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

fn effort_values(catalog: &ModelCatalog, model: &str) -> Vec<String> {
    catalog
        .models
        .iter()
        .find(|known| known.id == model)
        .unwrap_or_else(|| panic!("{model} is in the catalog"))
        .options
        .iter()
        .find(|option| option.id == "effort")
        .map(|option| option.values.iter().map(|value| value.id.clone()).collect())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_selected_model_beyond_the_probe_cap_is_probed_on_demand_and_rejections_do_not_fall_back()
{
    // Catalog: 30 models. The catalog-wide probe reaches the first 24; model-28 is beyond it.
    let catalog_fixture = Fixture::with_scenario("opencode-many");
    let catalog = catalog_fixture
        .driver
        .models()
        .await
        .unwrap()
        .expect("a catalog");
    assert_eq!(catalog.models.len(), 30);
    assert_eq!(effort_values(&catalog, "opencode/model-1"), ["default"]);
    for unprobed in [
        "opencode/model-25",
        "opencode/model-28",
        "opencode/model-30",
    ] {
        assert!(
            effort_values(&catalog, unprobed).is_empty(),
            "{unprobed} is beyond the catalog cap and offers no variant until selected"
        );
    }
    let selected = catalog_fixture
        .driver
        .probe_model_options("opencode/model-28")
        .await
        .unwrap()
        .expect("an on-demand probe for the selected model");
    let values: Vec<&str> = selected
        .values
        .iter()
        .map(|value| value.id.as_str())
        .collect();
    assert_eq!(values, ["low", "high", "max", "default"]);
    assert!(
        selected
            .values
            .iter()
            .any(|value| value.id == "default" && value.default)
    );
    // A different beyond-cap model gets only what that model accepts (only default here).
    let other = catalog_fixture
        .driver
        .probe_model_options("opencode/model-26")
        .await
        .unwrap()
        .expect("an on-demand probe");
    assert_eq!(
        other
            .values
            .iter()
            .map(|value| value.id.as_str())
            .collect::<Vec<_>>(),
        ["default"]
    );

    // Execution: the accepted variant is sent before the prompt; an unsupported one fails the
    // turn with the engine's error and no substituted value.
    let low = Fixture::with_scenario("opencode-many");
    let events = low.run("opencode/model-28", Some("low")).await.unwrap();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Finished(EngineOutcome::Completed)))
    );
    assert_eq!(low.effort_sets(), [json!("low")]);

    let rejected = Fixture::with_scenario("opencode-many");
    let events = rejected
        .run("opencode/model-28", Some("medium"))
        .await
        .unwrap();
    let failure = events
        .iter()
        .find_map(|event| match event {
            EngineEvent::Finished(EngineOutcome::Failed(message)) => Some(message.clone()),
            _ => None,
        })
        .expect("the engine rejection is the turn's failure");
    assert!(failure.contains("effort"), "{failure}");
    assert_eq!(rejected.effort_sets(), [json!("medium")], "no fallback");
    assert!(
        !rejected
            .calls()
            .iter()
            .any(|call| call["method"] == "session/prompt")
    );
}

fn core_with_many_models(dir: &crate::testing::TempDir) -> (Core, PathBuf) {
    let script = dir.path().join("peer.cjs");
    std::fs::write(&script, PEER).unwrap();
    let record = dir.path().join("calls.jsonl");
    let cwd = dir.path().join("project");
    std::fs::create_dir_all(&cwd).unwrap();
    let node = crate::host::process::resolve("node").expect("Node is required");
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.claude_program = dir.path().join("no-claude").to_string_lossy().into_owned();
    config.engines.codex_program = dir.path().join("no-codex").to_string_lossy().into_owned();
    config.engines.known_engine_ids = Some(Vec::new());
    let core = Core::open(config).unwrap();
    core.store
        .save_custom_engine(
            &CustomEngine {
                id: "opencode".into(),
                name: "OpenCode".into(),
                tier: EngineTier::Acp,
                target: node.path.to_string_lossy().into_owned(),
                args: vec![
                    script.to_string_lossy().into_owned(),
                    "opencode-many".into(),
                    record.to_string_lossy().into_owned(),
                    cwd.to_string_lossy().into_owned(),
                ],
            },
            "test",
        )
        .unwrap();
    (core, record)
}

fn new_sessions(record: &std::path::Path) -> usize {
    std::fs::read_to_string(record)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains("\"method\":\"session/new\""))
        .count()
}

fn behavior_request(model: &str, effort: Option<&str>) -> SetProviderBehavior {
    SetProviderBehavior {
        account: None,
        model: Some(model.to_owned()),
        effort: effort.map(str::to_owned),
        options: None,
        expected_generation: None,
    }
}

#[tokio::test]
async fn a_selected_model_beyond_the_cap_is_probed_cached_and_read_back_without_denial() {
    let dir = crate::testing::TempDir::new();
    let (core, record) = core_with_many_models(&dir);
    let model_efforts = |catalog: &EngineModels, id: &str| -> Vec<String> {
        catalog
            .models
            .iter()
            .find(|model| model.id == id)
            .unwrap_or_else(|| panic!("{id} is listed"))
            .options
            .iter()
            .find(|option| option.id == "effort")
            .map(|option| option.values.iter().map(|value| value.id.clone()).collect())
            .unwrap_or_default()
    };

    // The plain catalog reaches the first 24 models only; model-28 and model-29 offer none.
    let bare = core.engine_models("opencode", false).await.unwrap();
    assert_eq!(bare.models.len(), 30);
    assert_eq!(model_efforts(&bare, "opencode/model-1"), ["default"]);
    assert!(model_efforts(&bare, "opencode/model-28").is_empty());
    assert!(model_efforts(&bare, "opencode/model-29").is_empty());

    // Selecting model-28 beyond the cap probes it on demand and keeps its real variant list.
    let before = new_sessions(&record);
    let (catalog, notes) = core
        .engine_models_for("opencode", &[Some("opencode/model-28")])
        .await
        .unwrap();
    assert_eq!(
        model_efforts(&catalog, "opencode/model-28"),
        ["low", "high", "max", "default"]
    );
    assert!(
        model_efforts(&catalog, "opencode/model-29").is_empty(),
        "an unselected beyond-cap model still offers no variant"
    );
    assert!(
        notes
            .iter()
            .any(|note| note.contains("model-28") && note.contains("on demand")),
        "readback explains the on-demand discovery: {notes:?}"
    );
    let after_probe = new_sessions(&record);
    assert_eq!(
        after_probe,
        before + 1,
        "one on-demand probe session beyond the catalog probe"
    );

    // Cache reuse: reading the same selected model again starts no new probe session and
    // keeps the same variant list.
    let (again, _) = core
        .engine_models_for("opencode", &[Some("opencode/model-28")])
        .await
        .unwrap();
    assert_eq!(
        model_efforts(&again, "opencode/model-28"),
        ["low", "high", "max", "default"]
    );
    assert_eq!(
        new_sessions(&record),
        after_probe,
        "the cached probe is reused"
    );

    // Behavior read/write for the selected beyond-cap model works without denying variants.
    let written = core
        .set_provider_behavior(
            "opencode",
            &behavior_request("opencode/model-28", Some("high")),
        )
        .await
        .unwrap();
    assert_eq!(
        written
            .selection
            .effort
            .as_ref()
            .map(|effort| effort.id.as_str()),
        Some("high")
    );
    let view = core
        .provider_behavior("opencode", None, None, None)
        .await
        .unwrap();
    assert_eq!(view.model.as_deref(), Some("opencode/model-28"));
    let effort = view
        .options
        .iter()
        .find(|option| option.id == "effort")
        .expect("the effort control");
    assert_eq!(
        effort.offered,
        ["low", "high", "max", "default"],
        "the behavior readback offers the real executable variants"
    );
    assert_eq!(effort.requested.as_deref(), Some("high"));
    assert!(
        view.notes
            .iter()
            .any(|note| note.contains("model-28") && note.contains("on demand")),
        "behavior notes reflect the on-demand variant availability: {:?}",
        view.notes
    );
    assert_eq!(
        new_sessions(&record),
        after_probe,
        "saving and reading used the cache"
    );
    let resolved = core
        .resolve_provider_behavior(
            "opencode",
            &SelectionResolveRequest {
                account: None,
                project_id: None,
                role: None,
                turn_override: None,
                pinned: None,
                running: false,
            },
        )
        .await
        .unwrap();
    assert!(
        resolved
            .notes
            .iter()
            .any(|note| note.contains("model-28") && note.contains("on demand")),
        "resolve notes reflect the on-demand variant availability: {:?}",
        resolved.notes
    );

    // A variant model-28 rejects is refused by validation and never substituted.
    let error = core
        .set_provider_behavior(
            "opencode",
            &behavior_request("opencode/model-28", Some("minimal")),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "unsupported_option", "{error}");
    let unchanged = core
        .provider_behavior("opencode", None, None, None)
        .await
        .unwrap();
    assert_eq!(
        unchanged
            .options
            .iter()
            .find(|option| option.id == "effort")
            .and_then(|option| option.requested.as_deref()),
        Some("high"),
        "the rejected write changed nothing"
    );
    assert_eq!(
        new_sessions(&record),
        after_probe,
        "rejection is decided without a new probe"
    );

    // Sync preflight: a cached beyond-cap model is validated against its real list, while an
    // unprobed beyond-cap model's effort is deferred to the engine's turn (never substituted).
    let sync = |model: &str, effort: &str| ModelSelection {
        model: Some(model.to_owned()),
        effort: Some(effort.to_owned()),
        options: BTreeMap::new(),
    };
    assert_eq!(
        core.engines
            .check_selection("opencode", &sync("opencode/model-28", "minimal"))
            .unwrap_err()
            .code(),
        "unsupported_option",
        "the cached probe refuses a rejected variant"
    );
    core.engines
        .check_selection("opencode", &sync("opencode/model-30", "low"))
        .expect("an unprobed beyond-cap model's effort is checked by the engine, not denied here");
    assert_eq!(
        new_sessions(&record),
        after_probe,
        "sync preflight starts no probe and the engine decides later"
    );
}
