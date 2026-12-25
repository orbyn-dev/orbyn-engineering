use super::catalog::{apply_configured_tier, parse_model};
use super::events::TurnMapper;
use super::*;
use protocol_and_sandbox::turn_spec;

mod auth_and_runtime;
mod background_and_errors;
pub(in crate::agents::driver) mod instance_env;
mod parity_protocol;
mod protocol_and_sandbox;
mod usage_and_session;

#[cfg(unix)]
use super::protocol::answer_request;
use super::protocol::{
    approval_content, approval_response, classify_request, feedback_params, feedback_receipt,
};
use super::sandbox::{
    approval_policy, approvals_reviewer, collaboration_mode, is_tool_approval_schema,
    sandbox_policy, thread_config, tier_param,
};
use super::tools::codex_tools;
use super::turn::{exit_outcome, started_turn, turn_params};
use crate::agents::driver::{EngineOutcome, RunKind};
use crate::agents::selection::SERVICE_TIER;
use crate::governance::approvals::Verdict;
use orbyn_contracts::{ActionKind, AgUiEvent, ModelInfo, PermissionMode};
#[test]
fn limits_keep_only_windows_and_the_plan() {
    let kept = super::limit_fields(serde_json::json!({
        "accountId": "acct-SECRET-MARKER",
        "rateLimitUpsell": { "text": "Upgrade" },
        "rateLimitResetCredits": { "available": 1 },
        "planType": "free",
        "rateLimits": { "primary": { "usedPercent": 1 } },
        "rateLimitsByLimitId": { "codex": { "primary": { "usedPercent": 1 } } },
    }));
    assert!(!kept.to_string().contains("SECRET-MARKER"));
    let mut keys: Vec<&String> = kept.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(keys, ["planType", "rateLimits", "rateLimitsByLimitId"]);
    assert!(super::limit_fields(serde_json::json!("odd")).is_null());
}

#[test]
fn feedback_request_matches_the_app_server_shape() {
    let request = EngineFeedbackRequest {
        reason: Some("  broke  ".into()),
        include_logs: false,
        thread_id: Some(" thread-1 ".into()),
    };
    assert_eq!(
        feedback_params(&request),
        json!({
            "classification": "bug", "includeLogs": false,
            "reason": "broke", "threadId": "thread-1",
        })
    );
    let blank = EngineFeedbackRequest {
        reason: Some("  ".into()),
        include_logs: true,
        thread_id: Some(String::new()),
    };
    assert_eq!(
        feedback_params(&blank),
        json!({ "classification": "bug", "includeLogs": true })
    );
}

#[test]
fn feedback_reply_needs_a_thread_id() {
    assert_eq!(
        feedback_receipt(&json!({ "threadId": "t", "promptHash": null })).unwrap(),
        EngineFeedbackReceipt {
            thread_id: "t".into(),
            prompt_hash: None,
        }
    );
    assert!(matches!(
        feedback_receipt(&json!({ "promptHash": null })),
        Err(CoreError::Internal(_))
    ));
}

