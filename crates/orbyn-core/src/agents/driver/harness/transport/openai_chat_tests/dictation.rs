use super::*;

#[tokio::test]
async fn refine_dictation_pins_an_allowed_model_and_sends_no_tools() {
    use crate::agents::driver::harness::connections::UpsertProfileSpec;
    use orbyn_contracts::{VoiceConfig, VoiceRefineLevel, VoiceRefineOutcome, VoiceRefineRequest};

    let srv = MockServer::start(|_, _| {
        Resp::Sse(vec![
            sse(r#"{"choices":[{"index":0,"delta":{"content":"Check auth.ts."}}]}"#),
            sse(r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#),
            sse(r#"{"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":8,"total_tokens":50}}"#),
            sse("[DONE]"),
        ])
    }).await;
    let dir = TempDir::new();
    let core = Arc::new(Core::open(CoreConfig::new(dir.path().join("data"), srv.url(""))).unwrap());
    core.set_voice_config(VoiceConfig {
        enabled: true,
        ..Default::default()
    })
    .unwrap();
    let profile = core
        .harness_connections
        .upsert_profile(UpsertProfileSpec {
            profile_id: "dictation".into(),
            name: "Dictation".into(),
            protocol: ProviderProtocol::OpenAiChatCompletions,
            url_mode: orbyn_harness::EndpointUrlMode::BaseUrl,
            endpoint_url: srv.url("/v1"),
            auth_mode: AuthMode::NoneLocalTrusted,
            credential_ref: None,
            api_key: None,
            model_id: "small".into(),
            model_settings: None,
            clear_context_limit: false,
            allowed_models: None,
            explicit_local_trust: true,
            extra_headers: Default::default(),
            max_context_tokens: None,
        })
        .unwrap();
    let mut req = VoiceRefineRequest {
        text: "um check auth.ts".into(),
        level: VoiceRefineLevel::Balanced,
        profile_id: profile.profile_id,
        profile_revision: profile.revision + 1,
        model_id: "small".into(),
        allow_remote: false,
        glossary: None,
    };
    assert_eq!(
        core.refine_dictation(req.clone()).await.outcome,
        VoiceRefineOutcome::Unavailable
    );
    req.profile_revision = profile.revision;
    req.model_id = "unknown".into();
    assert_eq!(
        core.refine_dictation(req.clone()).await.outcome,
        VoiceRefineOutcome::Unavailable
    );
    req.model_id = "small".into();
    let result = core.refine_dictation(req).await;
    assert_eq!(result.text, "Check auth.ts.");
    let requests = srv.recorded();
    assert_eq!(requests.len(), 1);
    let body: Value = serde_json::from_str(&requests[0].body).unwrap();
    assert_eq!(body["model"], "small");
    assert!(body.get("tools").is_none());
    assert_eq!(body["messages"].as_array().unwrap().len(), 2);
}
