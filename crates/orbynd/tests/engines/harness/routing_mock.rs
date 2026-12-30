//! Controlled in-process loopback HTTP/SSE mock server and protocol frame
//! builders for multi-provider harness routing integration tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{Barrier, Notify};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub(super) struct RecordedReq {
    pub method: String,
    pub path: String,
    pub body: Value,
}

pub(super) enum MockReply {
    Json(u16, Value),
    RateLimit(String),
    Sse(Vec<Vec<u8>>),
    HoldSse {
        first: Vec<u8>,
        rest: Vec<Vec<u8>>,
        release: Arc<Notify>,
    },
    BarrierSse {
        barrier: Arc<Barrier>,
        frames: Vec<Vec<u8>>,
    },
}

pub(super) struct LoopbackProviderServer {
    addr: std::net::SocketAddr,
    requests: Arc<Mutex<Vec<RecordedReq>>>,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl LoopbackProviderServer {
    pub(super) async fn start<F>(handler: F) -> Self
    where
        F: Fn(usize, &RecordedReq) -> MockReply + Send + Sync + 'static,
    {
        Self::start_observing_auth(handler, |_| {}).await
    }

    // Inspect authorization at the socket boundary without retaining it in RecordedReq.
    pub(super) async fn start_observing_auth<F, A>(handler: F, observe: A) -> Self
    where
        F: Fn(usize, &RecordedReq) -> MockReply + Send + Sync + 'static,
        A: Fn(&str) + Send + Sync + 'static,
    {
        let observe = Arc::new(observe);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reqs_c = Arc::clone(&requests);
        let handler = Arc::new(handler);
        let counter = Arc::new(AtomicUsize::new(0));
        let stop = CancellationToken::new();
        let stop_c = stop.clone();

        let task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    biased;
                    _ = stop_c.cancelled() => break,
                    res = listener.accept() => res,
                };
                let Ok((mut stream, _)) = accepted else { break };
                let (rc, hc, cc) = (
                    Arc::clone(&reqs_c),
                    Arc::clone(&handler),
                    Arc::clone(&counter),
                );
                let observe = Arc::clone(&observe);
                tokio::spawn(async move {
                    let Some(req) = read_http_request(&mut stream, &*observe).await else {
                        return;
                    };
                    let idx = cc.fetch_add(1, Ordering::SeqCst);
                    if let Ok(mut guard) = rc.lock() {
                        guard.push(req.clone());
                    }
                    write_reply(&mut stream, hc(idx, &req)).await;
                });
            }
        });

        Self {
            addr,
            requests,
            stop,
            task,
        }
    }

    pub(super) fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.addr.port())
    }

    pub(super) fn request_count(&self) -> usize {
        self.requests.lock().expect("requests lock").len()
    }

    pub(super) fn post_requests(&self) -> Vec<RecordedReq> {
        self.requests
            .lock()
            .expect("requests lock")
            .iter()
            .filter(|r| r.method == "POST")
            .cloned()
            .collect()
    }
}

