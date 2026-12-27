//! A verified local account drives both the voice companion and the supervised Chief.
//! Only the provider and audio output are simulated. The approval protects a real temp file.
use super::*;
use crate::agents::driver::harness::custom_probe::ProbePolicy;
use crate::crew::channel_runner::tests::{setup_workspace_project_thread, test_bot, test_profile};
use orbyn_contracts::{ActionKind, BotEffort, CrewThreadMode, PermissionMode, RunState};
use orbyn_voice::live::ChiefHandoffReceipt;
use serde_json::{Value, json};
use tokio::sync::broadcast;

const CALL: &str = "voice-11111111111111111111111111111111";
const TASK: &str = "Update note.txt from old to new";

fn tool(id: &str, name: &str, args: Value) -> Value {
    json!({"role":"assistant","tool_calls":[{"index":0,"id":id,"type":"function",
        "function":{"name":name,"arguments":args.to_string()}}]})
}

fn stream(step: usize, delta: Value) -> String {
    let finish = if delta.get("tool_calls").is_some() {
        "tool_calls"
    } else {
        "stop"
    };
    let chunk = |delta: Value, reason: Value| {
        json!({
            "id":format!("step-{step}"),"object":"chat.completion.chunk",
            "choices":[{"index":0,"delta":delta,"finish_reason":reason}]
        })
    };
    format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        chunk(delta, Value::Null),
        chunk(json!({}), json!(finish))
    )
}

fn reply(step: usize, body: &Value) -> Value {
    let advertised = |name: &str| {
        body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|spec| spec["function"]["name"] == name)
    };
    assert_eq!(body["model"], if step == 0 { "model-a" } else { "model-b" });
    match step {
        0 => json!({"role":"assistant","content":"Hello."}),
        1 => {
            assert!(advertised("delegate_task"));
            assert_eq!(body["tools"].as_array().unwrap().len(), 1);
            assert!(body["messages"].to_string().contains(TASK));
            tool("delegate", "delegate_task", json!({}))
        }
        2 => {
            assert!(advertised("read_file"));
            assert!(body["messages"].to_string().contains(TASK));
            tool("read", "read_file", json!({"path":"note.txt"}))
        }
        3 => {
            assert!(advertised("edit_file"));
            let result = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .rev()
                .find(|m| m["role"] == "tool")
                .unwrap();
            let read: Value = serde_json::from_str(result["content"].as_str().unwrap()).unwrap();
            tool(
                "edit",
                "edit_file",
                json!({"path":"note.txt","expected_revision":read["revision"].as_str().unwrap(),"old_text":"old","new_text":"new"}),
            )
        }
        4 => json!({"role":"assistant","content":"Updated note.txt."}),
        _ => panic!("unexpected extra provider turn"),
    }
}

async fn serve(listener: TcpListener) {
    let mut probes = ["profile-default", "model-a", "model-b"].into_iter();
    let mut step = 0;
    while step < 5 {
        let (mut socket, body) = request(&listener).await;
        let (mime, response) = if body.is_null() {
            ("application/json", json!({"data":[]}).to_string())
        } else if body["stream"] == false {
            assert_eq!(
                body["model"].as_str(),
                Some(probes.next().expect("unexpected tool probe"))
            );
            let ping = tool("probe", "ping", json!({}));
            assert_eq!(body["tools"][0]["function"]["name"], "ping");
            (
                "application/json",
                json!({"id":"probe","choices":[{"index":0,"message":ping}]}).to_string(),
            )
        } else {
            assert_eq!(probes.len(), 0);
            eprintln!("managed voice provider step {step}");
            let sse = stream(step, reply(step, &body));
            step += 1;
            ("text/event-stream", sse)
        };
        let wire = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        );
        socket.write_all(wire.as_bytes()).await.unwrap();
    }
}

fn run_status(core: &Core, tid: &str) -> String {
    let active = core.store.thread(tid).unwrap().active_run.map(|r| r.state);
    let runs = core.store.run_count(tid).unwrap();
    let queued = core.store.list_queue(tid).unwrap().len();
    let pending = core.store.pending_for_thread(tid).unwrap().len();
    format!("active={active:?}, runs={runs}, queued={queued}, pending={pending}")
}

