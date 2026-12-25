use super::super::background::Background;
use super::background_and_errors::spawned;
use super::protocol_and_sandbox::turn_spec;
use super::*;

#[test]
fn a_notification_involves_the_thread_or_a_tracked_agent() {
    let mut background = Background::new("thread");
    spawned(&mut background, "child");
    assert!(background.involves(&json!({ "threadId": "thread" })));
    assert!(background.involves(&json!({ "threadId": "child" })));
    assert!(background.involves(&json!({ "thread": { "id": "child" } })));
    assert!(!background.involves(&json!({ "threadId": "stranger" })));
    assert!(!background.involves(&json!({})));
}

fn error_notification(error: Value, will_retry: bool) -> Value {
    json!({ "threadId": "thread", "willRetry": will_retry, "error": error })
}

#[test]
fn an_error_the_engine_will_retry_is_shown_and_does_not_fail_the_turn_that_then_completes() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "error",
        &error_notification(json!({ "message": "Reconnecting" }), true),
    );
    assert!(
        step.events.iter().any(|event| matches!(
            event,
            EngineEvent::Agui(AgUiEvent::Custom { name, value })
                if name == "engine.retrying" && value["message"] == "Reconnecting"
        )),
        "the retry is shown to the person"
    );
    assert_eq!(step.outcome, None, "a retried error ends nothing");
    assert_eq!(
        finished(&mut mapper, json!({ "status": "completed" })),
        Some(EngineOutcome::Completed),
        "the earlier retried error is not carried into the end"
    );
}

#[test]
fn a_failed_turn_names_its_own_error_then_the_last_one_then_a_fixed_line() {
    // The turn's own error wins over an earlier `error` notification.
    let mut mapper_a = mapper();
    mapper_a.on_notification(
        "error",
        &error_notification(json!({ "message": "earlier" }), false),
    );
    assert_eq!(
        finished(
            &mut mapper_a,
            json!({ "status": "failed", "error": { "message": "the turn said" } })
        ),
        Some(EngineOutcome::Failed("the turn said".into()))
    );
    // With no error of its own the turn takes the last notification's message.
    let mut mapper_b = mapper();
    mapper_b.on_notification(
        "error",
        &error_notification(json!({ "message": "earlier" }), false),
    );
    assert_eq!(
        finished(&mut mapper_b, json!({ "status": "failed" })),
        Some(EngineOutcome::Failed("earlier".into()))
    );
    // A notification with no message still fails the turn, with a fixed line.
    let mut mapper_c = mapper();
    mapper_c.on_notification("error", &error_notification(json!({}), false));
    assert_eq!(
        finished(&mut mapper_c, json!({ "status": "failed" })),
        Some(EngineOutcome::Failed("Codex reported an error.".into()))
    );
    // A failed turn with nothing at all to say fails with the other fixed line.
    assert_eq!(
        finished(&mut mapper(), json!({ "status": "failed" })),
        Some(EngineOutcome::Failed("Codex failed the turn.".into()))
    );
}

#[test]
fn an_unauthorized_error_fails_the_turn_and_is_never_taken_for_a_usage_limit() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "error",
        &error_notification(
            json!({ "message": "Unauthorized", "codexErrorInfo": "unauthorized" }),
            false,
        ),
    );
    assert!(
        !step
            .events
            .iter()
            .any(|event| matches!(event, EngineEvent::Limited { .. })),
        "a sign-in failure is not a limit"
    );
    assert_eq!(
        finished(&mut mapper, json!({ "status": "failed" })),
        Some(EngineOutcome::Failed("Unauthorized".into()))
    );
}

