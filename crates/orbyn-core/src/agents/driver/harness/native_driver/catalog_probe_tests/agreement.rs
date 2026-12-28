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