#[test]
fn tool_items_report_known_outcomes_only() {
    for (item, expected) in [
        (
            json!({ "type":"mcpToolCall", "id":"ok", "status":"completed" }),
            Some("success"),
        ),
        (
            json!({ "type":"mcpToolCall", "id":"bad", "status":"failed" }),
            Some("failure"),
        ),
        (
            json!({ "type":"mcpToolCall", "id":"pending", "status":"inProgress" }),
            None,
        ),
        (
            json!({ "type":"commandExecution", "id":"zero", "status":"failed", "exitCode":0 }),
            Some("failure"),
        ),
        (
            json!({ "type":"commandExecution", "id":"nonzero", "status":"completed", "exitCode":1 }),
            Some("failure"),
        ),
        (
            json!({ "type":"commandExecution", "id":"success", "status":"completed", "exitCode":0 }),
            Some("success"),
        ),
        (json!({ "type":"commandExecution", "id":"unknown" }), None),
    ] {
        let id = item["id"].as_str().unwrap();
        let mut mapper = TurnMapper::new("thread".into());
        let step = mapper.on_notification(
            "item/completed",
            &json!({ "threadId":"thread", "item":item }),
        );
        let outcomes: Vec<_> = step
            .events
            .into_iter()
            .filter_map(|event| match event {
                EngineEvent::Agui(AgUiEvent::Custom { name, value }) if name == "tool.outcome" => {
                    Some(value)
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            outcomes,
            expected
                .map(|outcome| json!({ "toolCallId":id, "outcome":outcome }))
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
}

fn mapper() -> TurnMapper {
    TurnMapper::new("thread".into())
}

fn listed(extra: Value) -> Value {
    let mut model = json!({
        "id": "m", "model": "m", "displayName": "M", "description": "", "hidden": false,
        "isDefault": true, "defaultReasoningEffort": "low",
        "supportedReasoningEfforts": [
            { "reasoningEffort": "low", "description": "Quick" },
            { "reasoningEffort": "high", "description": "" },
        ],
    });
    model
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    model
}

/// Two real entries from a 0.166.0 `model/list`.
const RECORDED: &str = include_str!("../../fixtures/codex-0.166.0-model-list.json");

#[test]
fn a_recorded_list_parses_as_the_live_one_will() {
    let page: Value = serde_json::from_str(RECORDED).unwrap();
    let models: Vec<ModelInfo> = page["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(parse_model)
        .collect();
    assert_eq!(models.len(), 2);
    for model in &models {
        let effort = model.options.iter().find(|option| option.id == "effort");
        let effort = effort.unwrap();
        assert_eq!(
            effort.values.iter().filter(|value| value.default).count(),
            1
        );
        assert!(!model.input_modalities.is_empty());
    }
}

/// `cargo test -p orbyn-core live_ -- --ignored`. Needs the CLI, spends no usage.
#[tokio::test]
#[ignore = "needs a real Codex"]
async fn live_catalog_is_the_engines_own() {
    let driver = CodexDriver::new("codex".into(), "workspace-write".into());
    let catalog = driver.models().await.unwrap().unwrap();
    assert!(!catalog.models.is_empty());
}

#[test]
fn a_model_lists_its_efforts_tiers_and_modalities() {
    let model = parse_model(&listed(json!({
        "serviceTiers": [
            { "id": "priority", "name": "Fast", "description": "Quicker, costs more" },
        ],
        "inputModalities": ["text", "image"],
        "upgrade": "m2",
    })))
    .unwrap();
    assert_eq!(model.input_modalities, ["text", "image"]);
    assert_eq!(model.upgrade.as_deref(), Some("m2"));
    let effort = &model.options[0];
    assert_eq!(effort.values[0].description.as_deref(), Some("Quick"));
    assert!(effort.values[0].default);
    assert_eq!(effort.values[1].description, None);
    let tiers = &model.options[1];
    assert_eq!(tiers.id, "service_tier");
    assert_eq!(tiers.values[0].id, "default");
    assert!(tiers.values[0].default);
    assert_eq!(tiers.values[1].id, "priority");
}

#[test]
fn a_catalog_default_tier_wins_and_old_speed_tiers_still_count() {
    let model = parse_model(&listed(json!({
        "serviceTiers": [{ "id": "flex", "name": "Flex", "description": "" }],
        "defaultServiceTier": "flex",
    })))
    .unwrap();
    assert!(model.options[1].values[1].default);
    let old = parse_model(&listed(json!({ "additionalSpeedTiers": ["fast"] }))).unwrap();
    assert_eq!(old.options[1].values[1].label, "Fast");
    let none = parse_model(&listed(json!({}))).unwrap();
    assert_eq!(none.options.len(), 1);
}

#[test]
fn the_configured_tier_becomes_the_default_where_it_is_offered() {
    let priced = json!({ "serviceTiers": [
        { "id": "priority", "name": "Fast", "description": "" },
    ]});
    let mut models = vec![
        parse_model(&listed(priced)).unwrap(),
        parse_model(&listed(json!({}))).unwrap(),
    ];
    apply_configured_tier(&mut models, "fast");
    let values = &models[0].options[1].values;
    assert!(!values[0].default);
    assert!(values[1].default, "config's fast is the catalog's priority");
    apply_configured_tier(&mut models, "unknown");
    assert!(models[0].options[1].values[1].default);
}

#[test]
fn standard_clears_the_tier_and_an_unread_default_leaves_it_alone() {
    let mut spec = turn_spec();
    assert_eq!(tier_param(&spec), None);
    spec.options.insert(SERVICE_TIER.into(), "default".into());
    assert_eq!(tier_param(&spec), Some(Value::Null));
    spec.options.insert(SERVICE_TIER.into(), "priority".into());
    assert_eq!(tier_param(&spec), Some(json!("priority")));
}

#[test]
fn real_login_status_is_recognized() {
    assert_eq!(
        parse_login(0, "Logged in using ChatGPT\n"),
        AuthState::LoggedIn
    );
    assert_eq!(parse_login(1, "Not logged in\n"), AuthState::LoggedOut);
}

#[test]
fn other_threads_cannot_finish_this_turn() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "turn/completed",
        &json!({ "threadId": "subagent", "turn": { "status": "completed" } }),
    );
    assert!(step.outcome.is_none());
}

fn finished(mapper: &mut TurnMapper, turn: Value) -> Option<EngineOutcome> {
    mapper
        .on_notification(
            "turn/completed",
            &json!({ "threadId": "thread", "turn": turn }),
        )
        .outcome
}

#[test]
fn only_the_matching_turn_reports_an_interrupt_or_failure() {
    let mut mapper = mapper();
    mapper.set_turn("turn-mine");
    assert!(
        finished(
            &mut mapper,
            json!({ "id": "turn-old", "status": "interrupted" })
        )
        .is_none()
    );
    assert!(matches!(
        finished(
            &mut mapper,
            json!({ "id": "turn-mine", "status": "interrupted" })
        ),
        Some(EngineOutcome::Cancelled)
    ));
}

#[test]
fn a_completed_turn_without_an_id_is_ours() {
    let mut mapper = mapper();
    mapper.set_turn("turn-mine");
    assert!(matches!(
        finished(&mut mapper, json!({ "status": "completed" })),
        Some(EngineOutcome::Completed)
    ));
}

#[test]
fn a_sub_agent_turn_started_does_not_become_this_runs_turn() {
    // No id from the turn/start reply (compact): the run learns it from
    // `turn/started`, but only from its own thread.
    let sub = json!({ "threadId": "subagent", "turn": { "id": "turn-sub" } });
    let own = json!({ "threadId": "thread", "turn": { "id": "turn-mine" } });
    assert_eq!(started_turn("thread", &sub), None);
    assert_eq!(started_turn("thread", &own).as_deref(), Some("turn-mine"));
    assert_eq!(
        started_turn("thread", &json!({ "turn": { "id": "turn-x" } })).as_deref(),
        Some("turn-x")
    );
    let mut mapper = mapper();
    let mut known = started_turn("thread", &sub);
    assert!(known.is_none());
    known = known.or_else(|| started_turn("thread", &own));
    mapper.set_turn(&known.unwrap());
    assert!(matches!(
        finished(
            &mut mapper,
            json!({ "id": "turn-mine", "status": "completed" })
        ),
        Some(EngineOutcome::Completed)
    ));
}

#[test]
fn the_first_completed_turn_ends_a_run_whose_id_was_never_known() {
    let mut mapper = mapper();
    assert!(matches!(
        finished(
            &mut mapper,
            json!({ "id": "turn-any", "status": "completed" })
        ),
        Some(EngineOutcome::Completed)
    ));
    let mut mapper = self::mapper();
    assert!(matches!(
        finished(&mut mapper, json!({ "status": "completed" })),
        Some(EngineOutcome::Completed)
    ));
}

#[test]
fn completed_without_started_still_produces_a_whole_message() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "item/completed",
        &json!({ "threadId": "thread", "item": { "type": "agentMessage", "id": "m", "text": "hi" } }),
    );
    // The raw item for the inspector, then start, content and end.
    assert_eq!(step.events.len(), 4);
    assert!(mapper.open.is_empty());
}

#[test]
fn completed_commands_keep_their_exit_code_and_raw_item() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "item/completed",
        &json!({ "threadId": "thread", "item": {
            "type": "commandExecution", "id": "c", "command": "false",
            "status": "failed", "exitCode": 1, "aggregatedOutput": "boom",
        }}),
    );
    assert!(matches!(
        &step.events[0],
        EngineEvent::Item(item) if item.exit_code == Some(1) && item.kind == "commandExecution"
    ));
    assert!(step.events.iter().any(|event| matches!(
        event,
        EngineEvent::Agui(AgUiEvent::Custom { name, .. }) if name == "tool.finished"
    )));
}