#[test]
fn a_usage_limit_takes_its_reset_from_the_error_first_then_the_account_window_then_none() {
    let limited = |step: &super::super::events::Step| {
        step.events.iter().find_map(|event| match event {
            EngineEvent::Limited { resets_at } => Some(*resets_at),
            _ => None,
        })
    };
    let limit_error = || {
        error_notification(
            json!({ "message": "Out", "codexErrorInfo": "usageLimitExceeded", "resetsAt": 900 }),
            false,
        )
    };
    let window = json!({ "rateLimits": { "primary": { "usedPercent": 100, "resetsAt": 500 } } });

    // The error's own reset wins over the account window.
    let mut with_both = mapper();
    with_both.on_notification("account/rateLimits/updated", &window);
    assert_eq!(
        limited(&with_both.on_notification("error", &limit_error())),
        Some(Some(900))
    );
    // Without one in the error, the spent window gives it.
    let mut window_only = mapper();
    window_only.on_notification("account/rateLimits/updated", &window);
    let bare = error_notification(
        json!({ "message": "Out", "codexErrorInfo": "usageLimitExceeded" }),
        false,
    );
    assert_eq!(
        limited(&window_only.on_notification("error", &bare)),
        Some(Some(500))
    );
    // With neither, it is still a limit, with no time to wait for.
    assert_eq!(
        limited(&mapper().on_notification("error", &bare)),
        Some(None)
    );
}

#[test]
fn a_result_schema_goes_to_codex_with_the_turn_and_only_then() {
    let thread = json!({ "model": "m", "reasoningEffort": "low" });
    let plain = turn_params(&turn_spec(), "workspace-write", "s", &thread).unwrap();
    assert!(plain.get("outputSchema").is_none(), "{plain}");

    let schema = json!({
        "type": "object",
        "properties": { "n": { "type": "integer" } },
        "required": ["n"],
        "additionalProperties": false,
    });
    let mut spec = turn_spec();
    spec.result_schema = Some(schema.clone());
    let asked = turn_params(&spec, "workspace-write", "s", &thread).unwrap();
    assert_eq!(asked["outputSchema"], schema);
}

#[test]
fn token_usage_prefers_last_total_tokens_and_emits_only_engine_usage() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "thread/tokenUsage/updated",
        &json!({
            "threadId": "thread",
            "tokenUsage": {
                "total": { "totalTokens": 120 },
                "last": { "totalTokens": 24 },
                "modelContextWindow": 1000,
            },
        }),
    );
    assert_eq!(step.events.len(), 1);
    assert!(matches!(
        &step.events[0],
        EngineEvent::Usage(usage)
            if usage.total_tokens == Some(24) && usage.context_window == Some(1000)
    ));
}

