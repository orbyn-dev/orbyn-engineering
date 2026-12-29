use super::*;

#[tokio::test]
async fn a_saved_mode_the_engine_lacks_runs_supervised() {
    use orbyn_contracts::PermissionMode::{Auto, FullAccess, Supervised};
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = seen.clone();
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        record.lock().unwrap().push(spec.mode);
        tokio::spawn(async move {
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let mut caps = capabilities();
    caps.permission_modes = crate::agents::permission_modes::offered("pi");
    let f = fixture_opts(
        script,
        FixtureOpts {
            capabilities: caps,
            ..Default::default()
        },
    )
    .await;
    for (saved, ran) in [(Auto, Supervised), (FullAccess, FullAccess)] {
        let patch = orbyn_contracts::UpdateThread {
            permission_mode: Some(saved),
            ..Default::default()
        };
        f.core.store.update_thread(&f.thread, &patch, "t").unwrap();
        let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
        assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
        assert_eq!(seen.lock().unwrap().last(), Some(&ran));
        // The thread keeps what was chosen; only the run is narrowed.
        let thread = f.core.store.thread(&f.thread).unwrap();
        assert_eq!(thread.lifecycle.unwrap().permission_mode, saved);
    }
}

#[tokio::test]
async fn provider_cannot_attest_a_skill_load() {
    let f = fixture(Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::Custom {
                        name: "skill.loaded".into(),
                        value: serde_json::json!({"skill_id":"how"}),
                    }
                    .into(),
                )
                .await;
            // An empty response independently fails the run. Supply a real reply
            // so this test isolates rejection of the provider's skill claim.
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    }))
    .await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(!events.iter().any(|row| matches!(&row.event,
        AgUiEvent::Custom {name, ..} if name == "skill.loaded")));
}

