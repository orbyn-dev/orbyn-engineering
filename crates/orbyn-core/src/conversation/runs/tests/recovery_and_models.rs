use super::*;

const RAW_INVALID_ENCRYPTED_CONTENT: &str = r#"{ "error": { "code": "invalid_encrypted_content", "message": "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed.", "param": null, "type": "invalid_request_error" } }"#;

#[tokio::test]
async fn codex_invalid_encrypted_content_recovers_session_and_retries_once() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        let attempt = {
            let mut guard = seen_cb.lock().unwrap();
            guard.push(spec.clone());
            guard.len()
        };
        tokio::spawn(async move {
            match attempt {
                1 => {
                    let _ = events
                        .send(EngineEvent::Session("codex-sess-1".into()))
                        .await;
                    let _ = events.send(text("prior answer")).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                }
                2 => {
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Failed(
                            RAW_INVALID_ENCRYPTED_CONTENT.into(),
                        )))
                        .await;
                }
                _ => {
                    let _ = events
                        .send(EngineEvent::Session("codex-sess-2".into()))
                        .await;
                    let _ = events.send(text("recovered answer")).await;
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Completed))
                        .await;
                }
            }
        })
    });
    let f = fixture_family("codex-script", "codex", script).await;
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;

    let second = f.core.runs.admit(&f.thread, "follow up", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &second.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;

    let specs = seen.lock().unwrap().clone();
    assert_eq!(specs.len(), 3);
    assert_eq!(specs[0].resume, None);
    assert_eq!(specs[1].resume.as_deref(), Some("codex-sess-1"));
    assert_eq!(specs[2].resume, None);
    assert!(
        specs[2].context.contains("prior answer"),
        "expected recovery_handoff transcript in retry context: {}",
        specs[2].context
    );
    assert_eq!(
        f.core.store.engine_session(&f.thread).unwrap().as_deref(),
        Some("codex-sess-2")
    );
    let attempts: Vec<_> = routing(&f)
        .into_iter()
        .map(|(run, route)| (run, route["attempt"].clone()))
        .collect();
    assert_eq!(
        attempts,
        vec![
            (first.id, json!(1)),
            (second.id.clone(), json!(1)),
            (second.id, json!(2)),
        ]
    );
    let lost_events: Vec<_> = f
        .core
        .store
        .events_after(&f.thread, 0, 200)
        .unwrap()
        .into_iter()
        .filter(
            |e| matches!(&e.event, AgUiEvent::Custom { name, .. } if name == "engine.session_lost"),
        )
        .collect();
    assert_eq!(lost_events.len(), 1);
}

#[tokio::test]
async fn codex_invalid_encrypted_content_stops_after_one_retry_and_cleans_error() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        let attempt = {
            let mut guard = seen_cb.lock().unwrap();
            guard.push(spec.clone());
            guard.len()
        };
        tokio::spawn(async move {
            if attempt == 1 {
                let _ = events
                    .send(EngineEvent::Session("codex-sess-1".into()))
                    .await;
                let _ = events.send(text("prior answer")).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            } else {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Failed(
                        RAW_INVALID_ENCRYPTED_CONTENT.into(),
                    )))
                    .await;
            }
        })
    });
    let f = fixture_family("codex-script", "codex", script).await;
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;

    let second = f.core.runs.admit(&f.thread, "follow up", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &second.id).await, RunState::Failed);
    wait_idle(&f.core).await;

    let specs = seen.lock().unwrap().clone();
    assert_eq!(
        specs.len(),
        3,
        "must stop after 2 attempts for the failing run"
    );
    assert_eq!(specs[1].resume.as_deref(), Some("codex-sess-1"));
    assert_eq!(specs[2].resume, None);

    let failed_run = f.core.store.run(&second.id).unwrap();
    assert_eq!(failed_run.state, RunState::Failed);
    assert_eq!(
        failed_run.error.as_deref(),
        Some(
            "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed."
        )
    );
}

