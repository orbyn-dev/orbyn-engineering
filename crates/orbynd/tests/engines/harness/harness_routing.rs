//! Real-service `orbynd` integration tests for unified single-admission harness
//! routing across all supported provider protocols, DeepSeek-compatible gateways, custom
//! prefixed gateways, tool pairing, usage emission, cancellation, HTTP 429
//! throttling, destination-change rebind rejection, local read-only fallback,
//! SSE reconnect model preservation, and external engine coexistence.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Method;
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::harness_coding::init_repo_with;
use super::routing_mock::{
    LoopbackProviderServer, MockReply, anthropic_text_step, anthropic_tool_step, is_probe_req,
    openai_chunk, openai_done, openai_text_step, openai_tool_step, probe_reply,
    responses_text_step, responses_tool_step,
};
use crate::support::{Options, Service, TempDir, text_of};

const HARNESS_ENGINE: &str = "orbyn-harness";
const FIXTURE_CONTENT: &str = "unified-routing-fixture-4399\n";

struct ProfileDef<'a> {
    id: &'a str,
    protocol: &'a str,
    url_mode: &'a str,
    endpoint_url: String,
    model_id: &'a str,
    allowed_models: Option<Vec<&'a str>>,
    verify_tools: bool,
}

impl<'a> ProfileDef<'a> {
    fn new(
        id: &'a str,
        protocol: &'a str,
        url_mode: &'a str,
        endpoint_url: String,
        model_id: &'a str,
        verify_tools: bool,
    ) -> Self {
        Self {
            id,
            protocol,
            url_mode,
            endpoint_url,
            model_id,
            allowed_models: None,
            verify_tools,
        }
    }

    fn chat(id: &'a str, endpoint_url: String, model_id: &'a str) -> Self {
        Self::new(
            id,
            "open_ai_chat_completions",
            "base_url",
            endpoint_url,
            model_id,
            false,
        )
    }
}

fn init_fixture_repo(repo: &Path) {
    init_repo_with(repo, FIXTURE_CONTENT);
}

fn harness_beta_options() -> Options {
    Options {
        env: vec![("ORBYN_HARNESS_BETA".into(), "1".into())],
        args: Vec::new(),
    }
}

async fn create_profile(svc: &Service, def: ProfileDef<'_>) -> Value {
    let payload = json!({
        "profile_id": def.id, "name": format!("Profile {}", def.id), "protocol": def.protocol,
        "url_mode": def.url_mode, "endpoint_url": def.endpoint_url,
        "auth_mode": "none_local_trusted", "model_id": def.model_id, "allowed_models": def.allowed_models, "explicit_local_trust": true
    });
    let (st, created) = svc.send("/api/harness/profiles", payload).await;
    assert_eq!(st, 200, "upsert profile {}: {created}", def.id);
    if def.verify_tools {
        let path = format!("/api/harness/profiles/{}/test", def.id);
        let (pst, probe) = svc
            .send(&path, json!({ "allow_metered_tool_probe": true }))
            .await;
        assert_eq!(pst, 200, "probe {}: {probe}", def.id);
        assert_eq!(probe["status"], "tools_verified");
        assert_eq!(probe["profile"]["tools_permitted"], true);
    }
    created
}

async fn set_effective(svc: &Service, body: Value) {
    let resp = svc
        .client
        .request(
            Method::PUT,
            format!("{}/api/harness/effective-model", svc.url),
        )
        .bearer_auth(&svc.token)
        .json(&body)
        .send()
        .await
        .expect("http put");
    let st = resp.status().as_u16();
    let text = resp.text().await.expect("body text");
    assert_eq!(st, 200, "set effective model: {text}");
}

async fn create_thread_with_model(
    svc: &Service,
    project: &str,
    engine: &str,
    model: Option<&str>,
) -> String {
    let (st, body) = svc
        .send(
            "/api/threads",
            json!({ "project_id": project, "engine": engine, "model": model, "title": null, "worktree": null, "skill_profile": null }),
        )
        .await;
    assert_eq!(st, 201, "create thread: {body}");
    body["id"].as_str().expect("thread id").to_owned()
}