impl Drop for LoopbackProviderServer {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

pub(super) fn is_probe_req(req: &RecordedReq) -> bool {
    req.method == "GET" || req.body["stream"] == json!(false)
}

pub(super) fn probe_reply(req: &RecordedReq) -> MockReply {
    if req.method == "GET" {
        return MockReply::Json(200, json!({ "data": [] }));
    }
    if req.body.get("tools").is_some() {
        if req.path.ends_with("/responses") {
            return MockReply::Json(
                200,
                json!({
                    "id": "resp-probe",
                    "status": "completed",
                    "output": [{
                        "type": "function_call",
                        "id": "fc_probe",
                        "call_id": "call_probe",
                        "name": "ping",
                        "arguments": "{}"
                    }]
                }),
            );
        }
        if req.path.ends_with("/messages") {
            return MockReply::Json(
                200,
                json!({
                    "id": "msg-probe",
                    "type": "message",
                    "content": [{
                        "type": "tool_use",
                        "id": "toolu_probe",
                        "name": "ping",
                        "input": {}
                    }]
                }),
            );
        }
        return MockReply::Json(
            200,
            json!({
                "id": "cmpl-probe",
                "choices": [{
                    "index": 0,
                    "message": {
                        "role": "assistant",
                        "content": null,
                        "tool_calls": [{
                            "id": "call_probe",
                            "type": "function",
                            "function": { "name": "ping", "arguments": "{}" }
                        }]
                    }
                }]
            }),
        );
    }
    MockReply::Json(
        200,
        json!({ "id": "probe-ok", "choices": [{ "message": { "role": "assistant", "content": "pong" } }] }),
    )
}

pub(super) fn openai_chunk(
    id: &str,
    delta: Value,
    finish: Option<&str>,
    usage: Option<Value>,
) -> Vec<u8> {
    let mut payload = json!({
        "id": id,
        "object": "chat.completion.chunk",
        "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }]
    });
    if let (Some(u), Some(obj)) = (usage, payload.as_object_mut()) {
        obj.insert("usage".into(), u);
    }
    format!("data: {payload}\n\n").into_bytes()
}

pub(super) fn openai_done() -> Vec<u8> {
    b"data: [DONE]\n\n".to_vec()
}

pub(super) fn sse_data(payload: Value) -> Vec<u8> {
    format!("data: {payload}\n\n").into_bytes()
}

pub(super) fn sse_event(name: &str, payload: Value) -> Vec<u8> {
    format!("event: {name}\ndata: {payload}\n\n").into_bytes()
}

pub(super) fn openai_tool_step(
    id: &str,
    call_id: &str,
    reasoning: Option<&str>,
    usage: Value,
) -> MockReply {
    let mut delta = json!({
        "role": "assistant",
        "tool_calls": [{
            "index": 0, "id": call_id, "type": "function",
            "function": { "name": "read_file", "arguments": "{\"path\":\"fixture.txt\"}" }
        }]
    });
    if let (Some(rc), Some(obj)) = (reasoning, delta.as_object_mut()) {
        obj.insert("reasoning_content".into(), json!(rc));
    }
    MockReply::Sse(vec![
        openai_chunk(id, delta, None, None),
        openai_chunk(id, json!({}), Some("tool_calls"), Some(usage)),
        openai_done(),
    ])
}

pub(super) fn openai_text_step(id: &str, text: &str, usage: Value) -> MockReply {
    MockReply::Sse(vec![
        openai_chunk(
            id,
            json!({"role": "assistant", "content": text}),
            None,
            None,
        ),
        openai_chunk(id, json!({}), Some("stop"), Some(usage)),
        openai_done(),
    ])
}

fn responses_done(inp: u64, out: u64) -> Vec<u8> {
    sse_event(
        "response.completed",
        json!({ "type": "response.completed", "response": { "usage": { "input_tokens": inp, "output_tokens": out } } }),
    )
}

pub(super) fn responses_tool_step(item_id: &str, call_id: &str, inp: u64, out: u64) -> MockReply {
    MockReply::Sse(vec![
        sse_event(
            "response.output_item.added",
            json!({ "type": "response.output_item.added", "output_index": 0, "item": { "id": item_id, "type": "function_call", "call_id": call_id, "name": "read_file" } }),
        ),
        sse_event(
            "response.function_call_arguments.done",
            json!({ "type": "response.function_call_arguments.done", "output_index": 0, "item_id": item_id, "arguments": "{\"path\":\"fixture.txt\"}" }),
        ),
        responses_done(inp, out),
    ])
}

pub(super) fn responses_text_step(text: &str, inp: u64, out: u64) -> MockReply {
    MockReply::Sse(vec![
        sse_event(
            "response.output_text.delta",
            json!({ "type": "response.output_text.delta", "output_index": 0, "delta": text }),
        ),
        responses_done(inp, out),
    ])
}

fn anthropic_sse(
    id: &str,
    block: Value,
    delta: Value,
    stop: &str,
    inp: u64,
    out: u64,
) -> MockReply {
    MockReply::Sse(vec![
        sse_data(
            json!({ "type": "message_start", "message": { "id": id, "usage": { "input_tokens": inp, "output_tokens": 1 } } }),
        ),
        sse_data(json!({ "type": "content_block_start", "index": 0, "content_block": block })),
        sse_data(json!({ "type": "content_block_delta", "index": 0, "delta": delta })),
        sse_data(json!({ "type": "content_block_stop", "index": 0 })),
        sse_data(
            json!({ "type": "message_delta", "delta": { "stop_reason": stop }, "usage": { "output_tokens": out } }),
        ),
        sse_data(json!({ "type": "message_stop" })),
    ])
}

pub(super) fn anthropic_tool_step(id: &str, call_id: &str, inp: u64, out: u64) -> MockReply {
    anthropic_sse(
        id,
        json!({ "type": "tool_use", "id": call_id, "name": "read_file", "input": {} }),
        json!({ "type": "input_json_delta", "partial_json": "{\"path\":\"fixture.txt\"}" }),
        "tool_use",
        inp,
        out,
    )
}

pub(super) fn anthropic_text_step(id: &str, text: &str, inp: u64, out: u64) -> MockReply {
    anthropic_sse(
        id,
        json!({ "type": "text", "text": "" }),
        json!({ "type": "text_delta", "text": text }),
        "end_turn",
        inp,
        out,
    )
}

async fn write_frames(stream: &mut tokio::net::TcpStream, frames: Vec<Vec<u8>>) {
    for frame in frames {
        if stream.write_all(&frame).await.is_err() {
            break;
        }
        let _ = stream.flush().await;
    }
}

async fn write_reply(stream: &mut tokio::net::TcpStream, reply: MockReply) {
    const SSE: &[u8] =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    match reply {
        MockReply::Json(code, val) => {
            let body = val.to_string();
            let resp = format!(
                "HTTP/1.1 {code} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
        MockReply::RateLimit(body) => {
            let resp = format!(
                "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nRetry-After: 5\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
        }
        MockReply::Sse(frames) if stream.write_all(SSE).await.is_ok() => {
            write_frames(stream, frames).await
        }
        MockReply::HoldSse {
            first,
            rest,
            release,
        } if stream.write_all(SSE).await.is_ok() && stream.write_all(&first).await.is_ok() => {
            let _ = stream.flush().await;
            release.notified().await;
            write_frames(stream, rest).await;
        }
        MockReply::BarrierSse { barrier, frames } if stream.write_all(SSE).await.is_ok() => {
            barrier.wait().await;
            write_frames(stream, frames).await;
        }
        _ => {}
    }
}

async fn read_http_request(
    stream: &mut tokio::net::TcpStream,
    observe: &(dyn Fn(&str) + Sync),
) -> Option<RecordedReq> {
    let (mut buf, mut tmp) = (Vec::new(), [0u8; 4096]);
    let header_end = loop {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head.lines();
    let mut req_line = lines.next()?.split_whitespace();
    let (method, path) = (req_line.next()?.to_owned(), req_line.next()?.to_owned());
    let mut content_len = 0usize;
    let mut auth = "";
    for (k, v) in lines.filter_map(|line| line.split_once(':')) {
        if k.trim().eq_ignore_ascii_case("content-length") {
            content_len = v.trim().parse().unwrap_or(0);
        } else if k.trim().eq_ignore_ascii_case("authorization") {
            if !auth.is_empty() {
                observe("[invalid duplicate authorization]");
                return None;
            }
            auth = v.trim();
        }
    }
    observe(auth);
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    Some(RecordedReq {
        method,
        path,
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    })
}