#[tokio::test]
async fn a_run_records_context_injection_evidence_and_provider_cannot_forge_it() {
    let f = fixture(Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(
                    AgUiEvent::Custom {
                        name: "context.injection".into(),
                        value: serde_json::json!({ "forged": true }),
                    }
                    .into(),
                )
                .await;
            let _ = events.send(text("done")).await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    }))
    .await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let events = f.core.store.events_after(&f.thread, 0, 500).unwrap();
    let injections: Vec<(Option<String>, serde_json::Value)> = events
        .iter()
        .filter_map(|row| match &row.event {
            AgUiEvent::Custom { name, value } if name == "context.injection" => {
                Some((row.run_id.clone(), value.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        injections.len(),
        1,
        "only the service record, never the provider's"
    );
    let (row_run, value) = &injections[0];
    assert_eq!(row_run.as_deref(), Some(run.id.as_str()));
    assert!(value.get("forged").is_none());
    assert_eq!(value["worker"], f.thread);
    assert_eq!(value["attempt"], run.id);
    assert_eq!(value["provider_confirmation"], "unknown");
    let kinds: Vec<&str> = value["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|source| source["kind"].as_str())
        .collect();
    assert!(kinds.contains(&"context"), "{kinds:?}");
    assert!(kinds.contains(&"brief"), "{kinds:?}");
    assert!(kinds.contains(&"provider"), "{kinds:?}");
}

#[tokio::test]
async fn completed_run_logs_in_order_and_leaves_no_residue() {
    let f = fixture(finished()).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(matches!(events[0].event, AgUiEvent::RunStarted { .. }));
    assert!(matches!(
        events.last().unwrap().event,
        AgUiEvent::RunFinished { .. }
    ));
    wait_idle(&f.core).await;
    assert_eq!(f.core.runs.active_count(), 0);
    assert!(!f.core.config.data_dir.join("runs").join(&run.id).exists());
}

#[tokio::test]
async fn a_run_records_the_attachments_its_message_carried() {
    let f = fixture(finished()).await;
    let attachment = f
        .core
        .add_attachment(&f.thread, "notes.txt", "text/plain", b"hello")
        .unwrap();
    let run = f
        .core
        .runs
        .admit_with(&f.thread, "go", std::slice::from_ref(&attachment.id), "t")
        .unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    let event = events
        .iter()
        .find(
            |event| matches!(&event.event, AgUiEvent::Custom { name, .. } if name == "user.attachments"),
        )
        .expect("a user.attachments event");
    assert_eq!(event.run_id.as_deref(), Some(run.id.as_str()));
    let AgUiEvent::Custom { value, .. } = &event.event else {
        unreachable!()
    };
    let sent = value
        .get("attachments")
        .and_then(Value::as_array)
        .expect("an attachments array");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["id"], json!(attachment.id));
    assert_eq!(sent[0]["name"], json!("notes.txt"));
    assert_eq!(sent[0]["mime"], json!("text/plain"));
    assert_eq!(sent[0]["size"], json!(5));
}

#[tokio::test]
async fn a_run_without_attachments_records_none() {
    let f = fixture(finished()).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(!events.iter().any(|event| matches!(
        &event.event,
        AgUiEvent::Custom { name, .. } if name == "user.attachments"
    )));
}

#[tokio::test]
async fn admission_is_durable_before_the_engine_starts() {
    let seen: Arc<Mutex<Option<RunState>>> = Arc::default();
    let store_slot: Arc<Mutex<Option<Arc<Store>>>> = Arc::default();
    let script: Script = {
        let seen = seen.clone();
        let store_slot = store_slot.clone();
        Arc::new(move |spec, events, _| {
            let store = store_slot.lock().unwrap().clone().unwrap();
            *seen.lock().unwrap() = Some(store.run(&spec.run_id).unwrap().state);
            tokio::spawn(async move {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    *store_slot.lock().unwrap() = Some(f.core.store.clone());
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_terminal(&f.core, &run.id).await;
    assert_eq!(*seen.lock().unwrap(), Some(RunState::Starting));
    drop(store_slot);
}

#[tokio::test]
async fn second_admission_is_thread_busy() {
    let script: Script = Arc::new(|_, events, cancel| {
        tokio::spawn(async move {
            cancel.cancelled().await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    assert!(matches!(
        f.core.runs.admit(&f.thread, "again", "t"),
        Err(CoreError::ThreadBusy)
    ));
    f.core.runs.cancel(&run.id).unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Cancelled);
}

#[tokio::test]
async fn stopping_an_engine_family_cancels_only_its_running_runs_and_counts_them() {
    let script: Script = Arc::new(|_, events, cancel| {
        tokio::spawn(async move {
            cancel.cancelled().await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    assert_eq!(f.core.stop_engine_runs("cursor"), 0, "another family");
    assert_eq!(f.core.store.run(&run.id).unwrap().state, RunState::Running);
    assert_eq!(f.core.stop_engine_runs("script"), 1);
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Cancelled);
    assert_eq!(f.core.stop_engine_runs("script"), 0, "nothing left to stop");
}

#[tokio::test]
async fn accepted_cancel_before_driver_start_finishes_wins_over_its_failure() {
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
    f.core
        .set_preferences(
            None,
            &std::collections::BTreeMap::from([
                ("auto_resume_limited_threads".into(), json!(true)),
                ("snooze_limited_threads".into(), json!(true)),
            ]),
        )
        .unwrap();
    let run = f.core.runs.admit(&f.thread, "go", "tester").unwrap();
    await_signal("the driver's start_run to be entered", &entered).await;
    assert_eq!(f.core.store.run(&run.id).unwrap().state, RunState::Starting);
    f.core.runs.cancel(&run.id).unwrap();
    release.notify_one();
    assert_eq!(
        until_terminal(&f.core, &run.id).await,
        RunState::Cancelled,
        "accepted stop lost to startup failure: {:?}",
        f.core.store.run(&run.id).unwrap()
    );
    assert!(f.core.store.run(&run.id).unwrap().error.is_none());
    wait_idle(&f.core).await;
    assert_eq!(f.core.runs.active_count(), 0);
    assert!(
        f.core
            .store
            .thread(&f.thread)
            .unwrap()
            .lifecycle
            .unwrap()
            .limit
            .is_none()
    );
    assert!(f.core.store.due_resumes(i64::MAX).unwrap().is_empty());
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(!events.iter().any(|event| matches!(&event.event, AgUiEvent::Custom { name, .. } if name == "engine.sign_in_required")));
}

#[tokio::test]
async fn late_rejected_steer_after_cancel_remains_held_without_starting_work() {
    let f = fixture(finished()).await;
    let run = f.core.runs.admit(&f.thread, "original", "tester").unwrap();
    f.core.store.request_stop(&run.id).unwrap();
    f.core
        .store
        .finish_run(&run.id, RunState::Completed, None)
        .unwrap();
    let scope = RunScope {
        run_id: run.id.clone(),
        thread_id: f.thread.clone(),
        project_id: f
            .core
            .store
            .thread(&f.thread)
            .expect("the fixture thread exists")
            .project_id,
        engine: "script".into(),
        family: "script".into(),
        write_scope: None,
        mode: PermissionMode::Supervised,
    };
    f.core.runs.requeue_steer(
        &scope,
        &SteerMessage {
            message_id: "late-steer".into(),
            prompt: "keep rejected prompt".into(),
        },
    );
    let queued = f.core.store.list_queue(&f.thread).unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].prompt, "keep rejected prompt");
    assert!(
        queued[0].held,
        "a rejected steer after cancelled commit must not start a new run"
    );
    wait_idle(&f.core).await;
    assert_eq!(f.core.runs.active_count(), 0);
    assert!(f.core.store.thread(&f.thread).unwrap().active_run.is_none());
    assert_eq!(f.core.store.list_queue(&f.thread).unwrap().len(), 1);
}

#[tokio::test]
async fn cancel_during_approval_denies_the_engine_and_expires_it() {
    let heard: Arc<Mutex<Option<Verdict>>> = Arc::default();
    let script: Script = {
        let heard = heard.clone();
        Arc::new(move |_, events, cancel| {
            let heard = heard.clone();
            tokio::spawn(async move {
                let verdict = request(&events).await;
                *heard.lock().unwrap() = Some(verdict);
                cancel.cancelled().await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Cancelled))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    set_supervised(&f);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    let approval = until_pending(&f.core, &f.thread).await;
    assert_eq!(
        f.core.store.run(&run.id).unwrap().state,
        RunState::AwaitingApproval
    );
    f.core.runs.cancel(&run.id).unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Cancelled);
    assert!(!heard.lock().unwrap().clone().unwrap().is_allowed());
    assert_eq!(
        f.core.store.approval(&approval.id).unwrap().state,
        ApprovalState::Expired
    );
}

#[tokio::test]
async fn engine_exit_during_approval_fails_the_run_and_expires() {
    let drop_events = Arc::new(tokio::sync::Notify::new());
    let wait_drop = drop_events.clone();
    let script: Script = Arc::new(move |_, events, _| {
        let wait_drop = wait_drop.clone();
        tokio::spawn(async move {
            let (reply, _verdict) = tokio::sync::oneshot::channel();
            let _ = events
                .send(EngineEvent::Permission(PermissionRequest {
                    kind: ActionKind::Command,
                    target: "ls".into(),
                    summary: "ls".into(),
                    detail: Value::Null,
                    paths: Vec::new(),
                    reply,
                    cancel: None,
                }))
                .await;
            wait_drop.notified().await;
            // Dropping `events` is the engine disappearing without a word.
        })
    });
    let f = fixture(script).await;
    set_supervised(&f);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    let approval = until_pending(&f.core, &f.thread).await;
    drop_events.notify_one();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    assert_eq!(
        f.core.store.approval(&approval.id).unwrap().state,
        ApprovalState::Expired
    );
}

#[tokio::test]
async fn a_stopped_host_fails_the_run_with_its_stable_code() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _ = events
                .send(EngineEvent::Finished(
                    crate::agents::driver::host::host_stopped(),
                ))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let stored = f.core.store.run(&run.id).unwrap();
    assert_eq!(
        stored.error.as_deref(),
        Some(crate::agents::driver::host::HOST_STOPPED)
    );
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    let (message, code) = events
        .iter()
        .find_map(|event| match &event.event {
            AgUiEvent::RunError { message, code } => Some((message, code)),
            _ => None,
        })
        .expect("a run error event");
    assert_eq!(message, crate::agents::driver::host::HOST_STOPPED);
    assert_eq!(code.as_deref(), Some("engine_host_stopped"));
    assert!(!events.iter().any(
        |event| matches!(&event.event, AgUiEvent::Custom { name, .. } if name == "engine.sign_in_required")
    ));
}

#[tokio::test]
async fn a_plain_failure_keeps_the_plain_code() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            // A plain failure that happens to use the host-stopped sentence is still
            // not a host stop: the code comes from the outcome, never the words.
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Failed(
                    crate::agents::driver::host::HOST_STOPPED.into(),
                )))
                .await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    let (message, code) = events
        .iter()
        .find_map(|event| match &event.event {
            AgUiEvent::RunError { message, code } => Some((message, code)),
            _ => None,
        })
        .expect("a run error event");
    assert_eq!(message, crate::agents::driver::host::HOST_STOPPED);
    assert_eq!(code.as_deref(), Some("engine_failed"));
}

#[tokio::test]
async fn decision_racing_run_end_cannot_land_on_a_finished_run() {
    let release = Arc::new(tokio::sync::Notify::new());
    let wait_release = release.clone();
    let script: Script = Arc::new(move |_, events, _| {
        let wait_release = wait_release.clone();
        tokio::spawn(async move {
            let asker = events.clone();
            tokio::spawn(async move { request(&asker).await });
            wait_release.notified().await;
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture(script).await;
    set_supervised(&f);
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    let approval = until_pending(&f.core, &f.thread).await;
    release.notify_one();
    until_terminal(&f.core, &run.id).await;
    assert!(matches!(
        f.core.gate.decide(&approval.id, true, true, "late"),
        Err(CoreError::AlreadyDecided(_))
    ));
    assert!(f.core.store.list_rules().unwrap().is_empty());
}

#[tokio::test]
async fn late_events_after_finish_change_nothing() {
    let sent_late = Arc::new(AtomicBool::new(false));
    let script: Script = {
        let sent_late = sent_late.clone();
        Arc::new(move |_, events, cancel| {
            let sent_late = sent_late.clone();
            tokio::spawn(async move {
                let _ = events.send(text("done")).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
                cancel.cancelled().await;
                // The receiver is gone or the run is closed; either way nothing lands.
                let _ = events.send(text("too late")).await;
                sent_late.store(true, Ordering::SeqCst);
            })
        })
    };
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    assert!(sent_late.load(Ordering::SeqCst));
    let events = f.core.store.events_after(&f.thread, 0, 100).unwrap();
    assert!(matches!(
        events.last().unwrap().event,
        AgUiEvent::RunFinished { .. }
    ));
    assert_eq!(
        f.core.store.run(&run.id).unwrap().state,
        RunState::Completed
    );
}

#[tokio::test]
async fn driver_that_ignores_cancel_is_still_torn_down() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    tokio::time::pause();
    f.core.runs.cancel(&run.id).unwrap();
    tokio::task::yield_now().await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::advance(STOP_TIMEOUT + Duration::from_millis(50)).await;
    tokio::time::resume();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Cancelled);
}

#[tokio::test]
async fn a_forced_stop_does_not_wait_for_an_engine_that_ignores_it() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    let started = std::time::Instant::now();
    let stopped = f.core.runs.force_stop(&f.thread, "t").await.unwrap();
    assert!(started.elapsed() < STOP_TIMEOUT, "{:?}", started.elapsed());
    assert_eq!(stopped.run_id.as_deref(), Some(run.id.as_str()));
    assert_eq!(stopped.state, Some(RunState::Cancelled));
    let again = f.core.runs.force_stop(&f.thread, "t").await.unwrap();
    assert_eq!(again.run_id, None, "a second click changes nothing");
}

#[tokio::test]
async fn a_forced_stop_closes_a_run_nothing_owns() {
    let script: Script = Arc::new(|_, events, _| {
        tokio::spawn(async move {
            let _held_open = events;
            std::future::pending::<()>().await;
        })
    });
    let f = fixture(script).await;
    let run = f.core.runs.admit(&f.thread, "go", "t").unwrap();
    until_state(&f.core, &run.id, RunState::Running).await;
    let owner = f.core.runs.lock().remove(&run.id).unwrap();
    let stopped = f.core.runs.force_stop(&f.thread, "t").await.unwrap();
    assert_eq!(stopped.state, Some(RunState::Cancelled));
    owner.stops.force.cancel();
    let _ = owner.task.unwrap().await;
}
