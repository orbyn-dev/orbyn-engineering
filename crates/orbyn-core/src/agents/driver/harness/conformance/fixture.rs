//! Deterministic in-process loopback SSE fixture server and protocol payload builders
//! for the provider conformance suite. Zero live network calls, zero sleeps, zero panics.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use orbyn_harness::ProviderProtocol;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::ConformanceProfileKind;

#[derive(Clone, Debug)]
pub(super) struct FixtureReq {
    pub(super) path: String,
    pub(super) headers: BTreeMap<String, String>,
    pub(super) body: String,
}

pub(super) enum FixtureResp {
    Raw(u16, Vec<(&'static str, String)>, Vec<u8>),
    Sse(Vec<Vec<u8>>),
    Hold(Vec<u8>, Arc<Notify>, Arc<Notify>),
}

pub(super) struct FixtureServer {
    addr: SocketAddr,
    reqs: Arc<Mutex<Vec<FixtureReq>>>,
    stop: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

impl FixtureServer {
    pub(super) async fn start<F>(handler: F) -> Result<Self, String>
    where
        F: Fn(usize, &FixtureReq) -> FixtureResp + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("bind loopback failed: {e}"))?;
        let addr = listener.local_addr().map_err(|e| e.to_string())?;
        let reqs = Arc::new(Mutex::new(Vec::new()));
        let (reqs_c, handler) = (Arc::clone(&reqs), Arc::new(handler));
        let (calls, stop) = (Arc::new(AtomicUsize::new(0)), CancellationToken::new());
        let stop_c = stop.clone();

        let task = tokio::spawn(async move {
            loop {
                let acc = tokio::select! {
                    biased;
                    _ = stop_c.cancelled() => break,
                    res = listener.accept() => res,
                };
                let Ok((mut s, _)) = acc else { break };
                let (rc, hc, cc) = (
                    Arc::clone(&reqs_c),
                    Arc::clone(&handler),
                    Arc::clone(&calls),
                );
                tokio::spawn(async move {
                    let Some(rec) = read_request(&mut s).await else {
                        return;
                    };
                    let idx = cc.fetch_add(1, Ordering::SeqCst);
                    if let Ok(mut g) = rc.lock() {
                        g.push(rec.clone());
                    }
                    write_response(&mut s, hc(idx, &rec)).await;
                });
            }
        });
        Ok(Self {
            addr,
            reqs,
            stop,
            task,
        })
    }

    pub(super) fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.addr.port())
    }

    pub(super) fn recorded(&self) -> Vec<FixtureReq> {
        self.reqs.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl Drop for FixtureServer {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

async fn write_response(s: &mut tokio::net::TcpStream, resp: FixtureResp) {
    const SSE: &[u8] =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    match resp {
        FixtureResp::Raw(st, hdrs, body) => {
            let mut h = format!(
                "HTTP/1.1 {st} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (k, v) in hdrs {
                h.push_str(&format!("{k}: {v}\r\n"));
            }
            h.push_str("\r\n");
            let _ = s.write_all(h.as_bytes()).await;
            let _ = s.write_all(&body).await;
            let _ = s.flush().await;
        }
        FixtureResp::Sse(chunks) => {
            let _ = s.write_all(SSE).await;
            for c in chunks {
                if s.write_all(&c).await.is_err() {
                    break;
                }
                let _ = s.flush().await;
            }
        }
        FixtureResp::Hold(first, sent, release) => {
            let _ = s.write_all(SSE).await;
            let _ = s.write_all(&first).await;
            let _ = s.flush().await;
            sent.notify_one();
            release.notified().await;
        }
    }
}

async fn read_request(s: &mut tokio::net::TcpStream) -> Option<FixtureReq> {
    let (mut buf, mut tmp) = (Vec::new(), [0u8; 2048]);
    let end = loop {
        let n = s.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..end]);
    let mut lines = head.lines();
    let path = lines.next()?.split_whitespace().nth(1)?.to_owned();
    let (mut headers, mut len) = (BTreeMap::new(), 0usize);
    for (k, v) in lines.filter_map(|l| l.split_once(':')) {
        let (key, val) = (k.trim().to_ascii_lowercase(), v.trim().to_owned());
        if key == "content-length" {
            len = val.parse().unwrap_or(0);
        }
        headers.insert(key, val);
    }
    let mut body = buf[end..].to_vec();
    while body.len() < len {
        let n = s.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(len);
    Some(FixtureReq {
        path,
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

fn sse_one(payload: &str) -> FixtureResp {
    FixtureResp::Sse(vec![payload.as_bytes().to_vec()])
}

fn anthropic_text_sse(
    start_usage: &str,
    text: &str,
    stop_reason: &str,
    out_tok: u64,
) -> FixtureResp {
    let esc = serde_json::to_string(text).unwrap_or_else(|_| "\"ok\"".into());
    sse_one(&format!(
        "data: {{\"type\":\"message_start\",\"message\":{{\"id\":\"msg_f\",\"usage\":{start_usage}}}}}\n\n\
         data: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"text\",\"text\":\"\"}}}}\n\n\
         data: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":{esc}}}}}\n\n\
         data: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n\
         data: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"{stop_reason}\"}},\"usage\":{{\"output_tokens\":{out_tok}}}}}\n\n\
         data: {{\"type\":\"message_stop\"}}\n\n"
    ))
}

pub(super) fn mixed_turn_0(kind: ConformanceProfileKind) -> FixtureResp {
    match kind {
        ConformanceProfileKind::DeepSeekChat => sse_one(concat!(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"Inspecting Cargo.toml first.\"}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Checking file...\",\"tool_calls\":[{\"index\":0,\"id\":\"call_mix_1\",\"type\":\"function\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"Cargo.toml\\\"}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":20,\"total_tokens\":120,\"prompt_cache_hit_tokens\":40,\"prompt_cache_miss_tokens\":60,\"completion_tokens_details\":{\"reasoning_tokens\":8}}}\n\n",
            "data: [DONE]\n\n",
        )),
        ConformanceProfileKind::OpenAiChatCompletions
        | ConformanceProfileKind::CustomOpenAiGateway => sse_one(concat!(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Checking file...\",\"tool_calls\":[{\"index\":0,\"id\":\"call_mix_1\",\"type\":\"function\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"Cargo.toml\\\"}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":20,\"total_tokens\":120}}\n\n",
            "data: [DONE]\n\n",
        )),
        ConformanceProfileKind::OpenAiResponses => sse_one(concat!(
            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"Checking file...\"}\n\n",
            "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"id\":\"fc_mix\",\"type\":\"function_call\",\"call_id\":\"call_mix_1\",\"name\":\"read_file\"}}\n\n",
            "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":1,\"item_id\":\"fc_mix\",\"delta\":\"{\\\"path\\\":\"}\n\n",
            "event: response.function_call_arguments.done\ndata: {\"type\":\"response.function_call_arguments.done\",\"output_index\":1,\"item_id\":\"fc_mix\",\"arguments\":\"{\\\"path\\\":\\\"Cargo.toml\\\"}\"}\n\n",
            "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":100,\"output_tokens\":20,\"total_tokens\":120}}}\n\n",
        )),
        ConformanceProfileKind::AnthropicMessages
        | ConformanceProfileKind::DeepSeekMessages
        | ConformanceProfileKind::CustomAnthropicGateway => sse_one(concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_mix_1\",\"usage\":{\"input_tokens\":100,\"output_tokens\":1}}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Checking file...\"}}\n\n",
            "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"call_mix_1\",\"name\":\"read_file\",\"input\":{}}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"Cargo.toml\\\"}\"}}\n\n",
            "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":20}}\n\n",
            "data: {\"type\":\"message_stop\"}\n\n",
        )),
    }
}

