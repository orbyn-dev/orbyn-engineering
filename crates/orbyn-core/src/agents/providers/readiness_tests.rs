use super::*;
use orbyn_contracts::{EngineTier, PermissionMode};
use serde_json::json;

fn status(change: serde_json::Value) -> EngineStatus {
    let base = json!({
        "id": "codex", "name": "Codex", "tier": "native",
        "capabilities": {
            "streaming": true, "approvals": true, "resume": true, "mcp": true,
            "sandbox": false, "managed": true, "skill_delivery": ["native_skill_root"],
            "steer": true, "fork": true, "revert": false,
            "permission_modes": PermissionMode::ALL,
        },
        "installed": true, "path": "/usr/local/bin/codex", "version": "0.166.0",
        "auth": "logged_in", "installer": "unknown", "latest": null,
        "support": "tested", "update_command": null, "manual_hint": null,
        "sign_in_command": null, "updating": false, "problem": null
    });
    let mut merged = base.as_object().unwrap().clone();
    if let Some(changes) = change.as_object() {
        for (key, value) in changes {
            merged.insert(key.clone(), value.clone());
        }
    }
    serde_json::from_value(serde_json::Value::Object(merged)).unwrap()
}

fn models(ids: &[&str]) -> EngineModels {
    serde_json::from_value(json!({
            "engine": "codex", "source": "engine",
            "models": ids.iter().map(|id| json!({ "id": id, "label": id, "description": null, "is_default": false, "custom": false, "options": [] })).collect::<Vec<_>>(),
            "error": null, "checked_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap()
}

fn step(record: &ProviderReadiness, wanted: ReadinessStep) -> &ReadinessStage {
    record
        .stages
        .iter()
        .find(|stage| stage.step == wanted)
        .unwrap()
}

#[test]
fn all_stages_ready_when_the_engine_answers_probes() {
    let record = provider_readiness_with(
        &status(json!({})),
        Some(&models(&["gpt-5"])),
        Some(true),
        0,
        "local",
        "2026-12-16T00:00:00Z",
    );
    assert_eq!(record.first_failing_step, None);
    assert!(record.actions.is_empty());
    assert_eq!(record.evidence, ReadinessEvidence::Live);
    assert!(record.role_capabilities.follow_up);
    assert!(record.role_capabilities.steer);
    assert!(record.role_capabilities.stop);
    assert!(record.role_capabilities.resume);
    assert!(record.role_capabilities.skills);
    assert_eq!(record.runtime.source, RuntimeSource::External);
    assert!(record.key.starts_with("codex@local:external:0.166.0"));
    assert_eq!(record.stages.len(), 5);
    assert_eq!(record.last_good_at.as_deref(), Some("2026-12-16T00:00:00Z"));
}

#[test]
fn missing_runtime_is_the_first_failure_and_offers_locate_only_for_external() {
    let missing = status(json!({ "installed": false, "problem": "not found on PATH" }));
    let codex = provider_readiness_with(&missing, None, None, 0, "local", "t");
    assert_eq!(
        codex.first_failing_step,
        Some(ReadinessStep::RuntimeInstalled)
    );
    assert_eq!(
        codex.actions,
        vec![ReadinessAction::LocateExecutable, ReadinessAction::Recheck]
    );
    assert_eq!(
        step(&codex, ReadinessStep::RuntimeInstalled)
            .detail
            .as_deref(),
        Some("not found on PATH")
    );
    assert_eq!(
        step(&codex, ReadinessStep::RuntimeReachable).status,
        ReadinessStageStatus::NotChecked
    );

    let deepseek_missing =
        status(json!({ "id": "deepseek", "name": "DeepSeek", "installed": false }));
    let deepseek = provider_readiness_with(&deepseek_missing, None, None, 0, "local", "t");
    assert_eq!(deepseek.runtime.source, RuntimeSource::External);
    assert_eq!(
        deepseek.actions,
        vec![ReadinessAction::LocateExecutable, ReadinessAction::Recheck]
    );
    assert!(
        deepseek
            .actions
            .contains(&ReadinessAction::LocateExecutable)
    );
    assert_eq!(
        deepseek.last_good_at, None,
        "no good probe exists for a missing runtime"
    );
}

#[test]
fn auth_model_and_session_failures_name_the_first_step_and_its_actions() {
    let signed_out = status(json!({ "auth": "logged_out" }));
    let record = provider_readiness_with(
        &signed_out,
        Some(&models(&["gpt-5"])),
        Some(true),
        0,
        "local",
        "t",
    );
    assert_eq!(
        record.first_failing_step,
        Some(ReadinessStep::Authenticated)
    );
    assert_eq!(
        record.actions,
        vec![ReadinessAction::SignIn, ReadinessAction::Recheck]
    );
    assert_eq!(
        step(&record, ReadinessStep::ModelAvailable).status,
        ReadinessStageStatus::NotChecked
    );

    let unknown_auth = status(json!({ "auth": "unknown" }));
    let record = provider_readiness_with(
        &unknown_auth,
        Some(&models(&["gpt-5"])),
        None,
        0,
        "local",
        "t",
    );
    assert_eq!(
        record.first_failing_step,
        Some(ReadinessStep::Authenticated)
    );
    assert_eq!(
        step(&record, ReadinessStep::Authenticated).status,
        ReadinessStageStatus::Unknown
    );
    assert_eq!(
        record.actions,
        vec![ReadinessAction::SignIn, ReadinessAction::Recheck]
    );

    let no_models = status(json!({}));
    let empty = models(&[]);
    let record = provider_readiness_with(&no_models, Some(&empty), Some(true), 0, "local", "t");
    assert_eq!(
        record.first_failing_step,
        Some(ReadinessStep::ModelAvailable)
    );
    assert_eq!(
        record.actions,
        vec![ReadinessAction::RefreshModels, ReadinessAction::Recheck]
    );

    let failed_start = status(json!({
        "start_issue": { "kind": "failed", "message": "The agent refused to start.", "at": "2026-01-01T00:00:00Z" }
    }));
    let record = provider_readiness_with(
        &failed_start,
        Some(&models(&["gpt-5"])),
        Some(true),
        0,
        "local",
        "t",
    );
    assert_eq!(
        record.first_failing_step,
        Some(ReadinessStep::SessionStartable)
    );
    assert_eq!(record.actions, vec![ReadinessAction::Recheck]);
    assert_eq!(
        step(&record, ReadinessStep::SessionStartable).status,
        ReadinessStageStatus::Failed
    );
}

#[test]
fn session_start_is_unknown_without_a_probe_and_never_claimed() {
    let record = provider_readiness_with(
        &status(json!({})),
        Some(&models(&["gpt-5"])),
        None,
        0,
        "local",
        "t",
    );
    assert_eq!(
        record.first_failing_step,
        Some(ReadinessStep::SessionStartable)
    );
    assert_eq!(
        step(&record, ReadinessStep::SessionStartable).status,
        ReadinessStageStatus::Unknown
    );

    let stand_in = status(json!({}));
    let mut fallback = models(&["gpt-5"]);
    fallback.fallback = true;
    fallback.error = Some("offline".into());
    let record = provider_readiness_with(&stand_in, Some(&fallback), Some(true), 0, "local", "t");
    assert_eq!(
        record.first_failing_step,
        Some(ReadinessStep::ModelAvailable)
    );
    assert_eq!(record.evidence, ReadinessEvidence::Cached);
    assert_eq!(
        step(&record, ReadinessStep::ModelAvailable).status,
        ReadinessStageStatus::Unknown
    );
}

#[test]
fn one_probe_in_flight_and_late_account_answers_are_discarded() {
    let mut ledger = ReadinessLedger::default();
    assert_eq!(ledger.begin_probe("codex"), Some(0));
    assert_eq!(
        ledger.begin_probe("codex"),
        None,
        "a second view shares the in-flight probe"
    );
    let first = provider_readiness_with(
        &status(json!({})),
        Some(&models(&["gpt-5"])),
        Some(true),
        0,
        "local",
        "t1",
    );
    assert!(ledger.publish(first));
    assert!(!ledger.in_flight("codex"));
    assert_eq!(ledger.record("codex").unwrap().probed_at, "t1");

    let mut ledger = ReadinessLedger::default();
    assert_eq!(ledger.begin_probe("claude"), Some(0));
    let late = provider_readiness_with(
        &status(json!({ "id": "claude", "name": "Claude" })),
        Some(&models(&["m"])),
        Some(true),
        0,
        "local",
        "late",
    );
    assert_eq!(ledger.bump_generation("claude"), 1);
    assert!(
        !ledger.publish(late),
        "a late answer for the old account is discarded"
    );
    assert!(ledger.record("claude").is_none());
    assert!(
        !ledger.in_flight("claude"),
        "the old probe no longer holds the slot"
    );

    assert_eq!(ledger.begin_probe("claude"), Some(1));
    let current = provider_readiness_with(
        &status(json!({ "id": "claude", "name": "Claude" })),
        Some(&models(&["m"])),
        Some(true),
        1,
        "local",
        "current",
    );
    let old = provider_readiness_with(
        &status(json!({ "id": "claude", "name": "Claude" })),
        Some(&models(&["m"])),
        Some(true),
        0,
        "local",
        "old",
    );
    assert_ne!(current.key, old.key);
    assert!(ledger.publish(current));
    assert_eq!(ledger.record("claude").unwrap().generation, 1);
    assert_eq!(ledger.record("claude").unwrap().probed_at, "current");
}

#[test]
fn role_capabilities_follow_declared_engine_facts() {
    let caps = EngineCapabilities {
        streaming: true,
        resume: false,
        steer: false,
        skill_delivery: Vec::new(),
        ..Default::default()
    };
    let roles = role_capabilities(&caps);
    assert!(roles.follow_up && roles.stop);
    assert!(!roles.steer && !roles.resume && !roles.skills);
}

#[test]
fn engine_tier_is_read_from_the_status_contract() {
    assert_eq!(status(json!({})).tier, EngineTier::Native);
}

#[test]
fn acp_session_probe_counts_as_session_startable_only_from_a_good_model_list() {
    let acp = status(json!({ "id": "gemini", "name": "Gemini", "tier": "acp" }));
    let good = models(&["m"]);
    assert_eq!(session_started(&acp, Some(&good)), Some(true));
    let mut fallback = models(&["m"]);
    fallback.fallback = true;
    assert_eq!(session_started(&acp, Some(&fallback)), None);
    let no_models = models(&[]);
    assert_eq!(session_started(&acp, Some(&no_models)), None);
    let native = status(json!({}));
    assert_eq!(session_started(&native, Some(&good)), None);
}

#[test]
fn a_failed_recheck_keeps_the_last_good_probe_time() {
    let mut ledger = ReadinessLedger::default();
    assert_eq!(ledger.begin_probe("codex"), Some(0));
    let good = provider_readiness_with(
        &status(json!({})),
        Some(&models(&["gpt-5"])),
        Some(true),
        0,
        "local",
        "t1",
    );
    assert_eq!(good.last_good_at.as_deref(), Some("t1"));
    assert!(ledger.publish(good));

    // The next probe fails; the record shows the failure but keeps the last good time.
    assert_eq!(ledger.begin_probe("codex"), Some(0));
    let failed = provider_readiness_with(
        &status(json!({ "installed": false, "problem": "not found" })),
        None,
        None,
        0,
        "local",
        "t2",
    );
    assert_eq!(failed.last_good_at, None);
    assert!(ledger.publish(failed));
    let stored = ledger.record("codex").unwrap();
    assert_eq!(stored.probed_at, "t2");
    assert_eq!(stored.last_good_at.as_deref(), Some("t1"));

    // A later good probe moves it forward.
    assert_eq!(ledger.begin_probe("codex"), Some(0));
    let good_again = provider_readiness_with(
        &status(json!({})),
        Some(&models(&["gpt-5"])),
        Some(true),
        0,
        "local",
        "t3",
    );
    assert!(ledger.publish(good_again));
    assert_eq!(
        ledger.record("codex").unwrap().last_good_at.as_deref(),
        Some("t3")
    );
}

#[test]
fn mirrored_signed_out_start_issue_fails_authenticated_not_runtime_reachable() {
    let msg = crate::agents::driver::diagnostics::BUNDLED_DEEPSEEK_AUTH_MESSAGE;
    // Mirrors EngineManager::with_start_issue: problem carries the start_issue message.
    let deepseek = status(json!({
        "id": "deepseek",
        "name": "DeepSeek",
        "tier": "acp",
        "auth": "logged_out",
        "problem": msg,
        "start_issue": {
            "kind": "signed_out",
            "message": msg,
            "at": "2026-12-18T00:00:00Z"
        }
    }));
    let record = provider_readiness_with(&deepseek, None, None, 0, "local", "t");
    assert_eq!(record.runtime.source, RuntimeSource::External);
    assert_eq!(
        record.first_failing_step,
        Some(ReadinessStep::Authenticated)
    );
    assert_eq!(
        record.actions,
        vec![ReadinessAction::SignIn, ReadinessAction::Recheck]
    );
    let auth_stage = step(&record, ReadinessStep::Authenticated);
    assert_eq!(auth_stage.status, ReadinessStageStatus::Failed);
    assert_eq!(auth_stage.detail.as_deref(), Some(msg));
}

#[test]
fn readiness_ledger_invalidates_cached_record_when_start_issue_changes() {
    let mut ledger = ReadinessLedger::default();
    assert_eq!(ledger.begin_probe("deepseek"), Some(0));
    let ready_record = provider_readiness_with(
        &status(json!({ "id": "deepseek", "name": "DeepSeek", "tier": "acp" })),
        None,
        None,
        0,
        "local",
        "t1",
    );
    assert!(ledger.publish_with_issue(ready_record, None));
    assert!(ledger.fresh_record("deepseek", None).is_some());

    let issue = EngineStartIssue {
        kind: EngineStartIssueKind::SignedOut,
        message: crate::agents::driver::diagnostics::BUNDLED_DEEPSEEK_AUTH_MESSAGE.to_owned(),
        at: "2026-12-18T00:00:00Z".to_owned(),
    };
    assert!(
        ledger.fresh_record("deepseek", Some(&issue)).is_none(),
        "signed_out start_issue must invalidate cached Ready record"
    );

    assert_eq!(ledger.begin_probe("deepseek"), Some(0));
    let failed_record = provider_readiness_with(
        &status(
            json!({ "id": "deepseek", "name": "DeepSeek", "tier": "acp", "auth": "logged_out", "start_issue": issue }),
        ),
        None,
        None,
        0,
        "local",
        "t2",
    );
    assert!(ledger.publish_with_issue(failed_record, Some(issue.clone())));
    assert!(ledger.fresh_record("deepseek", Some(&issue)).is_some());
    assert!(
        ledger.fresh_record("deepseek", None).is_none(),
        "clearing start_issue must invalidate cached SignedOut record"
    );
}

#[test]
fn named_instance_populates_connection_and_includes_it_in_key() {
    let named = status(json!({
        "id": "work-codex",
        "name": "Work Codex",
        "instance_of": "codex",
    }));
    let record = provider_readiness_with(
        &named,
        Some(&models(&["gpt-5"])),
        Some(true),
        0,
        "local",
        "2026-12-18T00:00:00Z",
    );
    assert_eq!(record.profile.as_deref(), Some("work-codex"));
    assert_eq!(record.connection.as_deref(), Some("work-codex"));
    assert!(
        record.key.contains(":work-codex:work-codex:g0"),
        "expected connection in readiness key, got {}",
        record.key
    );

    let default_engine = provider_readiness_with(
        &status(json!({})),
        Some(&models(&["gpt-5"])),
        Some(true),
        0,
        "local",
        "2026-12-18T00:00:00Z",
    );
    assert_eq!(default_engine.connection, None);
}

#[test]
fn unknown_auth_allows_live_models_ready_but_never_stamps_last_good_at() {
    let unknown_auth = status(json!({ "auth": "unknown" }));
    let record = provider_readiness_with(
        &unknown_auth,
        Some(&models(&["gpt-5"])),
        None,
        0,
        "local",
        "2026-12-18T00:00:00Z",
    );
    assert_eq!(
        step(&record, ReadinessStep::Authenticated).status,
        ReadinessStageStatus::Unknown
    );
    assert_eq!(
        step(&record, ReadinessStep::ModelAvailable).status,
        ReadinessStageStatus::Ready,
        "live fetched models should report Ready even when auth is Unknown"
    );
    assert_eq!(
        record.first_failing_step,
        Some(ReadinessStep::Authenticated)
    );
    assert_eq!(
        record.last_good_at, None,
        "Unknown auth must not stamp last_good_at"
    );
}

#[path = "readiness_cancel_tests.rs"]
mod cancel_tests;
