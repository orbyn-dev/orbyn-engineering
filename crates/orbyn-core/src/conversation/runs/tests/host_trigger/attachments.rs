use super::*;

#[tokio::test]
async fn oversized_image_never_rotates_into_a_text_only_run() {
    let f = fixture(Arc::new(|_, _, _| panic!("rejected before engine start"))).await;
    let store = &f.core.store;
    store
        .set_thread_usage(
            &f.thread,
            Some(&ThreadUsage {
                total_tokens: Some(0),
                context_window: Some(8_192),
                raw: json!({}),
            }),
        )
        .unwrap();
    let image = f
        .core
        .add_attachment(&f.thread, "shot.png", "image/png", b"png")
        .unwrap();
    let run = f
        .core
        .runs
        .admit_with(&f.thread, "Explain this", &[image.id], "t")
        .unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
    let error = store.run(&run.id).unwrap().error.unwrap();
    assert!(
        error.contains("exceed this model's context window (8192 tokens)"),
        "{error}"
    );
    wait_code(&f.core, &f.thread, "replay_unsafe").await;
    assert_eq!(store.run_count(&f.thread).unwrap(), 1);
    assert_eq!(count_code(&f.core, &f.thread, "retry_allowed"), 0);
    assert!(store.list_context_handoffs(&f.thread).unwrap().is_empty());
    assert!(
        store
            .latest_custom_event_seq(&f.thread, "engine.session_restarted")
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn provider_rejection_with_files_never_compacts_or_retries_after_reduction() {
    for reduced in [false, true] {
        let script: Script = Arc::new(move |_, events, _| {
            tokio::spawn(async move {
                if reduced {
                    let _ = events
                        .send(compacted(json!({"trigger": "auto", "afterTokens": 100})))
                        .await;
                }
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Failed(
                        "context length exceeded".into(),
                    )))
                    .await;
            })
        });
        let f = fixture_family("kiro-files", "kiro", script).await;
        enable_host_trigger(&f.core, &f.thread);
        let file = f
            .core
            .add_attachment(&f.thread, "notes.txt", "text/plain", b"notes")
            .unwrap();
        let run = f
            .core
            .runs
            .admit_with(&f.thread, "Read this", &[file.id], "t")
            .unwrap();
        assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Failed);
        wait_code(&f.core, &f.thread, "replay_unsafe").await;
        assert_eq!(f.core.store.run_count(&f.thread).unwrap(), 1);
        assert_eq!(count_code(&f.core, &f.thread, "retry_allowed"), 0);
        assert_eq!(
            count_code(&f.core, &f.thread, "host_compaction_requested"),
            0
        );
    }
}