fn tool_call_sse(kind: ConformanceProfileKind, id: &str, name: &str, args: &str) -> FixtureResp {
    let args_esc = serde_json::to_string(args).unwrap_or_else(|_| "\"{}\"".into());
    match kind.protocol() {
        ProviderProtocol::OpenAiChatCompletions => sse_one(&format!(
            "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"tool_calls\":[{{\"index\":0,\"id\":\"{id}\",\"type\":\"function\",\"function\":{{\"name\":\"{name}\",\"arguments\":{args_esc}}}}}]}}}}]}}\n\n\
             data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"tool_calls\"}}]}}\n\n\
             data: [DONE]\n\n"
        )),
        ProviderProtocol::OpenAiResponses => sse_one(&format!(
            "event: response.output_item.added\ndata: {{\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{{\"id\":\"fc_0\",\"type\":\"function_call\",\"call_id\":\"{id}\",\"name\":\"{name}\"}}}}\n\n\
             event: response.function_call_arguments.done\ndata: {{\"type\":\"response.function_call_arguments.done\",\"output_index\":0,\"item_id\":\"fc_0\",\"arguments\":{args_esc}}}\n\n\
             event: response.completed\ndata: {{\"type\":\"response.completed\",\"response\":{{}}}}\n\n"
        )),
        ProviderProtocol::AnthropicMessages => sse_one(&format!(
            "data: {{\"type\":\"message_start\",\"message\":{{\"id\":\"msg_tc\",\"usage\":{{\"input_tokens\":15,\"output_tokens\":1}}}}}}\n\n\
             data: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"{name}\",\"input\":{{}}}}}}\n\n\
             data: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"input_json_delta\",\"partial_json\":{args_esc}}}}}\n\n\
             data: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n\
             data: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"tool_use\"}},\"usage\":{{\"output_tokens\":12}}}}\n\n\
             data: {{\"type\":\"message_stop\"}}\n\n"
        )),
    }
}