async fn receipt(
    core: &Core,
    tid: &str,
    events: &mut broadcast::Receiver<LiveTalkerEvent>,
    state: &str,
) -> ChiefHandoffReceipt {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let event = tokio::time::timeout_at(deadline, events.recv())
            .await
            .unwrap_or_else(|_| panic!("waiting for {state}: {}", run_status(core, tid)))
            .unwrap();
        match event {
            LiveTalkerEvent::ChiefHandoff(r) => {
                eprintln!("Chief handoff state {}", r.state);
                if r.state == state {
                    return r;
                }
                if matches!(
                    r.state.as_str(),
                    "failed" | "unavailable" | "cancelled" | "interrupted" | "completed"
                ) {
                    let error = r
                        .run_id
                        .as_deref()
                        .and_then(|id| core.store.run(id).ok())
                        .and_then(|r| r.error)
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let reason = "approval permission provider model workspace engine tool session credential timeout"
                        .split_whitespace()
                        .find(|term| error.contains(*term));
                    panic!(
                        "unexpected Chief state {}, category={reason:?}: {}",
                        r.state,
                        run_status(core, tid)
                    );
                }
            }
            LiveTalkerEvent::AssistantText {
                is_final: true,
                text,
            } if text.contains("couldn't confirm") || text.contains("What specific task") => {
                panic!("Chief declined handoff: {}", run_status(core, tid));
            }
            LiveTalkerEvent::Error { .. } => {
                panic!("voice error waiting for {state}: {}", run_status(core, tid))
            }
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn verified_chief_handoff_retries_and_reconnect_follow_one_supervised_edit() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint_url = format!("http://{}", listener.local_addr().unwrap());
    // Keep provider assertions in the test task, including during approval waits.
    timeout(Duration::from_secs(60), async {
        tokio::join!(serve(listener), journey(endpoint_url));
    })
    .await
    .expect("managed voice journey timed out");
}

async fn journey(endpoint_url: String) {
    let data = TempDir::new();
    let mut core = Core::open(test_core_config(&data)).unwrap();
    let tts = Arc::new(FakeTtsEngine::new());
    core.voice = Arc::new(VoiceService::new_with_tts(data.path(), tts.clone()));
    let core = Arc::new(core);
    core.runs.ensure_crew_bound(&core);
    let (project, chat) =
        setup_workspace_project_thread(&core, &data, "chief", "orbyn-harness").await;
    let note = std::path::Path::new(&chat.cwd).join("note.txt");
    std::fs::write(&note, "old\n").unwrap();
    core.store
        .save_project_crew_profile(
            &test_profile(&project.id, test_bot(BotEffort::Default)),
            "tester",
        )
        .unwrap();
    // A Team project default permits conversation. Keyed task admission also
    // requires the explicit destination recorded by the channel handler.
    core.store
        .set_crew_thread_mode(&chat.id, CrewThreadMode::Team)
        .unwrap();
    core.harness_connections
        .upsert_profile(UpsertProfileSpec {
            profile_id: "chat".into(),
            name: "chat".into(),
            protocol: ProviderProtocol::OpenAiChatCompletions,
            url_mode: EndpointUrlMode::BaseUrl,
            endpoint_url,
            auth_mode: AuthMode::NoneLocalTrusted,
            credential_ref: None,
            api_key: None,
            model_id: "profile-default".into(),
            model_settings: None,
            clear_context_limit: false,
            allowed_models: Some(vec![
                "profile-default".into(),
                "model-a".into(),
                "model-b".into(),
            ]),
            explicit_local_trust: true,
            extra_headers: Default::default(),
            max_context_tokens: None,
        })
        .unwrap();
    let probe = core
        .harness_connections
        .test_profile_connection_with_policy(
            "chat",
            ProbePolicy::metered_tools(),
            Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(probe.status, "tools_verified");
    core.set_voice_config(VoiceConfig {
        enabled: true,
        live_provider: LiveTalkerProvider::LocalHybrid,
        routing_mode: Some(VoiceRoutingMode::ChiefChat),
        ..Default::default()
    })
    .unwrap();
    let select = |model: &str| {
        core.store
            .update_thread(
                &chat.id,
                &UpdateThread {
                    model: Some(format!("chat:{model}")),
                    permission_mode: Some(PermissionMode::Supervised),
                    ..Default::default()
                },
                "person",
            )
            .unwrap();
        let selected = core.voice_chief_model(&chat.id).unwrap();
        assert_eq!(selected.model_id, model);
        selected
    };
    // Neither the primary model nor a verified sibling authorizes this model.
    for model in ["model-a", "model-b"] {
        assert!(!select(model).tools_available);
        let verified = core
            .harness_connections
            .test_model_connection(
                "chat",
                Some(model),
                ProbePolicy::metered_tools(),
                Default::default(),
            )
            .await
            .unwrap();
        assert_eq!(verified.model_id, model);
        assert_eq!(verified.status, "tools_verified");
    }
    let pick = |model: &str| {
        let selected = select(model);
        assert!(selected.tools_available);
    };
    // Captions may finish before FakeTtsEngine starts a sentence. Disable
    // speech for the entire journey instead of racing a manual completion.
    core.set_voice_tts_muted(true);
    pick("model-a");
    let mut events = core.subscribe_live_talker();
    core.start_live_talker_with_backend(
        LiveTalkerStartRequest {
            expected_routing_mode: Some(VoiceRoutingMode::ChiefChat),
            call_id: Some(CALL.into()),
            thread_id: Some(chat.id.clone()),
            external_audio: true,
            ..Default::default()
        },
        Box::new(LocalHybridBackend::new(tts.clone())),
    )
    .await
    .unwrap();
    let say = |id: &str, text: &str| {
        core.ingest_live_transcript(LiveTalkerTranscriptRequest {
            text: text.into(),
            is_final: true,
            session_id: Some(CALL.into()),
            request_id: Some(id.into()),
        })
    };
    say("greeting", "Hello there").await.unwrap();
    loop {
        match events.recv().await.unwrap() {
            LiveTalkerEvent::AssistantText { is_final: true, .. } => break,
            LiveTalkerEvent::Error { .. } => panic!("voice error during greeting"),
            _ => {}
        }
    }
    assert!(tts.spoken_texts().is_empty());
    assert_eq!(core.store.run_count(&chat.id).unwrap(), 0);
    pick("model-b");
    say("instruction", TASK).await.unwrap();
    say("instruction", TASK).await.unwrap();
    let waiting = receipt(&core, &chat.id, &mut events, "awaiting_approval").await;
    assert_eq!(waiting.prompt, TASK);
    assert_eq!(waiting.thread_id, chat.id);
    assert_eq!(waiting.session_id, CALL);
    let run = waiting.run_id.as_deref().unwrap();
    assert_eq!(
        core.store.active_run_mode(&chat.id).unwrap(),
        Some(CrewThreadMode::Team)
    );
    let pending = core.store.pending_for_thread(&chat.id).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].run_id, run);
    assert_eq!(pending[0].kind, ActionKind::FileChange);
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "old\n");
    drop(events);
    let (mut reconnected, snapshot) = core.subscribe_live_with_handoff();
    let Some(LiveTalkerEvent::ChiefHandoff(restored)) = snapshot else {
        panic!("missing approval on reconnect")
    };
    assert_eq!(restored, waiting);
    say("instruction", TASK).await.unwrap();
    core.gate
        .decide(&pending[0].id, true, false, "person")
        .unwrap();
    let done = receipt(&core, &chat.id, &mut reconnected, "completed").await;
    assert_eq!(done.run_id, waiting.run_id);
    assert_eq!(done.queued_message_id, waiting.queued_message_id);
    assert_eq!(done.request_id, waiting.request_id);
    assert_eq!(core.store.run(run).unwrap().state, RunState::Completed);
    assert_eq!(std::fs::read_to_string(&note).unwrap(), "new\n");
    assert_eq!(core.store.run_count(&chat.id).unwrap(), 1);
    assert!(core.store.list_queue(&chat.id).unwrap().is_empty());
    assert_eq!(core.store.approvals_for_thread(&chat.id).unwrap().len(), 1);
    core.stop_live_talker().await;
    assert!(tts.spoken_texts().is_empty());
}
