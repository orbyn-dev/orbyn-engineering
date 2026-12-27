//! Verify the outgoing model against a loopback server, including a picker
//! change without sending a typed message and an unavailable model.
use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{LiveTalkerProvider, UpdateThread, VoiceConfig, VoiceRoutingMode};
use orbyn_harness::{AuthMode, EndpointUrlMode, ProviderProtocol};
use orbyn_voice::live::{LiveTalkerEvent, LocalHybridBackend};
use orbyn_voice::tts::FakeTtsEngine;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::time::timeout;

use super::tests::{ready_project, thread};
use crate::Core;
use crate::agents::driver::harness::connections::{EffectiveScope, UpsertProfileSpec};
use crate::crew::channel_runner::tests::{TempDir, test_core_config};
use crate::plugins::voice::{LiveTalkerStartRequest, LiveTalkerTranscriptRequest, VoiceService};

mod managed;

async fn request(listener: &TcpListener) -> (tokio::net::TcpStream, serde_json::Value) {
    let (stream, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(stream);
    let mut size = 0;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            size = n.trim().parse::<usize>().unwrap();
        }
    }
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).await.unwrap();
    let body = if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (reader.into_inner(), body)
}

async fn receive_request(listener: &TcpListener, unsolicited: bool) -> serde_json::Value {
    let (mut stream, request) = request(listener).await;
    let delta = if unsolicited {
        serde_json::json!({"tool_calls":[{"index":0,"id":"bad","function":{"name":"delegate_task","arguments":r#"{"prompt":"unexpected task"}"#}}]})
    } else {
        serde_json::json!({"content":"Hello."})
    };
    let chunk = serde_json::json!({"choices":[{"index":0,"delta":delta}]});
    let finish = if unsolicited { "tool_calls" } else { "stop" };
    let done = serde_json::json!({"choices":[{"index":0,"delta":{},"finish_reason":finish}]});
    let body = format!("data: {chunk}\n\ndata: {done}\n\ndata: [DONE]\n\n");
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await.unwrap();
    request
}

#[tokio::test]
async fn chief_chat_uses_only_the_selected_account_and_model_per_turn() {
    let (data, project) = (TempDir::new(), TempDir::new());
    let mut core = Core::open(test_core_config(&data)).unwrap();
    let tts = Arc::new(FakeTtsEngine::new());
    core.voice = Arc::new(VoiceService::new_with_tts(data.path(), tts.clone()));
    let core = Arc::new(core);
    let pid = ready_project(&core, &project);
    let chat = thread(&core, &pid, "orbyn-harness", None);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
    for (name, endpoint) in [("chat", &listener), ("other", &other)] {
        core.harness_connections
            .upsert_profile(UpsertProfileSpec {
                profile_id: name.into(),
                name: name.into(),
                protocol: ProviderProtocol::OpenAiChatCompletions,
                url_mode: EndpointUrlMode::BaseUrl,
                endpoint_url: format!("http://{}", endpoint.local_addr().unwrap()),
                auth_mode: AuthMode::NoneLocalTrusted,
                credential_ref: None,
                api_key: None,
                model_id: "model-b".into(),
                model_settings: None,
                clear_context_limit: false,
                allowed_models: Some(vec!["model-a".into(), "model-d".into(), "model-b".into()]),
                explicit_local_trust: true,
                extra_headers: Default::default(),
                max_context_tokens: None,
            })
            .unwrap();
    }
    core.harness_connections
        .set_scope_selection(
            EffectiveScope::Project { project_id: pid },
            Some("other".into()),
            None,
        )
        .unwrap();
    core.set_voice_config(VoiceConfig {
        enabled: true,
        live_provider: LiveTalkerProvider::LocalHybrid,
        routing_mode: Some(VoiceRoutingMode::ChiefChat),
        fast_talker_model: Some("model-c".into()),
        ..Default::default()
    })
    .unwrap();
    let call_id = "voice-0123456789abcdef0123456789abcdef";
    let start = || {
        core.start_live_talker_with_backend(
            LiveTalkerStartRequest {
                expected_routing_mode: Some(VoiceRoutingMode::ChiefChat),
                call_id: Some(call_id.into()),
                thread_id: Some(chat.id.clone()),
                external_audio: true,
                ..Default::default()
            },
            Box::new(LocalHybridBackend::new(tts.clone())),
        )
    };
    let pick = |model: &str| {
        core.store
            .update_thread(
                &chat.id,
                &UpdateThread {
                    model: Some(model.into()),
                    ..Default::default()
                },
                "person",
            )
            .unwrap();
    };
    let say = |text: &str| {
        core.ingest_live_transcript(LiveTalkerTranscriptRequest {
            text: text.into(),
            is_final: true,
            session_id: core.live_talker_status().unwrap().session_id,
            request_id: Some(crate::util::new_id()),
        })
    };
    for (expected_routing_mode, id) in [
        (None, None),
        (None, Some(call_id)),
        (Some(VoiceRoutingMode::ChiefChat), None),
        (Some(VoiceRoutingMode::ChiefChat), Some("short")),
    ] {
        let request = LiveTalkerStartRequest {
            thread_id: Some(chat.id.clone()),
            expected_routing_mode,
            call_id: id.map(str::to_owned),
            external_audio: true,
            ..Default::default()
        };
        assert!(core.start_live_talker(request).await.is_err());
        assert!(!core.live_talker_status().unwrap().active);
    }
    let mut events = core.subscribe_live_talker();
    let started = start().await.unwrap();
    assert!(started.tools.is_empty());
    assert_eq!(started.session_id.as_deref(), Some(call_id));
    for (account, model, server, prompt) in [
        ("other", "model-b", &other, "Use the inherited selection"),
        ("chat", "model-a", &listener, "First private message"),
        ("chat", "model-d", &listener, "Second message"),
        ("other", "model-d", &other, "New account"),
    ] {
        if model != "model-b" {
            pick(&format!("{account}:{model}"));
        }
        let selection = core.voice_chief_model(&chat.id).unwrap();
        assert_eq!(
            serde_json::to_value(&selection).unwrap(),
            serde_json::json!({
                "thread_id": chat.id, "profile_id": account, "model_id": model,
                "tools_available": false,
            })
        );
        say(prompt).await.unwrap();
        let body = timeout(Duration::from_secs(5), receive_request(server, false))
            .await
            .unwrap();
        assert_eq!(body["model"], model);
        assert_eq!(
            body.to_string().contains("First private message"),
            account == "chat"
        );
        assert!(
            body.get("tools")
                .is_none_or(|v| v.as_array().unwrap().is_empty())
        );
        timeout(Duration::from_secs(5), async {
            loop {
                match events.recv().await.unwrap() {
                    LiveTalkerEvent::AssistantText { is_final: true, .. } => break,
                    LiveTalkerEvent::Error { message } => panic!("{message}"),
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
        tts.finish_speaking();
    }
    for unsolicited in [true, false] {
        if !unsolicited {
            pick("missing:model-a");
            assert!(core.voice_chief_model(&chat.id).is_none());
        }
        say("Hello there").await.unwrap();
        if unsolicited {
            timeout(Duration::from_secs(5), receive_request(&other, true))
                .await
                .unwrap();
        }
        timeout(Duration::from_secs(5), async {
            loop {
                if let LiveTalkerEvent::Error { message } = events.recv().await.unwrap() {
                    assert!(message.contains("Chief chat model unavailable"));
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert!(core.store.thread(&chat.id).unwrap().active_run.is_none());
        assert_eq!(core.store.run_count(&chat.id).unwrap(), 0);
    }
    core.stop_live_talker().await;
    assert!(start().await.is_err());
}
