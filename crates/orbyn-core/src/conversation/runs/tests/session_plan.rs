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
            steps: vec![
                SessionPlanStep {
                    acceptance: Some(format!("Check receipt {secret}")),
                    evidence: Some("PRIVATE-SOLO-NOTE".into()),
                    depends_on: None,
                    id: secret.clone(),
                    title: format!("Step {secret}"),
                    completed: false,
                    ..Default::default()
                },
                SessionPlanStep {
                    id: "follow-up".into(),
                    title: "Follow up".into(),
                    completed: false,
                    depends_on: Some(vec![secret.clone()]),
                    ..Default::default()
                },
            ],
        }),
    );
    let plan_id = first.plan.as_ref().unwrap().id.clone();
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
    assert!(first_prompt.contains("Prerequisites by step"));
    assert!(first_prompt.lines().any(|line| line == "[[],[1]]"));
    assert!(!first_prompt.contains("depends_on"));
    let sent: orbyn_contracts::SessionPlanState = first_prompt
        .lines()
        .find_map(|line| serde_json::from_str(line).ok())
        .unwrap();
    assert_eq!(sent.revision, 1);
    let sent = sent.plan.unwrap();
    assert_eq!(sent.id, plan_id);
    assert!(sent.constraints.contains("[hidden: "));
    assert!(
        sent.steps[0]
            .acceptance
            .as_deref()
            .unwrap()
            .contains("Check receipt [hidden: ")
    );
    assert!(sent.steps[0].evidence.is_none());
    assert!(
        specs
            .iter()
            .all(|spec| !spec.prompt.contains("PRIVATE-SOLO-NOTE")
                && !spec.context.contains("PRIVATE-SOLO-NOTE"))
    );
    assert!(!specs[0].context.contains("Original plan"));
    assert!(specs[0].prompt.ends_with(first_prompt.as_str()));
    assert_eq!(specs[1].user_prompt, "/compact");
    assert!(specs[2].user_prompt.contains("Revised plan"));
    assert!(specs[2].user_prompt.contains("\"revision\":2"));
    assert!(!specs[2].user_prompt.contains("Original plan"));
    assert_eq!(specs[3].user_prompt, "after detach");
    let log = timeline(&f);
    assert!(!log.contains("PRIVATE-SOLO-NOTE"));
    assert!(!log.contains("Original plan"));
    assert!(!log.contains("Revised plan"));
    assert!(!log.contains(&secret));
    for (index, spec) in specs.iter().enumerate() {
        let actual = receipts(&f, &spec.run_id);
        match index {
            0 | 2 => {
                let revision = if index == 0 { 1 } else { 2 };
                assert_eq!(actual, expected_pair(&plan_id, revision, 1, true));
            }
            _ => assert!(
                actual.is_empty(),
                "no receipt for compact or detached turns"
            ),
        }
    }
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
                assert!(spec.user_prompt.lines().any(|line| line == "[[],[1]]"));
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
                depends_on: (id == "verify").then(|| vec!["inspect".into()]),
                id: id.into(),
                title: title.into(),
                completed: false,
                ..Default::default()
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

    let plan_id = &accepted.plan.as_ref().unwrap().id;
    assert_eq!(receipts(&f, &inspect), expected_pair(plan_id, 1, 1, false));
    assert!(receipts(&f, &compact).is_empty());
    assert_eq!(receipts(&f, &verify), expected_pair(plan_id, 2, 1, false));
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

fn receipts(f: &Fixture, run: &str) -> Vec<(String, Value)> {
    f.core
        .store
        .events_after(&f.thread, 0, 4096)
        .unwrap()
        .into_iter()
        .filter(|entry| entry.run_id.as_deref() == Some(run))
        .filter_map(|entry| match entry.event {
            AgUiEvent::Custom { name, value } if name.starts_with("session_plan.") => {
                Some((name, value))
            }
            _ => None,
        })
        .collect()
}

fn expected_pair(plan_id: &str, revision: u32, attempt: u32, masked: bool) -> Vec<(String, Value)> {
    ["session_plan.prepared", "session_plan.included"].into_iter().map(|name| (
        name.into(), json!({"plan_id":plan_id,"revision":revision,"attempt":attempt,"constraints_masked":masked})
    )).collect()
}

fn attach_plan(f: &Fixture) -> SessionPlan {
    f.core
        .store
        .update_session_plan(
            &f.thread,
            &UpdateSessionPlan {
                expected_revision: 0,
                plan: Some(SessionPlan {
                    id: String::new(),
                    title: "Private objective".into(),
                    markdown: "Private document".into(),
                    constraints: "Only sample data".into(),
                    steps: vec![],
                }),
            },
        )
        .unwrap()
        .plan
        .unwrap()
}

#[tokio::test]
async fn a_failed_start_leaves_only_the_prepared_receipt() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let f = fixture_opts(
        finished(),
        FixtureOpts {
            start_failure: Some((entered.clone(), release.clone())),
            ..Default::default()
        },
    )
    .await;
    let plan = attach_plan(&f);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    let expected = expected_pair(&plan.id, 1, 1, false);
    assert_eq!(receipts(&f, &run.id), expected[..1]);
    release.notify_one();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    assert_eq!(receipts(&f, &run.id), expected[..1]);
    assert!(
        !f.core
            .store
            .events_after(&f.thread, 0, 200)
            .unwrap()
            .iter()
            .any(|e| {
                matches!(&e.event, AgUiEvent::Custom { name, .. }
            if name == "engine.selection" || name == "engine.routing")
            })
    );
}

