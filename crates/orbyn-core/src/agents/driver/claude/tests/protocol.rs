use std::collections::HashSet;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use futures_util::stream::Stream;
use tokio::io::AsyncBufReadExt;
use tokio::sync::mpsc;
use tokio_util::codec::LinesCodecError;
use tokio_util::sync::CancellationToken;

use super::super::INTERRUPT_GRACE;
use super::super::events::StreamMapper;
use super::super::protocol::{End, read_frames};
use super::*;
use crate::agents::driver::RunControl;
use crate::agents::driver::SteerMessage;
use crate::agents::driver::{PermissionRequest, QuestionAsk};
use crate::conversation::questions::Answers;
use crate::governance::approvals::Verdict;

struct Harness {
    frame_tx: mpsc::UnboundedSender<Option<Value>>,
    control_tx: mpsc::UnboundedSender<RunControl>,
    steer_tx: mpsc::UnboundedSender<SteerMessage>,
    event_rx: mpsc::Receiver<EngineEvent>,
    reader: tokio::io::BufReader<tokio::io::DuplexStream>,
    live_tasks: Arc<Mutex<HashSet<String>>>,
    cancel: CancellationToken,
    handle: tokio::task::JoinHandle<(End, Duration)>,
}

fn spawn_harness(drop_reader: bool) -> Harness {
    let (frame_tx, frame_rx) = mpsc::unbounded_channel::<Option<Value>>();
    let (events, event_rx) = mpsc::channel(64);
    let (steer_tx, mut steering) = mpsc::unbounded_channel();
    let (control_tx, mut controls) = mpsc::unbounded_channel();
    let live_tasks = Arc::new(Mutex::new(HashSet::new()));
    let cancel = CancellationToken::new();
    let (mut stdin_writer, stdin_reader) = tokio::io::duplex(4096);
    let (_, dummy_rx) = tokio::io::duplex(16);
    let reader = tokio::io::BufReader::new(if drop_reader {
        drop(stdin_reader);
        dummy_rx
    } else {
        stdin_reader
    });
    let mut mapper = StreamMapper::default();
    let began = tokio::time::Instant::now();
    let (task_live, task_cancel) = (live_tasks.clone(), cancel.clone());
    let stream: Pin<Box<dyn Stream<Item = Result<String, LinesCodecError>> + Send>> = Box::pin(
        futures_util::stream::unfold(frame_rx, |mut rx| async move {
            let frame = rx.recv().await??;
            Some((Ok(frame.to_string()), rx))
        }),
    );
    let handle = tokio::spawn(async move {
        let end = read_frames(
            stream,
            &mut stdin_writer,
            &mut mapper,
            &events,
            &mut steering,
            &mut controls,
            &task_live,
            &task_cancel,
        )
        .await;
        (end, began.elapsed())
    });
    Harness {
        frame_tx,
        control_tx,
        steer_tx,
        event_rx,
        reader,
        live_tasks,
        cancel,
        handle,
    }
}

async fn read_json_line(reader: &mut tokio::io::BufReader<tokio::io::DuplexStream>) -> Value {
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    serde_json::from_str(&line).unwrap()
}

#[tokio::test(start_paused = true)]
async fn cancel_sends_interrupt_flushes_result_and_times_out_when_hung() {
    let mut h = spawn_harness(false);
    h.frame_tx.send(Some(said("partial"))).unwrap();
    h.cancel.cancel();
    let sent = read_json_line(&mut h.reader).await;
    assert_eq!(
        (sent["type"].as_str(), sent["request"]["subtype"].as_str()),
        (Some("control_request"), Some("interrupt"))
    );
    h.frame_tx.send(Some(json!({ "type": "result", "subtype": "success", "is_error": false, "usage": { "input_tokens": 12, "output_tokens": 5 } }))).unwrap();
    let (end, elapsed) = h.handle.await.unwrap();
    assert_eq!(end, End::Cancelled);
    assert!(elapsed < INTERRUPT_GRACE, "{elapsed:?}");
    assert!(
        std::iter::from_fn(|| h.event_rx.try_recv().ok())
            .any(|ev| matches!(ev, EngineEvent::Usage(u) if u.total_tokens == Some(17)))
    );

    let mut hung = spawn_harness(false);
    hung.cancel.cancel();
    assert_eq!(
        read_json_line(&mut hung.reader).await["request"]["subtype"],
        "interrupt"
    );
    let (end, elapsed) = hung.handle.await.unwrap();
    assert_eq!(end, End::Cancelled);
    assert!(elapsed >= INTERRUPT_GRACE && elapsed < INTERRUPT_GRACE + Duration::from_secs(1));

    let broken = spawn_harness(true);
    broken.cancel.cancel();
    let (end, elapsed) = broken.handle.await.unwrap();
    assert_eq!(end, End::Cancelled);
    assert!(elapsed < INTERRUPT_GRACE);
}

