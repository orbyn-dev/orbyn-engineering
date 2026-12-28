use super::*;
use crate::agents::driver::harness::connections::HarnessModelSettings;
use crate::agents::driver::harness::verify_cmd::HostConfinementCapability;
use orbyn_harness::HarnessModelDetails;

#[derive(serde::Deserialize)]
struct Scenario {
    profile: String,
    id: String,
    effort: String,
    image: bool,
    tools: bool,
    context: u64,
    output: u64,
}

#[tokio::test]
async fn saved_catalog_choices_match_recorded_turns_after_restart() {
    let cases: Vec<Scenario> = serde_json::from_str(include_str!("agreement.json")).unwrap();
    let (port, seen, stop, task) = recorder().await;
    let dir = TempDir::new();
    let db = dir.path().join("orbyn.sqlite3");
    let creds = Arc::new(MemoryHarnessCredentialResolver::new());
    {
        let manager = HarnessConnectionsManager::new(
            Arc::new(Store::open(&db, "epoch").unwrap()),
            creds.clone(),
        );
        for name in ["east", "west"] {
            let rows = cases.iter().filter(|row| row.profile == name);
            let models: Vec<_> = rows.clone().map(|row| row.id.clone()).collect();
            let mut spec = upsert_spec(
                name,
                name,
                &format!("http://127.0.0.1:{port}/{name}/v1"),
                AuthMode::NoneLocalTrusted,
                None,
                &models[0],
                Some(models.clone()),
            );
            let settings = rows.map(|row| {
                let mut inputs = vec!["text".into()];
                if row.image {
                    inputs.push("image".into());
                }
                let details = HarnessModelDetails {
                    id: row.id.clone(),
                    context_window: Some(row.context),
                    max_input_tokens: Some(row.context / 2),
                    max_output_tokens: Some(row.output),
                    input_modalities: Some(inputs),
                    supports_tools: Some(row.tools),
                    effort_levels: Some(vec![row.effort.clone()]),
                    ..Default::default()
                };
                (
                    row.id.clone(),
                    HarnessModelSettings {
                        overrides: Some(details),
                        preferred_effort: Some(row.effort.clone()),
                        detected: None,
                    },
                )
            });
            spec.model_settings = Some(settings.collect());
            manager.upsert_profile(spec).unwrap();
        }
    }

    let store = Arc::new(Store::open(&db, "restart").unwrap());
    let manager = HarnessConnectionsManager::new(store.clone(), creds.clone());
    let catalog = catalog_from_connections(Some(&manager), None);
    assert_eq!(catalog.models.len(), cases.len());
    for row in &cases {
        let key = format!("{}:{}", row.profile, row.id);
        let model = catalog
            .models
            .iter()
            .find(|m| m.id == key)
            .expect("saved model");
        assert_eq!(model.context_window, Some(row.context), "{key}");
        assert_eq!(
            model.input_modalities.iter().any(|m| m == "image"),
            row.image,
            "{key}"
        );
        assert_eq!(model.supports_tools, Some(false), "unverified {key}");
        let levels = &model.options[0].values;
        assert_eq!(
            levels.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
            ["default", row.effort.as_str()],
            "{key}"
        );
        assert!(levels[1].default, "{key}");
        let spec = run_spec(Some(&key), None);
        let policy = super::super::coding::CodingModePolicy::evaluate(
            false,
            &spec,
            &[],
            HostConfinementCapability::Unsupported {
                reason: "fixture".into(),
            },
        );
        let route = resolve_admitted_route(
            &spec,
            &store,
            Some(&manager),
            creds.clone(),
            None,
            &policy,
            &[],
            false,
        )
        .unwrap();
        let (tx, _rx) = mpsc::channel(16);
        let mut input = TurnInput {
            run_id: key.clone(),
            thread_id: spec.thread_id,
            user_prompt: "hi".into(),
            context: String::new(),
            model: Some(row.id.clone()),
            images: vec![],
            limits: TurnLimits::default(),
            tool_results: vec![],
        };
        route
            .transport
            .stream_turn(&input, tx, CancellationToken::new())
            .await
            .unwrap();
        // Beyond the input cap but below the context limit. No request may leave the client.
        input.user_prompt = "x".repeat((row.context / 2) as usize);
        let (tx, _rx) = mpsc::channel(16);
        let refusal = route
            .transport
            .stream_turn(&input, tx, CancellationToken::new())
            .await
            .unwrap_err();
        assert!(refusal.contains("Estimated input"), "{key}: {refusal}");
        let requests = seen.lock().unwrap();
        let request = requests.last().unwrap();
        assert_eq!(
            request.path,
            format!("/{}/v1/chat/completions", row.profile),
            "{key}"
        );
        assert_eq!(request.body["model"], row.id, "{key}");
        assert_eq!(request.body["reasoning_effort"], row.effort, "{key}");
        assert_eq!(request.body["max_completion_tokens"], row.output, "{key}");
        assert!(request.body.get("tools").is_none(), "{key}");
    }
    assert_eq!(seen.lock().unwrap().len(), cases.len());
    stop.cancel();
    task.abort();
}