#[tokio::test]
async fn provider_events_cannot_forge_a_plan_receipt() {
    let f = fixture(Arc::new(|_, events, _| {
        tokio::spawn(async move {
            for (name, value) in expected_pair("fake", 8, 1, false) {
                events
                    .send(AgUiEvent::Custom { name, value }.into())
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
    assert!(receipts(&f, &run.id).is_empty());
}

#[tokio::test]
async fn recovery_never_retargets_a_turn_after_an_edit_detach_or_new_attachment() {
    for change in ["same", "edit", "detach", "attach", "planless"] {
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let script: Script = {
            let (entered, release, calls) = (entered.clone(), release.clone(), calls.clone());
            Arc::new(move |_, events, _| {
                let (entered, release) = (entered.clone(), release.clone());
                let first = calls.fetch_add(1, Ordering::SeqCst) == 0;
                tokio::spawn(async move {
                    let outcome = if first {
                        entered.notify_one();
                        release.notified().await;
                        EngineOutcome::SessionLost
                    } else {
                        events.send(text("recovered")).await.unwrap();
                        EngineOutcome::Completed
                    };
                    events.send(EngineEvent::Finished(outcome)).await.unwrap();
                })
            })
        };
        let f = fixture(script).await;
        let plan = (!matches!(change, "attach" | "planless")).then(|| attach_plan(&f));
        let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
        tokio::time::timeout(Duration::from_secs(5), entered.notified())
            .await
            .unwrap();
        if change == "attach" {
            attach_plan(&f);
        } else if matches!(change, "edit" | "detach") {
            let edited = if change == "edit" {
                let mut edited = plan.clone().unwrap();
                edited.constraints.push_str(" in staging");
                Some(edited)
            } else {
                None
            };
            f.core
                .store
                .update_session_plan(
                    &f.thread,
                    &UpdateSessionPlan {
                        expected_revision: 1,
                        plan: edited,
                    },
                )
                .unwrap();
        }
        release.notify_one();
        let retry = matches!(change, "same" | "planless");
        let expected = if retry {
            RunState::Completed
        } else {
            RunState::Failed
        };
        assert_eq!(until_terminal(&f.core, &run.id).await, expected, "{change}");
        assert_eq!(calls.load(Ordering::SeqCst), if retry { 2 } else { 1 });
        let mut expected = Vec::new();
        if let Some(plan) = plan {
            expected.extend(expected_pair(&plan.id, 1, 1, false));
            if retry {
                expected.extend(expected_pair(&plan.id, 1, 2, false));
            }
        }
        assert_eq!(receipts(&f, &run.id), expected, "{change}");
    }
}

#[tokio::test]
async fn first_attachment_between_prompt_assembly_and_dispatch_blocks_the_planless_input() {
    let f = fixture(finished()).await;
    let thread = f.core.store.thread(&f.thread).unwrap();
    let (prompt, stamp) = f
        .core
        .runs
        .with_session_plan(&thread, EngineTier::Acp, "go".into())
        .unwrap();
    assert_eq!(prompt, "go");
    let prepare = || {
        f.core
            .store
            .prepare_solo_plan("unused", &thread.id, &thread.project_id, &stamp, false)
    };
    prepare().unwrap();
    attach_plan(&f);
    assert!(matches!(prepare(), Err(CoreError::Invalid(_))));
    f.core
        .store
        .update_session_plan(
            &f.thread,
            &UpdateSessionPlan {
                expected_revision: 1,
                plan: None,
            },
        )
        .unwrap();
    assert!(matches!(prepare(), Err(CoreError::Invalid(_))));
    let (_, detached) = f
        .core
        .runs
        .with_session_plan(&thread, EngineTier::Acp, "go".into())
        .unwrap();
    f.core
        .store
        .prepare_solo_plan("unused", &thread.id, &thread.project_id, &detached, false)
        .unwrap();
    assert!(!timeline(&f).contains("session_plan."));
}

#[tokio::test]
async fn an_edit_before_preparation_blocks_dispatch_but_an_edit_during_start_does_not_relabel_it() {
    let f = fixture(finished()).await;
    let store = &f.core.store;
    let thread = store.thread(&f.thread).unwrap();
    let plan = attach_plan(&f);
    let run = store
        .admit_run(crate::store::Admission {
            thread_id: &f.thread,
            prompt: "go",
            actor: "t",
        })
        .unwrap();
    store.mark_starting(&run.id).unwrap();
    let stamp = || {
        f.core
            .runs
            .with_session_plan(&thread, EngineTier::Acp, "go".into())
            .unwrap()
            .1
    };
    let old = stamp();
    store
        .update_session_plan(
            &f.thread,
            &UpdateSessionPlan {
                expected_revision: 1,
                plan: Some(plan.clone()),
            },
        )
        .unwrap();
    let prepare = |stamp: &crate::store::SoloPlanStamp| {
        store.prepare_solo_plan(&run.id, &thread.id, &thread.project_id, stamp, false)
    };
    assert!(matches!(prepare(&old), Err(CoreError::Invalid(_))));
    assert!(receipts(&f, &run.id).is_empty());
    let actual = stamp();
    prepare(&actual).unwrap();
    store
        .update_session_plan(
            &f.thread,
            &UpdateSessionPlan {
                expected_revision: 2,
                plan: None,
            },
        )
        .unwrap();
    store
        .mark_running_with_plan(&run.id, Some(&actual), false)
        .unwrap();
    assert_eq!(receipts(&f, &run.id), expected_pair(&plan.id, 2, 1, false));
    store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
}