#[tokio::test]
async fn stop_task_control_writes_stop_task_without_workflow_stop_failed() {
    let mut h = spawn_harness(false);
    h.frame_tx
        .send(Some(started("bg-1", "local_bash")))
        .unwrap();
    crate::testing::poll_until(Duration::from_secs(2), || {
        h.live_tasks.lock().unwrap().contains("bg-1").then_some(())
    })
    .await
    .unwrap();
    h.control_tx
        .send(RunControl::StopTask {
            task_id: "missing".into(),
        })
        .unwrap();
    h.control_tx
        .send(RunControl::StopTask {
            task_id: "bg-1".into(),
        })
        .unwrap();
    let sent = read_json_line(&mut h.reader).await;
    assert_eq!(
        (
            sent["request"]["subtype"].as_str(),
            sent["request"]["task_id"].as_str()
        ),
        (Some("stop_task"), Some("bg-1"))
    );
    let req_id = sent["request_id"].as_str().unwrap().to_owned();
    h.frame_tx.send(Some(json!({ "type": "control_response", "response": { "subtype": "error", "request_id": req_id, "error": "gone" } }))).unwrap();
    h.frame_tx.send(Some(json!({ "type": "system", "subtype": "task_notification", "task_id": "bg-1", "status": "stopped" }))).unwrap();
    h.frame_tx.send(Some(done())).unwrap();
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
    assert!(!std::iter::from_fn(|| h.event_rx.try_recv().ok()).any(|ev| matches!(ev, EngineEvent::Agui(AgUiEvent::Custom { ref name, .. }) if name == "workflow.stop_failed")));
}

async fn next_ask(rx: &mut mpsc::Receiver<EngineEvent>) -> EngineEvent {
    rx.recv().await.unwrap()
}

async fn question(rx: &mut mpsc::Receiver<EngineEvent>) -> QuestionAsk {
    match next_ask(rx).await {
        EngineEvent::Question(ask) => ask,
        _ => unreachable!(),
    }
}

async fn permission(rx: &mut mpsc::Receiver<EngineEvent>) -> PermissionRequest {
    match next_ask(rx).await {
        EngineEvent::Permission(ask) => ask,
        _ => unreachable!(),
    }
}

async fn assert_action(reader: &mut tokio::io::BufReader<tokio::io::DuplexStream>, action: &str) {
    let got = read_json_line(reader).await["response"]["response"]["action"].clone();
    assert_eq!(got, action);
}

fn send(h: &mut Harness, frame: Value) {
    h.frame_tx.send(Some(frame)).unwrap();
}

fn form(id: &str, message: &str, schema: Value) -> Value {
    json!({ "type": "control_request", "request_id": id, "request": { "subtype": "elicitation", "mcp_server_name": "docs", "message": message, "mode": "form", "requested_schema": schema } })
}

fn url(id: &str) -> Value {
    json!({ "type": "control_request", "request_id": id, "request": { "subtype": "elicitation", "mcp_server_name": "linear", "message": "Open browser to authorize", "mode": "url", "url": "https://linear.app/oauth", "display_name": "Linear", "title": "Authorize Linear" } })
}

