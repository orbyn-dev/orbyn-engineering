use super::*;

#[tokio::test]
async fn shell_stream_roles_keep_other_events() {
    let folder = super::super::fixture::TempDir::new("orbynd-shell-roles");
    let core = Arc::new(
        Core::open(orbyn_core::CoreConfig::new(
            folder.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap(),
    );
    let state = AppState {
        core: core.clone(),
        claude_auth: Arc::new(
            orbyn_core::agents::driver::claude::account::auth::ClaudeAuthManager::new(),
        ),
        access: Arc::new(crate::Access::new("token", vec![], None)),
        remote: false,
        ui_dir: None,
        images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
    };
    let mut auxiliary = Box::pin(
        shell_aux_events(State(state.clone()))
            .await
            .into_response()
            .into_body()
            .into_data_stream(),
    );
    let intent = orbyn_contracts::ShellEvent::ShowPreview {
        thread_id: "t".into(),
        tab_id: "p".into(),
    };
    core.shell.publish(intent.clone());
    let received = auxiliary.next().await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&received).contains("\"type\":\"show_preview\""));
    let mut main = Box::pin(
        shell_events(State(state))
            .await
            .into_response()
            .into_body()
            .into_data_stream(),
    );
    let received = main.next().await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&received).contains("\"type\":\"show_preview\""));
    assert!(
        tokio::time::timeout(Duration::from_millis(25), main.next())
            .await
            .is_err()
    );
    assert!(
        core.shell
            .on_line(r#"{"type":"menu_command","command":"usage.open"}"#)
    );
    for stream in [&mut auxiliary, &mut main] {
        let received = stream.next().await.unwrap().unwrap();
        assert!(String::from_utf8_lossy(&received).contains("\"command\":\"usage.open\""));
    }
}

#[test]
fn prompt_is_the_last_user_message_in_either_shape() {
    let input = json!({ "messages": [
        { "role": "user", "content": "first" },
        { "role": "assistant", "content": "x" },
        { "role": "user", "content": [{ "type": "text", "text": "second" }] },
    ]});
    assert_eq!(prompt_of(&input).as_deref(), Some("second"));
    assert_eq!(prompt_of(&json!({ "messages": [] })), None);
}

#[tokio::test]
async fn steer_markers_stay_out_of_an_external_run() {
    let folder = super::super::fixture::TempDir::new("orbynd-stream");
    let dir = folder.path().to_owned();
    let core = Arc::new(
        Core::open(orbyn_core::CoreConfig::new(
            dir.join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap(),
    );
    let mut projection = Projection {
        log: follower(&core, "t", 0),
        run_id: "r".into(),
        outgoing: VecDeque::new(),
        own_words: std::collections::HashSet::new(),
        finished: false,
    };
    let custom = |name: &str| ThreadEvent {
        seq: 1,
        thread_id: "t".into(),
        run_id: None,
        ts: String::new(),
        event: AgUiEvent::Custom {
            name: name.into(),
            value: json!({ "message_id": "m", "prompt": "typed text" }),
        },
    };
    for name in ["steer.failed", "steer.state"] {
        projection.project(&custom(name));
    }
    assert!(projection.outgoing.is_empty(), "{:?}", projection.outgoing);
    projection.project(&custom("other.marker"));
    assert_eq!(projection.outgoing.len(), 1);
}

#[tokio::test]
async fn thread_events_emits_resync_when_cursor_is_ahead_of_newest() {
    let folder = super::super::fixture::TempDir::new("orbynd-stream-resync");
    let dir = folder.path().to_owned();
    let core = Arc::new(
        Core::open(orbyn_core::CoreConfig::new(
            dir.join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap(),
    );
    let dir_str = dir.to_string_lossy().into_owned();
    let project = orbyn_core::crew::fixtures::project(&core, &dir_str, "p", false);
    let thread = orbyn_core::crew::fixtures::thread(
        &core,
        orbyn_core::crew::fixtures::ThreadSeed::new(&project.id, "t", "codex", &dir_str),
    );

    let state = crate::http::AppState {
        core,
        claude_auth: Arc::new(
            orbyn_core::agents::driver::claude::account::auth::ClaudeAuthManager::new(),
        ),
        access: Arc::new(crate::Access::new("token", vec![], None)),
        remote: false,
        ui_dir: None,
        images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
    };
    let app = routes().with_state(state);
    let served = super::super::fixture::Server::start(app, folder);
    let url = format!(
        "http://127.0.0.1:{}/api/threads/{}/events?after=99",
        served.port(),
        thread.id
    );
    let mut response = reqwest::Client::new().get(url).send().await.unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let chunk = tokio::time::timeout(Duration::from_secs(2), response.chunk())
        .await
        .expect("first SSE chunk arrives")
        .expect("chunk is ok")
        .expect("stream yields bytes");
    let text = String::from_utf8(chunk.to_vec()).unwrap();
    assert!(text.contains("event: resync"), "resync: {text}");
    assert!(text.contains("cursor_ahead"), "cursor_ahead: {text}");
}
