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
    tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap()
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
    let schema = json!({ "type": "object", "required": ["slug"], "properties": { "slug": { "type": "string", "title": "Slug", "description": "Project slug" }, "env": { "type": "string", "title": "Env", "enum": ["prod", "staging"] } } });
    h.frame_tx
        .send(Some(form("req-1", "Enter project details", schema)))
        .unwrap();
    let EngineEvent::Question(ask) = next_ask(&mut h.event_rx).await else {
        unreachable!()
    };
    let field = |id: &str| ask.questions.iter().find(|q| q.id == id).unwrap();
    assert_eq!(
        (
            field("slug").header.as_str(),
            field("slug").question.as_str()
        ),
        ("Slug", "Project slug")
    );
    assert_eq!(
        (field("env").header.as_str(), field("env").question.as_str()),
        ("Env", "Enter project details")
    );
    assert_eq!(
        field("env")
            .options
            .iter()
            .map(|o| (o.label.as_str(), o.description.as_str()))
            .collect::<Vec<_>>(),
        [("prod", "prod"), ("staging", "staging")]
    );
    let mut answers = Answers::new();
    answers.insert("Project slug".into(), vec!["orbyn".into()]);
    answers.insert("Enter project details".into(), vec!["prod".into()]);
    ask.reply.send(Some(answers)).unwrap();
    let sent = read_json_line(&mut h.reader).await;
    assert!(sent["response"]["response"]["content"] == json!({ "slug": "orbyn", "env": "prod" }));
    h.frame_tx
        .send(Some(form(
            "req-2",
            "Enter token",
            json!({ "type": "object", "properties": { "token": { "type": "string" } } }),
        )))
        .unwrap();
    let EngineEvent::Question(ask) = next_ask(&mut h.event_rx).await else {
        unreachable!()
    };
    ask.reply.send(None).unwrap();
    let declined = read_json_line(&mut h.reader).await;
    assert!(
        declined["response"]
            == json!({ "subtype": "success", "request_id": "req-2", "response": { "action": "decline" } })
    );
    h.frame_tx.send(Some(done())).unwrap();
    assert_eq!(h.handle.await.unwrap().0, End::Finished);
}

#[tokio::test]
async fn mcp_elicitation_urls_ask_permission_and_settle_pending_on_abort() {
    let mut h = spawn_harness(false);
    h.frame_tx.send(Some(url("req-3"))).unwrap();
    let EngineEvent::Permission(ask) = next_ask(&mut h.event_rx).await else {
        unreachable!()
    };
    assert!(
        ask.detail
            == json!({ "tool": "mcp_elicitation", "input": { "serverName": "linear", "message": "Open browser to authorize", "mode": "url", "url": "https://linear.app/oauth", "displayName": "Linear", "title": "Authorize Linear" } })
    );
    ask.reply.send(Verdict::Allow).unwrap();
    assert!(
        read_json_line(&mut h.reader).await["response"]["response"]
            == json!({ "action": "accept" })
    );
    h.frame_tx.send(Some(url("req-4"))).unwrap();
    let EngineEvent::Permission(ask) = next_ask(&mut h.event_rx).await else {
        unreachable!()
    };
    ask.reply.send(Verdict::Deny("no".into())).unwrap();
    assert!(
        read_json_line(&mut h.reader).await["response"]["response"]
            == json!({ "action": "decline" })
    );
    h.frame_tx.send(Some(url("req-abort"))).unwrap();
    let _ask = next_ask(&mut h.event_rx).await;
    h.cancel.cancel();
    assert!(
        read_json_line(&mut h.reader).await["response"]["response"]
            == json!({ "action": "cancel" })
    );
    assert_eq!(
        read_json_line(&mut h.reader).await["request"]["subtype"],
        "interrupt"
    );
    h.frame_tx.send(Some(done())).unwrap();
    assert_eq!(h.handle.await.unwrap().0, End::Cancelled);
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
    tokio::time::advance(Duration::from_secs(2)).await;
    tokio::task::yield_now().await;
    assert!(
        h.reader.buffer().is_empty(),
        "no backgrounding before three seconds"
    );
    tokio::time::advance(Duration::from_secs(1)).await;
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