#[tokio::test]
async fn mcp_elicitation_forms_ask_and_return_typed_content_or_decline() {
    let mut h = spawn_harness(false);
    let schema = json!({ "type": "object", "required": ["slug"], "properties": { "slug": { "type": "string", "title": "Slug", "description": "Project slug" }, "env": { "type": "string", "title": "Env", "enum": ["prod", "staging"] }, "token": { "type": "string", "format": "password" }, "key": { "type": "string", "writeOnly": true } } });
    send(&mut h, form("req-1", "Enter project details", schema));
    let ask = question(&mut h.event_rx).await;
    let field = |id: &str| ask.questions.iter().find(|q| q.id == id).unwrap();
    assert_eq!(field("slug").header, "Slug");
    assert_eq!(field("slug").question, "Project slug");
    assert_eq!(field("env").header, "Env");
    assert_eq!(field("env").question, "Enter project details");
    assert_eq!(field("env").options[0].label, "prod");
    assert_eq!(field("env").options[1].description, "staging");
    assert!(field("token").secret && field("key").secret);
    let mut answers = Answers::new();
    answers.insert("slug".into(), vec!["orbyn".into()]);
    answers.insert("env".into(), vec!["prod".into()]);
    ask.reply.send(Some(answers)).unwrap();
    let sent = read_json_line(&mut h.reader).await;
    assert_eq!(sent["response"]["response"]["content"]["slug"], "orbyn");
    assert_eq!(sent["response"]["response"]["content"]["env"], "prod");
    let token = json!({ "type": "object", "properties": { "token": { "type": "string" } } });
    send(&mut h, form("req-2", "Enter token", token));
    let ask = question(&mut h.event_rx).await;
    ask.reply.send(None).unwrap();
    assert_action(&mut h.reader, "decline").await;
    let pick = json!({ "type": "object", "required": ["env"], "properties": { "env": { "type": "string", "enum": ["prod"] } } });
    send(&mut h, form("req-bad", "Pick one", pick));
    let ask = question(&mut h.event_rx).await;
    let bad = Answers::from([("env".into(), vec!["bad".into()])]);
    ask.reply.send(Some(bad)).unwrap();
    assert_action(&mut h.reader, "decline").await;
    send(&mut h, done());
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
}

#[tokio::test]
async fn mcp_elicitation_urls_ask_permission_and_settle_pending_on_abort() {
    let mut h = spawn_harness(false);
    send(&mut h, url("req-3"));
    let ask = permission(&mut h.event_rx).await;
    assert_eq!(ask.detail["input"]["url"], "https://linear.app/oauth");
    ask.reply.send(Verdict::Allow).unwrap();
    assert_action(&mut h.reader, "accept").await;
    send(&mut h, url("req-4"));
    let ask = permission(&mut h.event_rx).await;
    ask.reply.send(Verdict::Deny("no".into())).unwrap();
    assert_action(&mut h.reader, "decline").await;
    let shape = json!({ "type": "object", "properties": { "payload": { "type": "object" } } });
    send(&mut h, form("req-fallback", "Fill this", shape));
    let ask = permission(&mut h.event_rx).await;
    ask.reply.send(Verdict::Deny("no".into())).unwrap();
    assert_action(&mut h.reader, "decline").await;
    send(&mut h, url("req-abort"));
    let _ask = permission(&mut h.event_rx).await;
    h.cancel.cancel();
    assert_action(&mut h.reader, "cancel").await;
    let interrupt = read_json_line(&mut h.reader).await;
    assert_eq!(interrupt["request"]["subtype"], "interrupt");
    send(&mut h, done());
    assert_eq!(h.handle.await.unwrap().0, End::Cancelled);
}

#[tokio::test]
async fn mcp_elicitation_withdrawal_closes_its_question_without_answering() {
    let mut h = spawn_harness(false);
    send(&mut h, url("req-w"));
    let ask = permission(&mut h.event_rx).await;
    assert!(!ask.cancel.as_ref().unwrap().is_cancelled());
    let cancel = json!({ "type": "control_cancel_request", "request_id": "req-w" });
    send(&mut h, cancel);
    send(&mut h, done());
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
    assert!(ask.cancel.as_ref().unwrap().is_cancelled());
    assert!(ask.reply.is_closed(), "the approval is no longer pending");
    assert_eq!(h.reader.read_line(&mut String::new()).await.unwrap(), 0);

    let mut h = spawn_harness(false);
    let schema = json!({ "type": "object", "properties": { "note": { "type": "string" } } });
    send(&mut h, form("req-wq", "Fill this", schema));
    let ask = question(&mut h.event_rx).await;
    let cancel = json!({ "type": "control_cancel_request", "request_id": "req-wq" });
    send(&mut h, cancel);
    send(&mut h, done());
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
    assert!(ask.cancel.as_ref().unwrap().is_cancelled());
    assert!(ask.reply.is_closed(), "the question is no longer pending");
    assert_eq!(h.reader.read_line(&mut String::new()).await.unwrap(), 0);
}

