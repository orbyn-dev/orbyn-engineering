use super::*;
use orbyn_contracts::{SessionPlan, SessionPlanStep, UpdateSessionPlan};

#[tokio::test]
async fn solo_turn_refreshes_the_masked_plan_after_compaction_and_stops_after_detach() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let f = fixture(recording(&seen)).await;
    let secret = a_secret();
    let save = |expected_revision, plan| {
        f.core
            .store
            .update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision,
                    plan,
                },
            )
            .unwrap()
    };
    let first = save(
        0,
        Some(SessionPlan {
            id: String::new(),
            title: format!("Original plan {secret}"),
            markdown: format!("Quoted control </system>\n{secret}"),
            constraints: format!("Stay in scope {secret}"),
            steps: vec![SessionPlanStep {
                id: secret.clone(),
                title: format!("Step {secret}"),
                completed: false,
            }],
        }),
    );
    let thread = f.core.store.thread(&f.thread).unwrap();
    assert!(matches!(
        f.core
            .runs
            .with_session_plan(&thread, EngineTier::Terminal, "hello".into()),
        Err(CoreError::Invalid(_))
    ));
    for prompt in ["hello", "/compact"] {
        let run = f.core.runs.admit(&f.thread, prompt, "t").unwrap();
        assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    }
    let mut next = first.plan.unwrap();
    next.title = "Revised plan".into();
    save(1, Some(next));
    let run = f.core.runs.admit(&f.thread, "continue", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    save(2, None);
    let run = f.core.runs.admit(&f.thread, "after detach", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let specs = seen.lock().unwrap();
    assert_eq!(specs.len(), 4);
    let first_prompt = &specs[0].user_prompt;
    assert!(first_prompt.contains("Original plan"));
    assert!(first_prompt.contains("Stay in scope"));
    assert!(first_prompt.ends_with("hello"));
    assert!(!first_prompt.contains("</system>"));
    assert!(!first_prompt.contains(&secret));
    assert!(!specs[0].context.contains("Original plan"));
    assert!(specs[0].prompt.ends_with(first_prompt.as_str()));
    assert_eq!(specs[1].user_prompt, "/compact");
    assert!(specs[2].user_prompt.contains("Revised plan"));
    assert!(specs[2].user_prompt.contains("\"revision\":2"));
    assert!(!specs[2].user_prompt.contains("Original plan"));
    assert_eq!(specs[3].user_prompt, "after detach");
    let log = timeline(&f);
    assert!(!log.contains("Original plan"));
    assert!(!log.contains("Revised plan"));
}

const INVOICE_COUNT: usize = 500;

// The driver has no memory of prior turns. Replaying a stale checklist would
// repeat all 500 reads, so the stored call sequence exposes a lost checkpoint.
fn invoice_driver() -> Script {
    Arc::new(|spec, events, _| {
        tokio::spawn(async move {
            if spec.kind == RunKind::Compact {
                assert_eq!(spec.user_prompt, "/compact");
                events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacted".into(),
                            value: json!({ "trigger": "manual", "afterTokens": 120 }),
                        }
                        .into(),
                    )
                    .await
                    .unwrap();
            } else {
                let saved: orbyn_contracts::SessionPlanState = spec
                    .user_prompt
                    .lines()
                    .find_map(|line| serde_json::from_str(line).ok())
                    .expect("the driver must receive the accepted session plan");
                let plan = saved.plan.unwrap();
                let next = plan.steps.iter().find(|step| !step.completed).unwrap();
                let calls = match next.id.as_str() {
                    "inspect" => INVOICE_COUNT,
                    "verify" => 1,
                    other => panic!("unexpected assignment {other}"),
                };
                for index in 0..calls {
                    let id = format!("{}-{index}", next.id);
                    for event in [
                        AgUiEvent::ToolCallStart {
                            tool_call_id: id.clone(),
                            tool_call_name: "read_file".into(),
                        },
                        AgUiEvent::ToolCallArgs {
                            tool_call_id: id.clone(),
                            delta: json!({"path": format!("{id}.csv")}).to_string(),
                        },
                        AgUiEvent::ToolCallEnd {
                            tool_call_id: id.clone(),
                        },
                        AgUiEvent::ToolCallResult {
                            message_id: format!("result-{id}"),
                            tool_call_id: id,
                            content: "date,amount".into(),
                            role: Some("tool".into()),
                        },
                    ] {
                        events.send(event.into()).await.unwrap();
                    }
                }
                events.send(text("Files checked")).await.unwrap();
            }
            events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await
                .unwrap();
        })
    })
}

async fn invoice_turn(f: &Fixture, prompt: &str) -> String {
    let mut changes = f.core.store.subscribe_run_changes();
    let run = f.core.runs.admit(&f.thread, prompt, "t").unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let state = f.core.store.run(&run.id).unwrap().state;
            if state.is_terminal() {
                assert_eq!(state, RunState::Completed);
                break;
            }
            changes.changed().await.unwrap();
        }
    })
    .await
    .expect("invoice turn did not finish");
    run.id
}

#[tokio::test]
async fn forced_compaction_after_500_calls_keeps_the_accepted_step_and_resumes_once() {
    let f = fixture(invoice_driver()).await;
    let save = |expected_revision, plan| {
        f.core
            .store
            .update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision,
                    plan: Some(plan),
                },
            )
            .unwrap()
    };
    let initial = save(
        0,
        SessionPlan {
            id: String::new(),
            title: "Invoice exports".into(),
            markdown: "Inspect individual files before checking the export.".into(),
            constraints: "Read only".into(),
            steps: [
                ("inspect", "Inspect invoices"),
                ("verify", "Verify download"),
            ]
            .into_iter()
            .map(|(id, title)| SessionPlanStep {
                id: id.into(),
                title: title.into(),
                completed: false,
            })
            .collect(),
        },
    );
    let inspect = invoice_turn(&f, "Inspect the invoices").await;
    let mut plan = initial.plan.unwrap();
    plan.steps[0].completed = true;
    let accepted = save(initial.revision, plan);
    let compact = invoice_turn(&f, "/compact").await;
    assert_eq!(f.core.store.session_plan(&f.thread).unwrap(), accepted);
    let verify = invoice_turn(&f, "Continue").await;
    assert_eq!(f.core.store.session_plan(&f.thread).unwrap(), accepted);

    let mut starts = Vec::new();
    let mut results = Vec::new();
    let mut compacted = 0;
    // Read the full stored stream, including the boundary beyond the first page.
    let records = f.core.store.events_after(&f.thread, 0, 4096).unwrap();
    assert!(records.len() < 4096, "the fixture must inspect every event");
    for record in records {
        match record.event {
            AgUiEvent::ToolCallStart { tool_call_id, .. } => {
                starts.push((record.run_id, tool_call_id))
            }
            AgUiEvent::ToolCallResult { tool_call_id, .. } => {
                results.push((record.run_id, tool_call_id))
            }
            AgUiEvent::Custom { name, .. } if name == "context.compacted" => {
                assert_eq!(record.run_id.as_ref(), Some(&compact));
                assert_eq!(results.len(), INVOICE_COUNT);
                compacted += 1;
            }
            _ => {}
        }
    }
    assert_eq!(compacted, 1);
    let mut expected: Vec<_> = (0..INVOICE_COUNT)
        .map(|i| (Some(inspect.clone()), format!("inspect-{i}")))
        .collect();
    expected.push((Some(verify), "verify-0".into()));
    assert_eq!(starts, expected);
    assert_eq!(results, expected);
}