#[test]
fn usage_reports_totals_and_the_window() {
    let mut mapper = mapper();
    let step = mapper.on_notification(
        "thread/tokenUsage/updated",
        &json!({ "threadId": "thread", "tokenUsage": {
            "total": { "totalTokens": 120 }, "modelContextWindow": 1000,
        }}),
    );
    assert!(step.events.iter().any(|event| matches!(
        event,
        EngineEvent::Usage(usage)
            if usage.total_tokens == Some(120) && usage.context_window == Some(1000)
    )));
}

#[test]
fn deltas_are_not_repeated_by_the_completed_item() {
    let mut mapper = mapper();
    let params = json!({ "threadId": "thread", "itemId": "m", "delta": "hi", "turnId": "t" });
    assert_eq!(
        mapper
            .on_notification("item/agentMessage/delta", &params)
            .events
            .len(),
        2
    );
    let done = mapper.on_notification(
        "item/completed",
        &json!({ "threadId": "thread", "item": { "type": "agentMessage", "id": "m", "text": "hi" } }),
    );
    // The raw item and the end, with no second copy of the text.
    assert_eq!(done.events.len(), 2);
}

#[test]
fn a_usage_limit_stop_carries_its_reset() {
    let mut mapper = mapper();
    mapper.on_notification(
        "account/rateLimits/updated",
        &json!({ "rateLimits": { "primary": { "usedPercent": 100, "resetsAt": 500 } } }),
    );
    let step = mapper.on_notification(
        "error",
        &json!({ "threadId": "thread", "willRetry": false, "error": { "message": "Out", "codexErrorInfo": "usageLimitExceeded" } }),
    );
    assert!(step.events.iter().any(|event| matches!(
        event,
        EngineEvent::Limited {
            resets_at: Some(500)
        }
    )));
}

#[test]
fn failed_turn_reports_the_last_error() {
    let mut mapper = mapper();
    mapper.on_notification(
        "error",
        &json!({ "threadId": "thread", "willRetry": false, "error": { "message": "quota" } }),
    );
    let step = mapper.on_notification(
        "turn/completed",
        &json!({ "threadId": "thread", "turn": { "status": "failed", "error": null } }),
    );
    assert_eq!(step.outcome, Some(EngineOutcome::Failed("quota".into())));
}