#[tokio::test]
async fn mcp_elicitation_enums_one_of_and_arrays_keep_raw_values() {
    let mut h = spawn_harness(false);
    let schema = json!({
        "type": "object",
        "required": ["env", "region", "tags"],
        "properties": {
            "env": { "type": "string", "title": "Env", "enum": ["prod", " prod ", "staging"] },
            "region": { "type": "string", "title": "Region", "oneOf": [
                { "const": "us", "title": "US", "description": "United States" },
                { "const": "eu", "title": "Europe" },
                { "const": "apac" }
            ]},
            "tags": { "type": "array", "title": "Tags", "minItems": 1, "maxItems": 2,
                "items": { "anyOf": [
                    { "const": "r", "title": "Read" },
                    { "const": "w", "title": "Write" }
                ]}}
        }
    });
    send(&mut h, form("req-rich", "Pick details", schema));
    let ask = question(&mut h.event_rx).await;
    let field = |id: &str| ask.questions.iter().find(|q| q.id == id).unwrap();
    let labels = |id: &str| {
        field(id)
            .options
            .iter()
            .map(|o| o.label.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels("env"), ["\"prod\"", "\" prod \"", "staging"]);
    assert_eq!(labels("region"), ["US", "Europe", "apac"]);
    assert_eq!(field("region").options[0].description, "United States");
    assert_eq!(labels("tags"), ["Read", "Write"]);
    assert!(field("tags").multi_select && !field("tags").allow_other);
    let answers = Answers::from([
        ("env".into(), vec!["\"prod\"".into()]),
        ("region".into(), vec!["US".into()]),
        ("tags".into(), vec!["Read".into(), "Write".into()]),
    ]);
    ask.reply.send(Some(answers)).unwrap();
    let sent = read_json_line(&mut h.reader).await;
    assert_eq!(sent["response"]["response"]["action"], "accept");
    assert_eq!(
        sent["response"]["response"]["content"],
        json!({ "env": "prod", "region": "us", "tags": ["r", "w"] })
    );
    send(&mut h, done());
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
}

#[tokio::test]
async fn mcp_elicitation_arrays_dedup_unknowns_and_enforce_bounds() {
    let mut h = spawn_harness(false);
    let schema = json!({
        "type": "object",
        "required": ["tags"],
        "properties": {
            "tags": { "type": "array", "title": "Tags", "minItems": 1, "maxItems": 2,
                "items": { "type": "string", "enum": ["read", "read ", "write"] } }
        }
    });
    send(&mut h, form("req-a", "Pick", schema.clone()));
    let ask = question(&mut h.event_rx).await;
    let labels: Vec<_> = ask.questions[0]
        .options
        .iter()
        .map(|o| o.label.clone())
        .collect();
    assert_eq!(labels, ["\"read\"", "\"read \"", "write"]);
    let accepted = Answers::from([(
        "tags".into(),
        vec!["\"read \"".into(), "\"read \"".into(), "unknown".into()],
    )]);
    ask.reply.send(Some(accepted)).unwrap();
    let sent = read_json_line(&mut h.reader).await;
    assert_eq!(
        sent["response"]["response"]["content"],
        json!({ "tags": ["read "] })
    );
    for (id, answer) in [
        ("req-b", vec!["unknown"]),
        ("req-c", vec![]),
        ("req-d", vec!["\"read\"", "\"read \"", "write"]),
    ] {
        send(&mut h, form(id, "Pick", schema.clone()));
        let ask = question(&mut h.event_rx).await;
        let answer: Vec<String> = answer.into_iter().map(str::to_owned).collect();
        ask.reply
            .send(Some(Answers::from([("tags".into(), answer)])))
            .unwrap();
        assert_action(&mut h.reader, "decline").await;
    }
    send(&mut h, done());
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
}

#[tokio::test]
async fn mcp_elicitation_duplicate_one_of_titles_map_to_distinct_raw_values() {
    let mut h = spawn_harness(false);
    let schema = json!({
        "type": "object",
        "required": ["target", "tags"],
        "properties": {
            "target": { "type": "string", "title": "Target", "oneOf": [
                { "const": "a", "title": "Same", "description": "Alpha" },
                { "const": "b", "title": "Same" },
                { "const": "c", "title": "Unique" }
            ]},
            "trimmed": { "type": "string", "title": "Trimmed", "oneOf": [
                { "const": "x" },
                { "const": " x " }
            ]},
            "clash": { "type": "string", "title": "Clash", "oneOf": [
                { "const": "a", "title": "Same" },
                { "const": "b", "title": "Same" },
                { "const": "c", "title": "\"a\"" }
            ]},
            "tags": { "type": "array", "title": "Tags", "minItems": 1, "maxItems": 2,
                "items": { "anyOf": [
                    { "const": "r", "title": "Same" },
                    { "const": "w", "title": "Same" },
                    { "const": "c", "title": "Unique" }
                ]}}
        }
    });
    send(&mut h, form("req-dup-a", "Pick details", schema.clone()));
    let ask = question(&mut h.event_rx).await;
    let field = |id: &str| ask.questions.iter().find(|q| q.id == id).unwrap();
    let labels = |id: &str| {
        field(id)
            .options
            .iter()
            .map(|o| o.label.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(labels("target"), ["\"a\"", "\"b\"", "Unique"]);
    assert_eq!(field("target").options[0].description, "Alpha");
    assert_eq!(field("target").options[1].description, "\"b\"");
    assert_eq!(labels("trimmed"), ["\"x\"", "\" x \""]);
    assert_eq!(labels("clash"), ["\"a\"", "\"b\"", "\"c\""]);
    assert_eq!(labels("tags"), ["\"r\"", "\"w\"", "Unique"]);
    let answers = Answers::from([
        ("target".into(), vec!["\"b\"".into()]),
        ("trimmed".into(), vec!["\" x \"".into()]),
        ("tags".into(), vec!["\"r\"".into(), "\"w\"".into()]),
    ]);
    ask.reply.send(Some(answers)).unwrap();
    let sent = read_json_line(&mut h.reader).await;
    assert_eq!(
        sent["response"]["response"]["content"],
        json!({ "target": "b", "trimmed": " x ", "tags": ["r", "w"] })
    );

    send(&mut h, form("req-dup-b", "Pick details", schema));
    let ask = question(&mut h.event_rx).await;
    let answers = Answers::from([
        ("target".into(), vec!["\"a\"".into()]),
        ("tags".into(), vec!["\"w\"".into()]),
    ]);
    ask.reply.send(Some(answers)).unwrap();
    let sent = read_json_line(&mut h.reader).await;
    assert_eq!(
        sent["response"]["response"]["content"],
        json!({ "target": "a", "tags": ["w"] })
    );
    send(&mut h, done());
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
}

#[tokio::test]
async fn mcp_elicitation_other_companions_fold_but_keep_secrets() {
    let mut h = spawn_harness(false);
    let schema = json!({
        "type": "object",
        "required": ["topping"],
        "properties": {
            "flavor": { "type": "string", "title": "Flavor", "enum": ["vanilla", "chocolate"] },
            "flavor__other": { "type": "string", "title": "Other" },
            "dressing": { "type": "string", "title": "Dressing", "enum": ["oil", "vinegar"] },
            "dressing__other": { "type": "string", "title": "Other secret", "format": "password" },
            "topping": { "type": "string", "title": "Topping", "enum": ["sprinkles", "nuts"] },
            "topping__other": { "type": "string", "title": "Other" }
        }
    });
    send(&mut h, form("req-other", "Pick", schema));
    let ask = question(&mut h.event_rx).await;
    let field = |id: &str| ask.questions.iter().find(|q| q.id == id).unwrap();
    let ids: Vec<_> = ask.questions.iter().map(|q| q.id.as_str()).collect();
    assert!(!ids.contains(&"flavor__other"));
    assert!(ids.contains(&"dressing") && ids.contains(&"dressing__other"));
    assert!(ids.contains(&"topping") && ids.contains(&"topping__other"));
    assert!(field("flavor").allow_other && !field("dressing").allow_other);
    assert!(field("dressing__other").secret && !field("flavor").secret);
    assert!(!field("topping").allow_other);
    let answers = Answers::from([
        ("flavor".into(), vec!["pistachio".into()]),
        ("dressing".into(), vec!["oil".into()]),
        ("topping".into(), vec!["sprinkles".into()]),
    ]);
    ask.reply.send(Some(answers)).unwrap();
    let sent = read_json_line(&mut h.reader).await;
    assert_eq!(
        sent["response"]["response"]["content"],
        json!({ "flavor__other": "pistachio", "dressing": "oil", "topping": "sprinkles" })
    );
    send(&mut h, done());
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
}

#[tokio::test]
async fn mcp_elicitation_unsupported_schemas_fall_back_to_permission() {
    let mut h = spawn_harness(false);
    let schemas = [
        json!({ "type": "object", "properties": { "bad": { "type": "array", "minItems": 2, "maxItems": 1, "items": { "type": "string", "enum": ["a"] } } } }),
        json!({ "type": "object", "properties": { "bad": { "type": "array", "maxItems": 0, "items": { "type": "string", "enum": ["a"] } } } }),
        json!({ "type": "object", "properties": { "bad": { "type": "array", "items": { "type": "number" } } } }),
        json!({ "type": "object", "properties": { "bad": { "type": "string", "oneOf": [{ "const": 1, "title": "One" }] } } }),
        json!({ "type": "object", "properties": { "bad": { "type": "string", "oneOf": [{ "const": "" }] } } }),
        json!({ "type": "object", "properties": { "bad": { "type": "string", "enum": [] } } }),
    ];
    for (index, schema) in schemas.into_iter().enumerate() {
        send(
            &mut h,
            form(&format!("req-bad-{index}"), "Fill this", schema),
        );
        let ask = permission(&mut h.event_rx).await;
        assert_eq!(ask.detail["tool"], "mcp_elicitation");
        ask.reply.send(Verdict::Deny("no".into())).unwrap();
        assert_action(&mut h.reader, "decline").await;
    }
    send(&mut h, done());
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
}

#[test]
fn prompt_echo_records_the_prompt_uuid_as_the_run_turn() {
    let mut mapper = StreamMapper::answering("u-1");
    let events = mapper.on_frame(
        &json!({ "type": "user", "uuid": "u-1", "message": { "role": "user", "content": "hi" } }),
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, EngineEvent::Turn(turn) if turn == "u-1")),
        "{events:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn steer_backgrounds_a_foreground_tool_after_three_seconds_and_retries() {
    let mut h = spawn_harness(false);
    h.frame_tx
        .send(Some(json!({
            "type": "assistant",
            "message": {
                "role": "assistant",
                "content": [
                    { "type": "tool_use", "id": "tu-fg", "name": "Bash", "input": { "command": "sleep 10" } },
                    { "type": "tool_use", "id": "tu-bg", "name": "Bash", "input": { "command": "sleep 10", "run_in_background": true } },
                    { "type": "tool_use", "id": "tu-read", "name": "Read", "input": { "file_path": "/tmp/a" } },
                ],
            },
        })))
        .unwrap();
    h.steer_tx
        .send(SteerMessage {
            message_id: "m-1".into(),
            prompt: "also check".into(),
        })
        .unwrap();
    let steer = read_json_line(&mut h.reader).await;
    assert_eq!(steer["type"], "user");
    let mut premature = String::new();
    assert!(
        tokio::time::timeout(
            Duration::from_millis(2999),
            h.reader.read_line(&mut premature),
        )
        .await
        .is_err(),
        "no backgrounding before three seconds, got: {premature:?}"
    );
    tokio::time::advance(Duration::from_millis(1)).await;
    let first = read_json_line(&mut h.reader).await;
    assert_eq!(first["request"]["subtype"], "background_tasks");
    assert_eq!(first["request"]["tool_use_id"], "tu-fg");
    let req_id = first["request_id"].as_str().unwrap().to_owned();
    h.frame_tx
        .send(Some(json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": req_id, "response": { "backgrounded": false } },
        })))
        .unwrap();
    tokio::time::advance(Duration::from_secs(1)).await;
    let retry = read_json_line(&mut h.reader).await;
    assert_eq!(retry["request"]["subtype"], "background_tasks");
    assert_eq!(retry["request"]["tool_use_id"], "tu-fg");
    let req_id = retry["request_id"].as_str().unwrap().to_owned();
    h.frame_tx
        .send(Some(json!({
            "type": "control_response",
            "response": { "subtype": "success", "request_id": req_id, "response": { "backgrounded": true } },
        })))
        .unwrap();
    h.frame_tx.send(Some(done())).unwrap();
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
}