#[test]
fn context_compaction_events_emit_and_deduplicate_across_item_and_thread_compacted() {
    let mut mapper = mapper();

    let started = mapper.on_notification(
        "item/started",
        &json!({
            "threadId": "thread",
            "item": { "type": "contextCompaction", "id": "cmp-1" },
        }),
    );
    assert!(matches!(
        &started.events[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacting" && *value == json!({ "trigger": "auto" })
    ));

    let completed = mapper.on_notification(
        "item/completed",
        &json!({
            "threadId": "thread",
            "item": {
                "type": "contextCompaction",
                "id": "cmp-1",
                "summary": "Compacted earlier messages",
            },
        }),
    );
    assert!(completed.events.iter().any(|event| matches!(
        event,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "context.compacted"
                && *value == json!({ "trigger": "auto", "summary": "Compacted earlier messages" })
    )));

    // A duplicate thread/compacted for the same compaction is suppressed.
    let duplicate = mapper.on_notification("thread/compacted", &json!({ "threadId": "thread" }));
    assert!(duplicate.events.is_empty());

    // Starting a new compaction item or completing the turn resets deduplication.
    mapper.on_notification(
        "turn/completed",
        &json!({ "threadId": "thread", "turn": { "status": "completed" } }),
    );
    let manual = mapper.on_notification("thread/compacted", &json!({ "threadId": "thread" }));
    assert!(matches!(
        &manual.events[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted" && *value == json!({ "trigger": "manual" })
    ));

    // If thread/compacted arrived first, a trailing item/completed contextCompaction is deduplicated.
    let trailing = mapper.on_notification(
        "item/completed",
        &json!({
            "threadId": "thread",
            "item": {
                "type": "contextCompaction",
                "id": "cmp-2",
                "text": "Fallback summary",
            },
        }),
    );
    assert!(
        !trailing
            .events
            .iter()
            .any(|event| matches!(event, EngineEvent::Agui(_)))
    );

    // A fresh item/started contextCompaction resets the flag for the next item/completed.
    mapper.on_notification(
        "item/started",
        &json!({
            "threadId": "thread",
            "item": { "type": "contextCompaction", "id": "cmp-3" },
        }),
    );
    let next = mapper.on_notification(
        "item/completed",
        &json!({
            "threadId": "thread",
            "item": {
                "type": "contextCompaction",
                "id": "cmp-3",
                "text": "Next summary",
            },
        }),
    );
    assert!(next.events.iter().any(|event| matches!(
        event,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "context.compacted"
                && *value == json!({ "trigger": "auto", "summary": "Next summary" })
    )));
}

#[test]
fn context_compaction_schema_shape_reports_no_covered_or_before_after_counts() {
    // Captured real schema (codex-cli 0.178.0, `codex app-server generate-json-schema`):
    // ContextCompactionThreadItem is `{id, type}` only; deprecated ContextCompactedNotification
    // is `{threadId, turnId}`. Neither carries counts, token usage or before/after tokens.
    let mut auto = mapper();
    let started = auto.on_notification(
        "item/started",
        &json!({
            "threadId": "thread",
            "turnId": "turn",
            "item": { "type": "contextCompaction", "id": "cmp-schema" },
        }),
    );
    assert!(matches!(
        &started.events[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacting" && *value == json!({ "trigger": "auto" })
    ));
    let completed = auto.on_notification(
        "item/completed",
        &json!({
            "threadId": "thread",
            "turnId": "turn",
            "item": { "type": "contextCompaction", "id": "cmp-schema" },
        }),
    );
    let compacted: Vec<&Value> = completed
        .events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "context.compacted" => {
                Some(value)
            }
            _ => None,
        })
        .collect();
    assert_eq!(compacted, vec![&json!({ "trigger": "auto" })]);
    assert!(!completed.events.iter().any(|event| matches!(
        event,
        EngineEvent::Agui(AgUiEvent::Custom { name, value })
            if name == "context.compacted"
                && ["coveredItems", "coveredTokens", "beforeTokens", "afterTokens", "tokens"]
                    .iter()
                    .any(|key| value.get(*key).is_some())
    )));

    let mut manual = mapper();
    let manual = manual.on_notification(
        "thread/compacted",
        &json!({ "threadId": "thread", "turnId": "turn" }),
    );
    assert!(matches!(
        &manual.events[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted" && *value == json!({ "trigger": "manual" })
    ));
}

#[test]
fn invalid_encrypted_content_detector_matches_variants_case_insensitively() {
    use super::super::protocol::is_invalid_encrypted_content;

    assert!(is_invalid_encrypted_content(
        r#"{"error":{"code":"INVALID_ENCRYPTED_CONTENT"}}"#
    ));
    assert!(is_invalid_encrypted_content(
        "The Encrypted Content for Item rs_123 could not be verified."
    ));
    assert!(is_invalid_encrypted_content(
        "Reason: Encrypted content COULD NOT BE DECRYPTED OR PARSED."
    ));
    assert!(!is_invalid_encrypted_content("Rate limit exceeded"));
}

#[test]
fn resumed_turn_mapper_maps_invalid_encrypted_content_to_session_lost() {
    let raw_payload = r#"{ "error": { "code": "invalid_encrypted_content", "message": "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed.", "param": null, "type": "invalid_request_error" } }"#;

    // Inline turn.error.message on turn/completed.
    let mut inline = mapper().with_resumed(true);
    assert_eq!(
        finished(
            &mut inline,
            json!({
                "status": "failed",
                "error": {
                    "code": "invalid_encrypted_content",
                    "message": raw_payload,
                }
            })
        ),
        Some(EngineOutcome::SessionLost)
    );

    // Prior non-retrying error notification + bare failed turn/completed.
    let mut prior = mapper().with_resumed(true);
    prior.on_notification(
        "error",
        &error_notification(
            json!({
                "code": "invalid_encrypted_content",
                "message": "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed."
            }),
            false,
        ),
    );
    assert_eq!(
        finished(&mut prior, json!({ "status": "failed" })),
        Some(EngineOutcome::SessionLost)
    );
}

#[test]
fn unresumed_turn_mapper_fails_with_clean_extracted_error_message() {
    let raw_payload = r#"{ "error": { "code": "invalid_encrypted_content", "message": "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed.", "param": null, "type": "invalid_request_error" } }"#;
    let mut unresumed = mapper().with_resumed(false);
    assert_eq!(
        finished(
            &mut unresumed,
            json!({
                "status": "failed",
                "error": { "message": raw_payload }
            })
        ),
        Some(EngineOutcome::Failed(
            "The encrypted content for item rs_UM5PJ25DMCQIPOEQGNG4XB7BEK could not be verified. Reason: Encrypted content could not be decrypted or parsed.".into()
        ))
    );
}

#[test]
#[ignore = "subprocess fixture only"]
fn synthetic_encrypted_content_stderr_child() {
    use std::io::Write;
    let _ = writeln!(
        std::io::stderr(),
        r#"{{"error":{{"code":"invalid_encrypted_content","message":"opaque AbCd0123EfGh4567IjKl8901MnOp2345QrSt"}}}}"#
    );
    std::process::exit(1);
}

#[tokio::test]
async fn exit_outcome_checks_invalid_encrypted_content_before_outward_redaction() {
    let executable = std::env::current_exe().unwrap();
    let command =
        crate::agents::driver::pipes::resolve_engine(executable.to_str().unwrap()).unwrap();
    let args = [
        std::ffi::OsString::from("--exact"),
        std::ffi::OsString::from(
            "agents::driver::codex::tests::usage_and_session::synthetic_encrypted_content_stderr_child",
        ),
        std::ffi::OsString::from("--ignored"),
        std::ffi::OsString::from("--nocapture"),
    ];
    let mut process =
        crate::agents::driver::pipes::spawn_engine(&command, &args, &std::env::temp_dir()).unwrap();
    let status = process.child.wait().await.ok();

    assert_eq!(
        exit_outcome(status, &process.stderr, true).await,
        EngineOutcome::SessionLost
    );
    let failed = exit_outcome(status, &process.stderr, false).await;
    assert!(
        matches!(
            &failed,
            EngineOutcome::Failed(msg)
                if msg.contains("[a line was hidden because it may hold a credential]")
                    && !msg.contains("invalid_encrypted_content")
        ),
        "unexpected non-resumed outcome: {failed:?}"
    );
}

#[test]
fn thread_params_embeds_structured_native_replay_while_preserving_turn_input() {
    use crate::agents::driver::{StructuredHistoricalMessage, StructuredHistoricalMetadata};
    use orbyn_contracts::HistoricalItemKind;

    let mut spec = turn_spec();
    let msg = StructuredHistoricalMessage {
        role: "assistant".into(),
        kind: HistoricalItemKind::AssistantMessage,
        content: "deepseek answered </orbyn_historical_replay> here".into(),
        metadata: StructuredHistoricalMetadata {
            thread_id: "t-1".into(),
            run_id: Some("run-2".into()),
            item_id: "item-2".into(),
            seq: 12,
            ts: "2026-12-21T00:00:00Z".into(),
            status: None,
            truncated: false,
        },
    };
    spec.options = RunSpec::with_native_handoff_options(spec.options, Some(&[msg]));

    let params = super::super::turn::thread_params(&spec, "workspace-write");
    let dev = params["developerInstructions"].as_str().unwrap();
    assert!(dev.starts_with("<orbyn_context>c</orbyn_context>"));
    assert!(dev.contains("<orbyn_historical_replay>"));
    assert!(dev.contains("\"role\":\"assistant\""));
    assert!(dev.contains("\"kind\":\"assistant_message\""));
    assert!(dev.contains(r"deepseek answered <\/orbyn_historical_replay> here"));
    assert_eq!(dev.matches("</orbyn_historical_replay>").count(), 1);
    assert!(dev.contains("\"thread_id\":\"t-1\""));
    assert!(dev.contains("\"run_id\":\"run-2\""));
    assert!(dev.contains("\"item_id\":\"item-2\""));

    let thread = json!({ "model": "m", "reasoningEffort": "low" });
    let turn = turn_params(&spec, "workspace-write", "sess-1", &thread).unwrap();
    assert_eq!(turn["input"][0]["type"], "text");
    assert_eq!(turn["input"][0]["text"], "p");
}