#[tokio::test]
async fn responses_receipt_belongs_to_the_selected_run_and_survives_restart() {
    use crate::{Core, CoreConfig};
    use orbyn_contracts::{AgUiEvent, CreateThread, RunState, WorkspaceSetup};

    let (port, seen, stop, task) = recorder().await;
    let dir = TempDir::new();
    let open = || {
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.harness_coding_mode = false;
        Core::open(config).unwrap()
    };
    let (thread, run) = {
        let core = open();
        let root = crate::testing::library(&dir.path().join("library"));
        core.workspace
            .setup(WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        let project = core.new_project("project", false, None).await.unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let mut profile = upsert_spec(
            "east",
            "east",
            &format!("http://127.0.0.1:{port}/east/v1"),
            AuthMode::NoneLocalTrusted,
            None,
            "alias",
            None,
        );
        profile.protocol = ProviderProtocol::OpenAiResponses;
        core.harness_connections.upsert_profile(profile).unwrap();
        let thread = core
            .create_thread(CreateThread {
                project_id: Some(project.id),
                engine: super::super::ORBYN_HARNESS_ENGINE_ID.into(),
                model: Some("east:alias".into()),
                title: None,
                worktree: None,
                skill_profile: None,
                base_branch: None,
                effort: None,
                options: BTreeMap::new(),
                branch_name_seed: None,
            })
            .await
            .unwrap();
        let run = core.runs.admit(&thread.id, "hello", "test").unwrap();
        let state = crate::testing::poll_until(std::time::Duration::from_secs(15), || {
            let state = core.store.run(&run.id).unwrap().state;
            state.is_terminal().then_some(state)
        })
        .await;
        assert_eq!(state, Some(RunState::Completed));
        (thread.id, run.id)
    };
    stop.cancel();
    task.abort();
    let core = open();
    let history = core.store.events_after(&thread, 0, 200).unwrap();
    let route = history.windows(2).find_map(|pair| {
        let [selection, routing] = pair else {return None;};
        if selection.run_id.as_ref() == Some(&run)
            && routing.run_id.as_ref() == Some(&run)
            && matches!(&selection.event, AgUiEvent::Custom { name, .. } if name == "engine.selection")
            && let AgUiEvent::Custom {name, value} = &routing.event
            && name == "engine.routing"
        {
            assert_eq!(value["responses_settings"], true);
            assert_eq!(value["attempt"], 1);
            assert_eq!(value["driver"]["model"], "east:alias");
            return Some(routing.seq);
        }
        None
    }).expect("matched selection and routing marker");
    let rows = history
        .into_iter()
        .filter_map(|entry| match entry.event {
            AgUiEvent::Custom { name, value } if name == "engine.responses_settings" => {
                assert!(entry.seq > route);
                assert_eq!(entry.run_id.as_deref(), Some(run.as_str()));
                Some(value)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].body["model"], "alias");
    assert!(requests[0].body.get("reasoning").is_none());
    assert_eq!(
        rows,
        [json!({
            "attempt": 1, "sent": {"model":"alias"},
            "reported": {"model":"served-v2","effort":"low"}
        })]
    );
}