#[tokio::test]
async fn routes_all_six_provider_protocols_with_tools_and_usage() {
    let server = LoopbackProviderServer::start(|_idx, req| {
        if is_probe_req(req) {
            return probe_reply(req);
        }
        match req.path.as_str() {
            "/v1/chat/completions" => {
                let has_tool = req.body["messages"].as_array().is_some_and(|m| m.iter().any(|x| x["role"] == "tool"));
                if !has_tool {
                    openai_tool_step("oai-1", "call_oai_read", None, json!({"prompt_tokens": 20, "completion_tokens": 10, "total_tokens": 30}))
                } else {
                    openai_text_step("oai-2", "openai-chat-ok", json!({"prompt_tokens": 40, "completion_tokens": 15, "total_tokens": 55}))
                }
            }
            "/v1/responses" => {
                let has_out = req.body["input"].as_array().is_some_and(|a| a.iter().any(|x| x["type"] == "function_call_output"));
                if !has_out {
                    responses_tool_step("fc_resp_0", "call_resp_read", 30, 12)
                } else {
                    responses_text_step("openai-responses-ok", 50, 20)
                }
            }
            "/v1/messages" => {
                let has_res = req.body["messages"].as_array().is_some_and(|msgs| {
                    msgs.iter().any(|m| m["content"].as_array().is_some_and(|c| c.iter().any(|b| b["type"] == "tool_result")))
                });
                if !has_res {
                    anthropic_tool_step("anth-1", "toolu_read_1", 25, 11)
                } else {
                    anthropic_text_step("anth-2", "anthropic-messages-ok", 45, 14)
                }
            }
            "/chat/completions" => {
                let has_tool = req.body["messages"].as_array().is_some_and(|m| m.iter().any(|x| x["role"] == "tool"));
                if !has_tool {
                    openai_tool_step(
                        "ds-1", "call_ds_read", Some("plan-read-fixture-4399"),
                        json!({"prompt_tokens": 60, "completion_tokens": 18, "total_tokens": 78, "prompt_cache_hit_tokens": 40, "prompt_cache_miss_tokens": 20}),
                    )
                } else {
                    openai_text_step(
                        "ds-2", "deepseek-chat-ok",
                        json!({"prompt_tokens": 70, "completion_tokens": 12, "total_tokens": 82, "prompt_cache_hit_tokens": 50, "prompt_cache_miss_tokens": 20}),
                    )
                }
            }
            "/anthropic/v1/messages" => anthropic_text_step("dsm-1", "deepseek-messages-ok", 33, 9),
            "/gw/openai/v1/chat/completions" => {
                openai_text_step("gw-1", "custom-gateway-ok", json!({"prompt_tokens": 19, "completion_tokens": 7, "total_tokens": 26}))
            }
            other => MockReply::Json(404, json!({ "error": { "message": format!("unknown {other}") } })),
        }
    })
    .await;

    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    init_fixture_repo(&repo);
    let svc = Service::start(&dir.path().join("data"), harness_beta_options());
    let project = svc.project(&repo, true).await;

    let defs = [
        ProfileDef::new(
            "p-oai-chat",
            "open_ai_chat_completions",
            "base_url",
            server.url(""),
            "gpt-4o-test",
            true,
        ),
        ProfileDef::new(
            "p-oai-resp",
            "open_ai_responses",
            "base_url",
            server.url(""),
            "gpt-5-resp-test",
            true,
        ),
        ProfileDef::new(
            "p-anth",
            "anthropic_messages",
            "base_url",
            server.url(""),
            "claude-sonnet-test",
            true,
        ),
        ProfileDef::new(
            "p-ds-chat",
            "open_ai_chat_completions",
            "full_route",
            server.url("/chat/completions"),
            "deepseek-reasoner",
            true,
        ),
        ProfileDef::new(
            "p-ds-msg",
            "anthropic_messages",
            "full_route",
            server.url("/anthropic/v1/messages"),
            "deepseek-chat",
            false,
        ),
        ProfileDef::chat("p-gw", server.url("/gw/openai"), "gw-model-1"),
    ];
    for def in defs {
        create_profile(&svc, def).await;
    }

    let cases = [
        (
            "p-oai-chat",
            "/v1/chat/completions",
            "gpt-4o-test",
            "openai-chat-ok",
            true,
            85u64,
        ),
        (
            "p-oai-resp",
            "/v1/responses",
            "gpt-5-resp-test",
            "openai-responses-ok",
            true,
            112u64,
        ),
        (
            "p-anth",
            "/v1/messages",
            "claude-sonnet-test",
            "anthropic-messages-ok",
            true,
            95u64,
        ),
        (
            "p-ds-chat",
            "/chat/completions",
            "deepseek-reasoner",
            "deepseek-chat-ok",
            true,
            160u64,
        ),
        (
            "p-ds-msg",
            "/anthropic/v1/messages",
            "deepseek-chat",
            "deepseek-messages-ok",
            false,
            42u64,
        ),
        (
            "p-gw",
            "/gw/openai/v1/chat/completions",
            "gw-model-1",
            "custom-gateway-ok",
            false,
            26u64,
        ),
    ];

    for (profile_id, expected_path, expected_model, expected_text, expects_tool, expected_tokens) in
        cases
    {
        set_effective(&svc, json!({ "profile_id": profile_id })).await;
        let thread = svc.thread(&project, HARNESS_ENGINE).await;
        let _run = svc.admit(&thread, "Read fixture.txt and confirm.").await;
        assert_eq!(
            svc.finished(&thread).await,
            "completed",
            "route {profile_id}"
        );
        assert_eq!(text_of(&svc.all_events(&thread).await), expected_text);

        let usage = svc.json(&format!("/api/threads/{thread}/usage")).await;
        assert_eq!(
            usage["total_tokens"], expected_tokens,
            "usage {profile_id}: {usage}"
        );
        if profile_id == "p-oai-chat" {
            assert_eq!(usage["raw"]["context_used_tokens"], 55);
        }
        if profile_id == "p-ds-chat" {
            assert_eq!(usage["raw"]["cached_read_tokens"], 90);
        }

        let reqs: Vec<_> = server
            .post_requests()
            .into_iter()
            .filter(|r| r.path == expected_path && !is_probe_req(r))
            .collect();
        assert!(!reqs.is_empty(), "expected POST to {expected_path}");
        assert_eq!(reqs[0].body["model"], expected_model);
        if expects_tool {
            assert_eq!(
                reqs.len(),
                2,
                "expected tool-call + follow-up on {expected_path}"
            );
            let follow_up = serde_json::to_string(&reqs[1].body).unwrap();
            assert!(
                follow_up.contains("unified-routing-fixture-4399"),
                "{follow_up}"
            );
            if profile_id == "p-ds-chat" {
                // A matching path and model name do not authorize returning private
                // reasoning to a gateway. The direct adapter has separate wire tests.
                assert!(!follow_up.contains("plan-read-fixture-4399"));
                assert!(!follow_up.contains("reasoning_content"));
                assert!(reqs.iter().all(|r| r.body.get("thinking").is_none()));
            }
        } else {
            assert!(
                reqs[0].body.get("tools").is_none(),
                "unverified profile {profile_id} must not advertise tools: {}",
                reqs[0].body
            );
        }
    }

    // Existing built-in external engine (`claude` fake engine) still works cleanly.
    let claude_thread = svc.thread(&project, "claude").await;
    let _claude_run = svc.admit(&claude_thread, "hello claude").await;
    assert_eq!(svc.finished(&claude_thread).await, "completed");
    svc.stop().await;
}

