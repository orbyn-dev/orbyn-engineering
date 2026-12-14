#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used)]

mod common;

use common::{SseMode, spawn_mock_server};
use futures_util::StreamExt;
use orbyn_contracts::{ShellEvent, ThreadChannelState};
use orbyn_mobile_ffi::{
    MobileApprovalState, MobileBotState, MobileClient, MobileConfig, MobileError, MobileEvent,
};

#[tokio::test]
async fn config_validates_endpoints_and_redacts_secrets() {
    assert!(MobileConfig::new("https://orbyn.example.com", "tok").is_ok());
    assert!(MobileConfig::new("http://localhost:8080", "tok").is_ok());
    assert!(MobileConfig::new("http://127.0.0.1:8080", "tok").is_ok());
    assert!(MobileConfig::new("http://[::1]:8080", "tok").is_ok());
    assert!(matches!(
        MobileConfig::new("http://example.com", "tok"),
        Err(MobileError::InvalidEndpoint(_))
    ));

    let cfg = MobileConfig::new("https://orbyn.example.com", "bearer-secret-99")
        .expect("valid")
        .with_person_key("person-secret-88")
        .expect("valid key");
    let debug = format!("{cfg:?}");
    assert!(!debug.contains("bearer-secret-99"));
    assert!(!debug.contains("person-secret-88"));
    assert!(debug.contains("<redacted>"));
}

#[tokio::test]
async fn exercises_all_routes_headers_encoding_and_projections() {
    let (base_url, state) = spawn_mock_server().await;
    let cfg = MobileConfig::new(&base_url, "bearer-tok")
        .expect("valid cfg")
        .with_person_key("person-key-1")
        .expect("valid person key");
    let client = MobileClient::new(cfg).expect("client builds");

    let pending = client.list_pending_approvals().await.expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].state, MobileApprovalState::Pending);

    let allowed = client
        .decide_approval("app-1", true, true, None)
        .await
        .expect("allow approval");
    assert_eq!(allowed.state, MobileApprovalState::Allowed);

    let denied = client
        .decide_approval("app/with space", false, false, Some("use safer flag"))
        .await
        .expect("deny approval");
    assert_eq!(denied.state, MobileApprovalState::Denied);
    assert_eq!(denied.id, "app/with space");
    assert!(denied.detail_json.contains("use safer flag"));

    let threads = client.list_threads().await.expect("threads");
    assert_eq!(threads.len(), 1);
    assert!(threads[0].is_running);

    let thread = client.get_thread("t/a b").await.expect("get thread");
    assert_eq!(thread.id, "t/a b");

    let decision = client
        .send_crew_followup("thread-1", "proj-1", "check tests", Some("reviewer"))
        .await
        .expect("crew followup");
    assert_eq!(decision.state, ThreadChannelState::Dispatched);

    client
        .enqueue_followup("thread-1", "follow up prompt")
        .await
        .expect("enqueue");

    let strip = client.get_team_strip("thread-1").await.expect("team strip");
    assert_eq!(strip.bots[0].state, MobileBotState::Reviewing);

    let plan = client.get_session_plan("thread-1").await.expect("plan");
    assert_eq!(plan.completed_steps, 1);
    assert_eq!(plan.total_steps, 2);
    assert_eq!(plan.progress_percent, 50);

    let diff = client.get_diff_summary("thread-1").await.expect("diff");
    assert_eq!(diff.file_count, 1);
    assert_eq!(diff.total_additions, 15);
    assert_eq!(diff.total_deletions, 4);

    let events = client
        .stream_events()
        .await
        .expect("open sse")
        .collect::<Vec<_>>()
        .await;
    assert_eq!(events.len(), 3);
    assert_eq!(events[0], Ok(MobileEvent::KeepAlive));
    assert_eq!(events[1], Ok(MobileEvent::Shell(ShellEvent::Changed)));
    assert_eq!(
        events[2],
        Ok(MobileEvent::Custom {
            event_type: Some("custom.ping".to_owned()),
            id: Some("7".to_owned()),
            data: "hello\nworld".to_owned(),
        })
    );

    let recorded = state.requests.lock().expect("lock requests").clone();
    assert_eq!(recorded.len(), 11);
    for req in &recorded {
        assert_eq!(req.auth.as_deref(), Some("Bearer bearer-tok"));
    }

    let is_person_route = |uri: &str| uri.ends_with("/decide") || uri.ends_with("/channel/post");
    for req in &recorded {
        if is_person_route(&req.raw_uri) {
            assert_eq!(
                req.person_key.as_deref(),
                Some("person-key-1"),
                "missing person key on {}",
                req.raw_uri
            );
        } else {
            assert!(
                req.person_key.is_none(),
                "leaked person key onto {} {}",
                req.method,
                req.raw_uri
            );
        }
    }

    assert!(
        recorded
            .iter()
            .any(|r| r.raw_uri == "/api/threads/thread-1/queue" && r.person_key.is_none())
    );
    assert!(
        recorded
            .iter()
            .any(|r| r.raw_uri == "/api/shell/events" && r.person_key.is_none())
    );

    assert!(
        recorded
            .iter()
            .any(|r| r.raw_uri == "/api/approvals/app%2Fwith%20space/decide")
    );
    assert!(
        recorded
            .iter()
            .any(|r| r.raw_uri == "/api/threads/t%2Fa%20b")
    );
}

#[tokio::test]
async fn rejects_oversized_sse_frames_and_maps_http_errors() {
    let (base_url, state) = spawn_mock_server().await;
    let cfg = MobileConfig::new(&base_url, "bearer-tok").expect("valid cfg");
    let client = MobileClient::new(cfg).expect("client builds");

    *state.sse_mode.lock().expect("lock sse_mode") = SseMode::Oversized;
    let sse_results = client
        .stream_events()
        .await
        .expect("stream connects")
        .collect::<Vec<_>>()
        .await;
    assert_eq!(sse_results.len(), 1);
    assert!(matches!(
        sse_results[0],
        Err(MobileError::SseFrameTooLarge { .. })
    ));

    for (status, body, expected_code, expected_msg) in [
        (
            401,
            r#"{"code":"unauthorized","message":"Sign in to use this service."}"#,
            "unauthorized",
            "Sign in to use this service.",
        ),
        (
            403,
            r#"{"code":"person_required","message":"Needs desktop person key."}"#,
            "person_required",
            "Needs desktop person key.",
        ),
        (500, "internal explosion", "http_500", "internal explosion"),
    ] {
        *state.error_mode.lock().expect("lock error_mode") = Some((status, body.to_owned()));
        let err = client
            .list_threads()
            .await
            .expect_err("server error must fail");
        assert_eq!(
            err,
            MobileError::Http {
                status,
                code: expected_code.to_owned(),
                message: expected_msg.to_owned(),
            }
        );
    }
}