pub(super) fn invalid_tool_args(kind: ConformanceProfileKind) -> FixtureResp {
    tool_call_sse(kind, "call_bad_1", "read_file", r#"{"path":"#)
}

pub(super) fn single_write_tool_call(kind: ConformanceProfileKind) -> FixtureResp {
    tool_call_sse(
        kind,
        "call_restart_1",
        "write_file",
        r#"{"path":"out.txt","content":"hello"}"#,
    )
}

pub(super) fn refusal(kind: ConformanceProfileKind) -> FixtureResp {
    match kind.protocol() {
        ProviderProtocol::OpenAiChatCompletions => sse_one(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"refusal\":\"Policy refusal: request denied.\"}}]}\n\n\
             data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        ),
        ProviderProtocol::OpenAiResponses => sse_one(
            "event: response.incomplete\ndata: {\"type\":\"response.incomplete\",\"response\":{\"incomplete_details\":{\"reason\":\"content_filter\"}}}\n\n",
        ),
        ProviderProtocol::AnthropicMessages => sse_one(
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_ref\",\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\n\n\
             data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\"},\"usage\":{\"output_tokens\":2}}\n\n\
             data: {\"type\":\"message_stop\"}\n\n",
        ),
    }
}

pub(super) fn truncation(kind: ConformanceProfileKind) -> FixtureResp {
    match kind.protocol() {
        ProviderProtocol::OpenAiChatCompletions => sse_one(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial output\"}}]}\n\n\
             data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n",
        ),
        ProviderProtocol::OpenAiResponses => sse_one(concat!(
            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"partial output\"}\n\n",
            "event: response.incomplete\ndata: {\"type\":\"response.incomplete\",\"response\":{\"incomplete_details\":{\"reason\":\"max_output_tokens\"}}}\n\n",
        )),
        ProviderProtocol::AnthropicMessages => anthropic_text_sse(
            r#"{"input_tokens":10,"output_tokens":1}"#,
            "partial output",
            "max_tokens",
            16,
        ),
    }
}

pub(super) fn cancel_hold(
    kind: ConformanceProfileKind,
    sent: Arc<Notify>,
    release: Arc<Notify>,
) -> FixtureResp {
    let first = match kind.protocol() {
        ProviderProtocol::OpenAiChatCompletions => {
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"streaming...\"}}]}\n\n"
        }
        ProviderProtocol::OpenAiResponses => {
            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"streaming...\"}\n\n"
        }
        ProviderProtocol::AnthropicMessages => concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_c\",\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"streaming...\"}}\n\n"
        ),
    };
    FixtureResp::Hold(first.as_bytes().to_vec(), sent, release)
}

pub(super) fn simple_ok(kind: ConformanceProfileKind, text: &str) -> FixtureResp {
    let esc = serde_json::to_string(text).unwrap_or_else(|_| "\"ok\"".into());
    match kind.protocol() {
        ProviderProtocol::OpenAiChatCompletions => sse_one(&format!(
            "data: {{\"choices\":[{{\"index\":0,\"delta\":{{\"content\":{esc}}}}}]}}\n\n\
             data: {{\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":20,\"completion_tokens\":10,\"total_tokens\":30}}}}\n\n\
             data: [DONE]\n\n"
        )),
        ProviderProtocol::OpenAiResponses => sse_one(&format!(
            "event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":{esc}}}\n\n\
             event: response.completed\ndata: {{\"type\":\"response.completed\",\"response\":{{\"usage\":{{\"input_tokens\":20,\"output_tokens\":10,\"total_tokens\":30}}}}}}\n\n"
        )),
        ProviderProtocol::AnthropicMessages => anthropic_text_sse(
            r#"{"input_tokens":20,"output_tokens":1}"#,
            text,
            "end_turn",
            10,
        ),
    }
}

pub(super) fn usage_turn(kind: ConformanceProfileKind) -> FixtureResp {
    match kind {
        ConformanceProfileKind::DeepSeekChat => sse_one(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"usage-ok\"}}]}\n\n\
             data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":200,\"completion_tokens\":50,\"total_tokens\":250,\"prompt_cache_hit_tokens\":80,\"prompt_cache_miss_tokens\":120,\"completion_tokens_details\":{\"reasoning_tokens\":20}}}\n\n\
             data: [DONE]\n\n",
        ),
        ConformanceProfileKind::OpenAiChatCompletions
        | ConformanceProfileKind::CustomOpenAiGateway => sse_one(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"usage-ok\"}}]}\n\n\
             data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":200,\"completion_tokens\":50,\"total_tokens\":250,\"prompt_tokens_details\":{\"cached_tokens\":80},\"completion_tokens_details\":{\"reasoning_tokens\":20}}}\n\n\
             data: [DONE]\n\n",
        ),
        ConformanceProfileKind::OpenAiResponses => sse_one(concat!(
            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"usage-ok\"}\n\n",
            "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":200,\"input_tokens_details\":{\"cached_tokens\":80},\"output_tokens\":50,\"output_tokens_details\":{\"reasoning_tokens\":20},\"total_tokens\":250}}}\n\n",
        )),
        ConformanceProfileKind::AnthropicMessages
        | ConformanceProfileKind::DeepSeekMessages
        | ConformanceProfileKind::CustomAnthropicGateway => anthropic_text_sse(
            r#"{"input_tokens":120,"cache_read_input_tokens":80,"cache_creation_input_tokens":40,"output_tokens":1}"#,
            "usage-ok",
            "end_turn",
            50,
        ),
    }
}

pub(super) fn rate_limit_429() -> FixtureResp {
    FixtureResp::Raw(
        429,
        vec![
            ("Content-Type", "application/json".into()),
            ("Retry-After", "7".into()),
        ],
        br#"{"error":{"message":"rate limit exceeded"}}"#.to_vec(),
    )
}

pub(super) fn redirect_302() -> FixtureResp {
    FixtureResp::Raw(
        302,
        vec![("Location", "https://evil.example/steal".into())],
        Vec::new(),
    )
}