#[tokio::test]
async fn cancel_429_rebind_rejection_and_sse_reconnect_preserve_model() {
    let release_cancel = Arc::new(Notify::new());
    let release_reconnect = Arc::new(Notify::new());
    let (rc1, rc2) = (Arc::clone(&release_cancel), Arc::clone(&release_reconnect));

    let server_a = LoopbackProviderServer::start(move |_idx, req| {
        if is_probe_req(req) {
            return probe_reply(req);
        }
        match req.path.as_str() {
            "/cancel/v1/chat/completions" => MockReply::HoldSse {
                first: openai_chunk("cx-1", json!({"role": "assistant", "content": "before-cancel "}), None, None),
                rest: vec![openai_chunk("cx-1", json!({"content": "LATE_CANCEL_TEXT"}), Some("stop"), None), openai_done()],
                release: Arc::clone(&rc1),
            },
            "/throttle/v1/chat/completions" => {
                MockReply::RateLimit(json!({ "error": { "message": "rate limit exceeded" } }).to_string())
            }
            "/rebind/v1/chat/completions" => {
                openai_text_step("rb-1", "rev1-answer", json!({"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}))
            }
            "/reconnect/v1/chat/completions" => MockReply::HoldSse {
                first: openai_chunk("rc-1", json!({"role": "assistant", "content": "part-one "}), None, None),
                rest: vec![
                    openai_chunk("rc-1", json!({"content": "part-two"}), Some("stop"), Some(json!({"prompt_tokens": 12, "completion_tokens": 6, "total_tokens": 18}))),
                    openai_done(),
                ],
                release: Arc::clone(&rc2),
            },
            _ => MockReply::Json(404, json!({})),
        }
    })
    .await;

    let server_b = LoopbackProviderServer::start(|_idx, _req| {
        openai_text_step(
            "b-1",
            "SHOULD_NOT_REACH_B",
            json!({"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}),
        )
    })
    .await;

    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    init_fixture_repo(&repo);
    let svc = Service::start(&dir.path().join("data"), harness_beta_options());
    let project = svc.project(&repo, true).await;

    // 1. Mid-stream cancellation.
    create_profile(
        &svc,
        ProfileDef::chat("p-cancel", server_a.url("/cancel"), "cancel-model"),
    )
    .await;
    set_effective(&svc, json!({ "profile_id": "p-cancel" })).await;
    let cancel_thread = svc.thread(&project, HARNESS_ENGINE).await;
    let cancel_run = svc.admit(&cancel_thread, "stream slowly").await;
    let initial = svc
        .events_until(&cancel_thread, None, |ev| {
            ev["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && ev["event"]["delta"]
                    .as_str()
                    .is_some_and(|d| d.contains("before-cancel"))
        })
        .await;
    assert!(text_of(&initial).contains("before-cancel"));
    assert_eq!(
        svc.send(&format!("/api/runs/{cancel_run}/cancel"), json!({}))
            .await
            .0,
        202
    );
    assert_eq!(svc.finished(&cancel_thread).await, "cancelled");
    release_cancel.notify_waiters();
    assert!(!text_of(&svc.all_events(&cancel_thread).await).contains("LATE_CANCEL_TEXT"));

    // 2. HTTP 429 throttling fails cleanly without silent fallback.
    create_profile(
        &svc,
        ProfileDef::chat("p-429", server_a.url("/throttle"), "throttle-model"),
    )
    .await;
    set_effective(&svc, json!({ "profile_id": "p-429" })).await;
    let t429 = svc.thread(&project, HARNESS_ENGINE).await;
    let _ = svc.admit(&t429, "trigger throttle").await;
    assert_eq!(svc.finished(&t429).await, "failed");
    let serialized_429 = serde_json::to_string(&svc.all_events(&t429).await).unwrap();
    assert!(serialized_429.contains("429") || serialized_429.to_lowercase().contains("rate limit"));

    // 3. Destination-change reauthorization rejection (fail closed, zero requests to server_b).
    create_profile(
        &svc,
        ProfileDef::chat("p-rebind", server_a.url("/rebind"), "rebind-model"),
    )
    .await;
    set_effective(&svc, json!({ "profile_id": "p-rebind" })).await;
    let rebind_thread = svc.thread(&project, HARNESS_ENGINE).await;
    let _ = svc.admit(&rebind_thread, "turn one").await;
    assert_eq!(svc.finished(&rebind_thread).await, "completed");
    assert_eq!(
        text_of(&svc.all_events(&rebind_thread).await),
        "rev1-answer"
    );

    let updated = create_profile(
        &svc,
        ProfileDef::chat("p-rebind", server_b.url("/rebind"), "rebind-model"),
    )
    .await;
    assert_eq!(updated["revision"], 2);
    let _ = svc
        .admit(&rebind_thread, "turn two after destination change")
        .await;
    assert_eq!(svc.finished(&rebind_thread).await, "failed");
    assert!(
        server_b.post_requests().is_empty(),
        "must fail closed and NEVER hit server_b"
    );

    // 4. SSE reconnect preserves selected model.
    create_profile(
        &svc,
        ProfileDef {
            allowed_models: Some(vec!["rc-custom-model"]),
            ..ProfileDef::chat("p-rc", server_a.url("/reconnect"), "rc-default")
        },
    )
    .await;
    let selected_model = "p-rc:rc-custom-model";
    let rc_thread =
        create_thread_with_model(&svc, &project, HARNESS_ENGINE, Some(selected_model)).await;
    let _ = svc.admit(&rc_thread, "stream two parts").await;
    let prefix = svc
        .events_until(&rc_thread, None, |ev| {
            ev["event"]["type"] == "TEXT_MESSAGE_CONTENT"
                && ev["event"]["delta"]
                    .as_str()
                    .is_some_and(|d| d.contains("part-one"))
        })
        .await;
    let cutoff_seq = prefix.last().and_then(|e| e["seq"].as_i64()).expect("seq");
    release_reconnect.notify_one();
    let suffix = svc
        .events_until(&rc_thread, Some(cutoff_seq), |ev| {
            ev["event"]["type"] == "RUN_FINISHED"
        })
        .await;
    assert_eq!(svc.finished(&rc_thread).await, "completed");
    assert_eq!(
        format!("{}{}", text_of(&prefix), text_of(&suffix)),
        "part-one part-two"
    );
    assert_eq!(
        svc.json(&format!("/api/threads/{rc_thread}")).await["model"],
        selected_model
    );

    let terminal_seq = suffix
        .last()
        .and_then(|e| e["seq"].as_i64())
        .expect("terminal seq");
    let mut tail = svc
        .sse(&format!(
            "/api/threads/{rc_thread}/events?after={terminal_seq}"
        ))
        .await;
    assert!(
        tokio::time::timeout(Duration::from_millis(120), tail.next())
            .await
            .is_err()
    );
    svc.stop().await;
}

#[tokio::test]
async fn local_readonly_fallback_without_profiles_or_hosted_credentials_still_works() {
    let server = LoopbackProviderServer::start(|_idx, _req| {
        openai_text_step(
            "local-1",
            "local-fallback-ok",
            json!({"prompt_tokens": 8, "completion_tokens": 4, "total_tokens": 12}),
        )
    })
    .await;

    let dir = TempDir::new();
    let repo = dir.path().join("repo");
    init_fixture_repo(&repo);
    let svc = Service::start(
        &dir.path().join("data"),
        Options {
            env: vec![
                ("ORBYN_HARNESS_READONLY_BETA".into(), "1".into()),
                (
                    "ORBYN_HARNESS_LOCAL_ENDPOINT".into(),
                    server.url("/v1/chat/completions"),
                ),
                ("ORBYN_HARNESS_LOCAL_MODEL".into(), "llama3:8b".into()),
            ],
            args: Vec::new(),
        },
    );
    let project = svc.project(&repo, true).await;
    let thread = create_thread_with_model(&svc, &project, HARNESS_ENGINE, Some("llama3:8b")).await;
    let _ = svc.admit(&thread, "hello local fallback").await;
    assert_eq!(svc.finished(&thread).await, "completed");
    assert_eq!(text_of(&svc.all_events(&thread).await), "local-fallback-ok");
    let reqs = server.post_requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].path, "/v1/chat/completions");
    assert_eq!(reqs[0].body["model"], "llama3:8b");
    svc.stop().await;
}