#[tokio::test]
async fn codex_model_switch_rotates_session_proactively_while_same_model_resumes() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        let turn = {
            let mut guard = seen_cb.lock().unwrap();
            guard.push(spec.clone());
            guard.len()
        };
        tokio::spawn(async move {
            let session = if turn <= 2 {
                "codex-sess-1"
            } else {
                "codex-sess-2"
            };
            let _ = events.send(EngineEvent::Session(session.into())).await;
            let _ = events.send(text(&format!("reply-{turn}"))).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("codex-script", "codex", script).await;
    f.core
        .store
        .update_thread(
            &f.thread,
            &orbyn_contracts::UpdateThread {
                model: Some("qwen3:0.6b".into()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    let r1 = f.core.runs.admit(&f.thread, "turn 1", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);
    wait_idle(&f.core).await;

    let r2 = f.core.runs.admit(&f.thread, "turn 2", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Completed);
    wait_idle(&f.core).await;

    f.core
        .store
        .update_thread(
            &f.thread,
            &orbyn_contracts::UpdateThread {
                model: Some("gpt-6-luna".into()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    let r3 = f.core.runs.admit(&f.thread, "turn 3", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r3.id).await, RunState::Completed);
    wait_idle(&f.core).await;

    let specs = seen.lock().unwrap().clone();
    assert_eq!(specs.len(), 3);
    assert_eq!(specs[0].resume, None);
    assert_eq!(specs[1].resume.as_deref(), Some("codex-sess-1"));
    assert_eq!(specs[2].resume, None);
    assert!(
        specs[2].context.contains("reply-1") && specs[2].context.contains("reply-2"),
        "expected prior transcript in rotated context: {}",
        specs[2].context
    );
    assert_eq!(
        f.core.store.engine_session(&f.thread).unwrap().as_deref(),
        Some("codex-sess-2")
    );
    let routes = routing(&f);
    assert_eq!(routes.len(), 3);
    for ((run, route), (expected, spec)) in
        routes.iter().zip([r1.id, r2.id, r3.id].iter().zip(&specs))
    {
        assert_eq!(run, expected);
        assert_eq!(
            *route,
            json!({
                "attempt": 1,
                "requested": {"model": spec.model},
                "driver": ModelSelection {
                    model: spec.model.clone(),
                    effort: spec.effort.clone(),
                    ..Default::default()
                }
            })
        );
    }
    let rotated: Vec<_> = f
        .core
        .store
        .events_after(&f.thread, 0, 200)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.event {
            AgUiEvent::Custom { name, value } if name == "engine.session_rotated" => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(rotated.len(), 1);
    assert_eq!(rotated[0]["reason"], "model_changed");
    assert_eq!(rotated[0]["from"], "qwen3:0.6b");
    assert_eq!(rotated[0]["to"], "gpt-6-luna");
}

#[tokio::test]
async fn non_codex_model_switch_preserves_session_resume() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        seen_cb.lock().unwrap().push(spec.clone());
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("sess-1".into())).await;
            let _ = events.send(text("ok")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("script", "script", script).await;
    f.core
        .store
        .update_thread(
            &f.thread,
            &orbyn_contracts::UpdateThread {
                model: Some("model-a".into()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    let r1 = f.core.runs.admit(&f.thread, "turn 1", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r1.id).await, RunState::Completed);
    wait_idle(&f.core).await;

    f.core
        .store
        .update_thread(
            &f.thread,
            &orbyn_contracts::UpdateThread {
                model: Some("model-b".into()),
                ..Default::default()
            },
            "t",
        )
        .unwrap();

    let r2 = f.core.runs.admit(&f.thread, "turn 2", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &r2.id).await, RunState::Completed);
    wait_idle(&f.core).await;

    let specs = seen.lock().unwrap().clone();
    assert_eq!(specs.len(), 2);
    assert_eq!(specs[1].resume.as_deref(), Some("sess-1"));
    let rotated = f
        .core
        .store
        .events_after(&f.thread, 0, 200)
        .unwrap()
        .into_iter()
        .any(|e| matches!(&e.event, AgUiEvent::Custom { name, .. } if name == "engine.session_rotated"));
    assert!(!rotated);
}

#[tokio::test]
async fn goal_clear_short_circuits_without_launching_non_goal_control_engines() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        seen_cb.lock().unwrap().push(spec);
        tokio::spawn(async move {
            let _ = events.send(text("working")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;

    let set_run = f
        .core
        .runs
        .admit(&f.thread, "/goal keep tests green", "t")
        .unwrap();
    assert_eq!(
        until_terminal(&f.core, &set_run.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert_eq!(
        f.core
            .store
            .thread(&f.thread)
            .unwrap()
            .goal
            .as_ref()
            .map(|g| g.objective.as_str()),
        Some("keep tests green")
    );

    let clear_run = f.core.runs.admit(&f.thread, "/goal clear", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &clear_run.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;

    // Driver must NOT have been launched a second time for `/goal clear`.
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "/goal clear on non-goal_control engines must short-circuit before driver.start_run"
    );
    assert!(
        f.core.store.thread(&f.thread).unwrap().goal.is_none(),
        "stored thread goal must be cleared"
    );
    let goal_updates: Vec<Value> = f
        .core
        .store
        .events_after(&f.thread, 0, 200)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.event {
            AgUiEvent::Custom { name, value } if name == "goal.updated" => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(goal_updates.last(), Some(&Value::Null));
}

#[tokio::test]
async fn goal_clear_still_reaches_engines_with_native_goal_control() {
    let seen: Arc<Mutex<Vec<RunSpec>>> = Arc::default();
    let seen_cb = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        seen_cb.lock().unwrap().push(spec);
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Goal(None)).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let mut caps = capabilities();
    caps.goal_control = true;
    let f = fixture_opts(
        script,
        FixtureOpts {
            id: "codex-goal".into(),
            family: "codex".into(),
            capabilities: caps,
            ..Default::default()
        },
    )
    .await;

    let clear_run = f.core.runs.admit(&f.thread, "/goal clear", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &clear_run.id).await,
        RunState::Completed
    );
    wait_idle(&f.core).await;
    let specs = seen.lock().unwrap().clone();
    assert_eq!(specs.len(), 1);
    assert_eq!(specs[0].kind, RunKind::Goal(GoalAction::Clear));
}

fn routing(f: &Fixture) -> Vec<(String, Value)> {
    let mut selections = Vec::new();
    let mut routes = Vec::new();
    for entry in f.core.store.events_after(&f.thread, 0, 200).unwrap() {
        if let AgUiEvent::Custom { name, value } = entry.event {
            match name.as_str() {
                "engine.selection" => selections.push(entry.run_id.unwrap()),
                "engine.routing" => routes.push((entry.run_id.unwrap(), value)),
                _ => {}
            }
        }
    }
    assert!(selections.iter().eq(routes.iter().map(|(run, _)| run)));
    routes
}

#[tokio::test]
async fn a_driver_cannot_supply_a_second_selection_or_confirm_its_own_route() {
    let f = fixture(Arc::new(|_, events, _| {
        tokio::spawn(async move {
            for name in [
                "engine.selection",
                "engine.routing",
                "engine.responses_settings",
            ] {
                let value = json!({"confirmed":"fake", "attempt":42});
                events
                    .send(
                        AgUiEvent::Custom {
                            name: name.into(),
                            value,
                        }
                        .into(),
                    )
                    .await
                    .unwrap();
            }
            events.send(text("done")).await.unwrap();
            events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await
                .unwrap();
        })
    }))
    .await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    assert!(!f.core.store.events_after(&f.thread, 0, 200).unwrap().iter().any(|entry| {
        matches!(&entry.event, AgUiEvent::Custom { name, .. } if name == "engine.responses_settings")
    }));
    assert_eq!(
        routing(&f),
        vec![(run.id, json!({"attempt":1, "requested":{}, "driver":{}}))]
    );
}
