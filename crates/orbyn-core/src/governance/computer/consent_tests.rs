use orbyn_contracts::{
    ActionKind, AppConsentDecision, ComputerMode, CreatePolicyRule, PolicyEffect,
};
use serde_json::json;

use super::setup;
use crate::error::CoreError;

#[tokio::test]
async fn controlled_unconsented_app_reaches_consent_card_and_always_allow_skips_double_prompt() {
    use AppConsentDecision as D;
    // Supervised mode with NO wildcard allow policy rule — matches real user sessions.
    let h = setup(ComputerMode::Controlled, false);

    // 1. Unconsented app must NOT hard-deny before the approval gate; it must surface a
    //    pending approval so ComputerConsentCard can appear.
    let task = h.spawn(
        "desktop.pointer",
        "",
        json!({ "app_id": "com.apple.Safari", "kind": "click", "x": 100.0, "y": 100.0 }),
    );
    let pending = h.pending(1).await;
    let approval = &pending[0];
    assert_eq!(approval.detail["app_id"], "com.apple.Safari");

    // 2. Simulate ComputerConsentCard: persist AlwaysAllow grant BEFORE deciding approval.
    h.grant("com.apple.Safari", "com.apple.Safari", D::AlwaysAllow);
    h.gate.decide(&approval.id, true, true, "person").unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(h.calls(), 1);

    // 3. Subsequent non-sensitive action on the AlwaysAllow app executes immediately
    //    without opening a second approval prompt.
    h.act(
        "desktop.pointer",
        "",
        json!({ "app_id": "com.apple.Safari", "kind": "click", "x": 200.0, "y": 200.0 }),
    )
    .await
    .unwrap();
    assert_eq!(h.calls(), 2);
    assert!(
        h.store
            .pending_for_thread(&h.scope.thread_id)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn always_allow_respects_family_deny_rule_and_explicit_ask_rule() {
    let mut h = setup(ComputerMode::Controlled, false);
    // Use a distinct engine vs family to verify policy evaluation matches `scope.family`.
    h.scope.engine = "claude-sonnet".into();
    h.scope.family = "claude".into();
    h.grant(
        "com.apple.Safari",
        "com.apple.Safari",
        AppConsentDecision::AlwaysAllow,
    );

    // 1. Explicit user Ask rule scoped to `scope.family` must still prompt even with AlwaysAllow.
    let ask_rule = h
        .store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Ask,
                kind: ActionKind::Computer,
                pattern: "*".into(),
                engine: Some("claude".into()),
                note: None,
            },
            "person",
        )
        .unwrap();
    let task = h.spawn(
        "desktop.pointer",
        "",
        json!({ "app_id": "com.apple.Safari", "kind": "click", "x": 50.0, "y": 50.0 }),
    );
    let pending = h.pending(1).await;
    h.gate
        .decide(&pending[0].id, true, false, "person")
        .unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(h.calls(), 1);
    h.store.delete_rule(&ask_rule.id, "person").unwrap();

    // 2. Family-scoped Deny rule must deny even when AlwaysAllow is active.
    h.store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Deny,
                kind: ActionKind::Computer,
                pattern: "*".into(),
                engine: Some("claude".into()),
                note: None,
            },
            "person",
        )
        .unwrap();
    let denied = h
        .act(
            "desktop.pointer",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "click", "x": 50.0, "y": 50.0 }),
        )
        .await;
    assert!(matches!(denied, Err(CoreError::PolicyDenied(_))));
    assert_eq!(h.calls(), 1);
}

#[tokio::test]
async fn always_allow_still_prompts_for_sensitive_text_entry_actions() {
    let h = setup(ComputerMode::Controlled, false);
    h.grant(
        "com.apple.Safari",
        "com.apple.Safari",
        AppConsentDecision::AlwaysAllow,
    );

    for (action, args) in [
        (
            "desktop.paste",
            json!({ "app_id": "com.apple.Safari", "text": "hello" }),
        ),
        (
            "desktop.key",
            json!({ "app_id": "com.apple.Safari", "type": "type_text", "text": "hello" }),
        ),
        (
            "desktop.ax-action",
            json!({ "app_id": "com.apple.Safari", "action": "set_value", "text": "hello" }),
        ),
    ] {
        let task = h.spawn(action, "", args);
        let pending = h.pending(1).await;
        h.gate
            .decide(&pending[0].id, true, false, "person")
            .unwrap();
        task.await.unwrap().unwrap();
    }
    assert_eq!(h.calls(), 3);
}
