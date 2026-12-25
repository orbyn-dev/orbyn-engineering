use super::*;
use crate::http::mux::QUEUE;

#[tokio::test]
async fn shell_topics_both_forward_ordinary_events() {
    let folder = crate::routes::fixture::TempDir::new("orbynd-mux-shell-roles");
    let core = Arc::new(
        Core::open(orbyn_core::CoreConfig::new(
            folder.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap(),
    );
    let hub = Arc::new(Hub::default());
    let (id, mut rx, _lease) = hub.open("test").unwrap();
    let tx = hub.sender(&id, "test").unwrap();
    let aux = start(
        core.clone(),
        hub.clone(),
        id.clone(),
        tx.clone(),
        "shell-auxiliary".into(),
        Topic::ShellAuxiliary,
        0,
        None,
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while core.shell.status().windows < 1 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    core.shell
        .publish(orbyn_contracts::ShellEvent::ShowPreview {
            thread_id: "t".into(),
            tab_id: "p".into(),
        });
    let first = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.topic, "shell-auxiliary");
    assert!(matches!(first.body, Body::Event(ref value) if value["type"] == "show_preview"));
    let main = start(
        core.clone(),
        hub.clone(),
        id.clone(),
        tx,
        "shell".into(),
        Topic::Shell,
        0,
        None,
    )
    .await
    .unwrap();
    let held = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held.topic, "shell");
    assert!(matches!(held.body, Body::Event(ref value) if value["type"] == "show_preview"));
    assert!(
        tokio::time::timeout(Duration::from_millis(25), rx.recv())
            .await
            .is_err()
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        while core.shell.status().windows < 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(
        core.shell
            .on_line(r#"{"type":"menu_command","command":"usage.open"}"#)
    );
    let mut names = Vec::new();
    for _ in 0..2 {
        names.push(
            tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .unwrap()
                .unwrap()
                .topic,
        );
    }
    names.sort();
    assert_eq!(names, ["shell", "shell-auxiliary"]);
    aux.abort();
    main.abort();
}

/// Stands for a shell watch or an explorer lease: dropped when the task holding it ends.
struct Held(#[allow(dead_code)] tokio::sync::oneshot::Sender<()>);

#[tokio::test]
async fn a_stream_that_takes_no_frame_is_closed_and_its_topic_tasks_release_what_they_hold() {
    let hub = Arc::new(Hub::with_patience(Duration::from_millis(50)));
    let (id, rx, _lease) = hub.open("alice").unwrap();
    let tx = hub.sender(&id, "alice").unwrap();
    let (held_tx, released) = tokio::sync::oneshot::channel::<()>();
    let held = Held(held_tx);
    let task = tokio::spawn(async move {
        let _held = held;
        std::future::pending::<()>().await;
    });
    hub.attach(&id, "alice", "shell", task.abort_handle())
        .unwrap();
    // The client reads nothing: the queue fills to 1,024 frames, and the next one waits out the patience.
    for n in 0..QUEUE {
        assert!(
            put(&hub, &id, &tx, control("shell", "resync", None)).await,
            "frame {n} fits"
        );
    }
    assert_eq!(hub.open_count(), 1);
    assert!(
        !put(&hub, &id, &tx, control("shell", "resync", None)).await,
        "the 1,025th frame closes the stream"
    );
    assert_eq!(hub.open_count(), 0, "the stream is gone");
    assert!(
        released.await.is_err(),
        "the shell watch and explorer lease the tasks held are released"
    );
    assert!(matches!(hub.sender(&id, "alice"), Err(CoreError::Gone(_))));
    drop(rx);
}

#[tokio::test]
async fn worktree_follow_returns_immediately_and_streams_frames_once_async_setup_completes() {
    let hub = Arc::new(Hub::with_patience(Duration::from_secs(1)));
    let (id, mut rx, _lease) = hub.open("alice").unwrap();
    let tx = hub.sender(&id, "alice").unwrap();
    let (release, ready) = tokio::sync::oneshot::channel::<()>();
    let topic = "vcs-status:[[\"p1\",\"wt-1\"]]".to_owned();
    let handle = spawn_worktree_follow(
        hub.clone(),
        id.clone(),
        tx,
        topic.clone(),
        Vec::new(),
        async move {
            let _ = ready.await;
            Ok(stream::iter(vec![
                json!({ "branch": "main", "changed": 0 }),
            ]))
        },
    );
    // The subscribe path returned a JoinHandle without awaiting `ready`.
    assert!(rx.try_recv().is_err());
    release.send(()).unwrap();
    let first = rx.recv().await.expect("initial snapshot frame");
    assert_eq!(first.topic, topic);
    match first.body {
        Body::Event(payload) => assert_eq!(payload["branch"], "main"),
        Body::RawThreadEvent(_) => panic!("expected value event, got raw thread event"),
        Body::Control(word, reason) => panic!("expected event, got control {word} {reason:?}"),
    }
    let closed = rx.recv().await.expect("closed frame when stream ends");
    assert!(matches!(closed.body, Body::Control("closed", Some("gone"))));
    let _ = handle.await;
}

#[tokio::test]
async fn worktree_follow_emits_closed_control_when_async_setup_fails() {
    let hub = Arc::new(Hub::with_patience(Duration::from_secs(1)));
    let (id, mut rx, _lease) = hub.open("alice").unwrap();
    let tx = hub.sender(&id, "alice").unwrap();
    let topic = "vcs-branch:[[\"p1\",\"wt-1\"]]".to_owned();
    let handle = spawn_worktree_follow::<Value, stream::Empty<Value>, _>(
        hub.clone(),
        id.clone(),
        tx,
        topic.clone(),
        Vec::new(),
        async { Err(CoreError::NotFound("worktree".into())) },
    );
    let frame = rx.recv().await.expect("closed control frame");
    assert_eq!(frame.topic, topic);
    assert!(matches!(
        frame.body,
        Body::Control("closed", Some("not_found"))
    ));
    let _ = handle.await;
}

#[test]
fn parses_crew_channel_topics_and_rejects_empty_ids() {
    assert!(matches!(
        Topic::parse("crew-channel:thread-123"),
        Ok(Topic::CrewChannel(ref id)) if id == "thread-123"
    ));
    assert!(Topic::parse("crew-channel:").is_err());
    assert!(matches!(
        Topic::parse("account-approval"),
        Ok(Topic::AccountApproval)
    ));
    assert!(matches!(
        Topic::parse("account-approvals"),
        Ok(Topic::AccountApprovals)
    ));
}

#[tokio::test]
async fn crew_channel_topic_delivers_a_snapshot_then_an_update_and_refuses_a_blank_id() {
    use orbyn_contracts::{CrewThreadMode, ThreadPostRequest};
    use orbyn_core::{Core, CoreConfig};

    let folder = crate::routes::fixture::TempDir::new("stream-mux-crew");
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    let core = Arc::new(Core::open(config).unwrap());
    let project = orbyn_core::crew::fixtures::project(&core, &dir.to_string_lossy(), "p", false);

    let hub = Arc::new(Hub::with_patience(Duration::from_secs(1)));
    let (id, mut rx, _lease) = hub.open("alice").unwrap();
    let tx = hub.sender(&id, "alice").unwrap();
    start(
        core.clone(),
        hub.clone(),
        id.clone(),
        tx,
        "crew-channel:th-mux".into(),
        Topic::CrewChannel("th-mux".into()),
        0,
        None,
    )
    .await
    .unwrap();

    let first = rx.recv().await.unwrap();
    assert_eq!(first.topic, "crew-channel:th-mux");
    assert_eq!(first.seq, Some(1));
    match first.body {
        Body::Event(value) => {
            assert_eq!(value["kind"], "snapshot");
            assert_eq!(value["event"]["thread_id"], "th-mux");
            assert_eq!(value["event"]["state"], "idle");
        }
        _ => panic!("expected a snapshot event"),
    }

    // A Solo post reaches the same broadcast the separate channel route reads.
    core.crew_post_thread_channel(
        "th-mux",
        &ThreadPostRequest {
            project_id: project.id,
            text: "hello".into(),
            mode: Some(CrewThreadMode::Solo),
            reply_to_task_id: None,
            run_solo_once: false,
            estimated_files: None,
            requires_new_test: false,
            target_bot_id: None,
        },
    )
    .await
    .unwrap();
    let update = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(update.seq, Some(2));
    match update.body {
        Body::Event(value) => {
            assert_eq!(value["kind"], "update");
            assert_eq!(value["event"]["state"], "cos_direct");
        }
        _ => panic!("expected an update event"),
    }

    // The subscribe answers the topic's own refusal for an id it cannot use.
    let (id, _rx, _lease) = hub.open("bob").unwrap();
    let tx = hub.sender(&id, "bob").unwrap();
    let refused = start(
        core,
        hub.clone(),
        id,
        tx,
        "crew-channel:   ".into(),
        Topic::CrewChannel("   ".into()),
        0,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(refused, CoreError::Invalid(_)), "{refused:?}");
}

#[tokio::test]
async fn epoch_mismatch_emits_resync_control_frame() {
    use orbyn_core::{Core, CoreConfig};

    let folder = crate::routes::fixture::TempDir::new("stream-mux-epoch");
    let dir = folder.path().to_owned();
    let config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    let core = Arc::new(Core::open(config).unwrap());

    let hub = Arc::new(Hub::with_patience(Duration::from_secs(1)));
    let (id, mut rx, _lease) = hub.open("alice").unwrap();
    let tx = hub.sender(&id, "alice").unwrap();
    start(
        core,
        hub,
        id,
        tx,
        "thread:any-thread".into(),
        Topic::Thread("any-thread".into()),
        0,
        Some("stale-epoch".into()),
    )
    .await
    .unwrap();

    let frame = rx.recv().await.expect("resync control frame");
    assert_eq!(frame.topic, "thread:any-thread");
    assert!(
        matches!(frame.body, Body::Control("resync", Some("epoch_mismatch"))),
        "expected epoch_mismatch resync"
    );
}

#[tokio::test]
async fn usage_scan_topic_sends_the_progress_snapshot_first() {
    use orbyn_core::{Core, CoreConfig};

    assert!(matches!(Topic::parse("usage-scan"), Ok(Topic::UsageScan)));
    let folder = crate::routes::fixture::TempDir::new("stream-mux-usage-scan");
    let dir = folder.path().to_owned();
    let config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    let core = Arc::new(Core::open(config).unwrap());
    let hub = Arc::new(Hub::with_patience(Duration::from_secs(1)));
    let (id, mut rx, _lease) = hub.open("alice").unwrap();
    let tx = hub.sender(&id, "alice").unwrap();
    start(
        core,
        hub,
        id,
        tx,
        "usage-scan".into(),
        Topic::UsageScan,
        0,
        None,
    )
    .await
    .unwrap();

    let first = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.topic, "usage-scan");
    assert_eq!(first.seq, None);
    match first.body {
        Body::Event(value) => {
            assert_eq!(value["running"], false);
            assert_eq!(value["engines"].as_array().unwrap().len(), 6);
        }
        _ => panic!("expected a progress event"),
    }
}

#[tokio::test]
async fn engine_host_topic_sends_the_list_first_then_each_change_including_a_restart_countdown() {
    use orbyn_core::agents::driver::host::{HostConfig, Timings};
    use orbyn_core::{Core, CoreConfig};

    assert!(matches!(Topic::parse("engine-host"), Ok(Topic::EngineHost)));
    let folder = crate::routes::fixture::TempDir::new("stream-mux-engine-host");
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    config.engines.engine_host = Some(HostConfig {
        program: dir.join("missing-engine-host"),
        cursor: true,
        acp: false,
        pi: false,
        timings: Timings {
            backoff_base: Duration::from_secs(30),
            backoff_cap: Duration::from_secs(30),
            ..Timings::default()
        },
    });
    let core = Arc::new(Core::open(config).unwrap());
    let hub = Arc::new(Hub::with_patience(Duration::from_secs(1)));
    let (id, mut rx, _lease) = hub.open("alice").unwrap();
    let tx = hub.sender(&id, "alice").unwrap();
    start(
        core.clone(),
        hub,
        id,
        tx,
        "engine-host".into(),
        Topic::EngineHost,
        0,
        None,
    )
    .await
    .unwrap();

    macro_rules! next_cursor {
        () => {{
            let frame = tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .unwrap()
                .unwrap();
            let Body::Event(value) = frame.body else {
                panic!("expected a host list");
            };
            value
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["family"] == "cursor")
                .cloned()
                .unwrap()
        }};
    }
    let first = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((first.topic.as_str(), first.seq), ("engine-host", None));
    let Body::Event(list) = first.body else {
        panic!("expected a host list");
    };
    let families = list.as_array().unwrap();
    assert_eq!(families.len(), 5);
    let cursor = families
        .iter()
        .find(|entry| entry["family"] == "cursor")
        .unwrap();
    assert_eq!(cursor["state"], "not_started");
    assert!(
        tokio::time::timeout(Duration::from_millis(50), rx.recv())
            .await
            .is_err()
    );
    let restarted = core
        .engines
        .host_control("cursor", true, false, "test")
        .await
        .unwrap();
    assert_eq!(serde_json::to_value(restarted.state).unwrap(), "restarting");
    let restarting = loop {
        let cursor = next_cursor!();
        if cursor["state"] == "restarting" {
            assert!(cursor["restart"]["next_try_seconds"].as_u64().unwrap() > 1);
            break cursor;
        }
    };
    let wait = restarting["restart"]["next_try_seconds"].as_u64().unwrap();
    let counted = loop {
        let cursor = next_cursor!();
        if cursor["state"] == "restarting" {
            let next = cursor["restart"]["next_try_seconds"].as_u64().unwrap();
            if next < wait {
                break next;
            }
        }
    };
    assert!(counted < wait);
    core.engines.host_shutdown().await;
}

#[tokio::test]
async fn voice_topic_rejects_remote_subscriptions_and_sends_local_status_first() {
    use axum::response::IntoResponse;
    use orbyn_core::plugins::voice::VoiceStartRequest;
    use orbyn_voice::asr::FakeAsrBackend;
    use orbyn_voice::audio::FakeAudioSource;
    use orbyn_voice::vad::EnergyVad;

    let folder = crate::routes::fixture::TempDir::new("stream-mux-voice");
    let core = Arc::new(
        Core::open(orbyn_core::CoreConfig::new(
            folder.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap(),
    );
    let access = Arc::new(crate::Access::new("token", vec![], None));
    let mut state = AppState::new(core.clone(), access, true, None);
    let mut headers = HeaderMap::new();
    headers.insert("authorization", "Bearer token".parse().unwrap());
    let (id, mut rx, _lease) = state.access.streams.open("bearer").unwrap();
    let follow = |state, stream_id| {
        subscribe(
            State(state),
            Path(stream_id),
            headers.clone(),
            ApiJson(Subscribe {
                topic: "voice".into(),
                last_seq: None,
                epoch: None,
            }),
        )
    };
    let denied = follow(state.clone(), id.clone()).await.into_response();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert!(rx.try_recv().is_err());
    state.remote = false;
    let accepted = follow(state.clone(), id.clone()).await.into_response();
    assert_eq!(accepted.status(), StatusCode::NO_CONTENT);
    let first = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.topic, "voice");
    let Body::Event(value) = first.body else {
        panic!("expected voice status");
    };
    assert_eq!(
        value,
        json!({"kind": "status", "event": core.voice_status().unwrap()})
    );

    // An unsubscribed window must not receive the next session's transcripts.
    let (other, mut detached, _other_lease) = state.access.streams.open("bearer").unwrap();
    let joined = follow(state.clone(), other.clone()).await.into_response();
    assert_eq!(joined.status(), StatusCode::NO_CONTENT);
    let snapshot = tokio::time::timeout(Duration::from_secs(5), detached.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.topic, "voice");
    let removed = unsubscribe(
        State(state),
        Path(other),
        headers.clone(),
        ApiJson(Unsubscribe {
            topic: "voice".into(),
        }),
    )
    .await
    .into_response();
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);

    let started = core
        .voice
        .start_with_runtime(
            &orbyn_contracts::VoiceConfig {
                enabled: true,
                ..Default::default()
            },
            VoiceStartRequest::default(),
            Box::new(FakeAudioSource::speech_with_silence(160, 480, 640)),
            Box::new(FakeAsrBackend::with_transcript("test voice")),
            Box::new(EnergyVad::new(0.05, 320)),
            None,
        )
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut partial = false;
        loop {
            let frame = rx.recv().await.unwrap();
            assert_eq!(frame.topic, "voice");
            let Body::Event(value) = frame.body else {
                panic!("expected voice transcript");
            };
            assert_eq!(value["kind"], "transcript");
            let event = &value["event"];
            assert_eq!(event["session_id"], started.session_id);
            if event["is_final"] == true {
                assert!(partial);
                assert_eq!(event["text"], "test voice");
                break;
            }
            partial |= event["text"].as_str().is_some_and(|text| !text.is_empty());
        }
    })
    .await
    .unwrap();
    assert!(detached.try_recv().is_err());
}
