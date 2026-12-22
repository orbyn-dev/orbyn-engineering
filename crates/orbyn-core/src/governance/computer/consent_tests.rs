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
async fn always_allow_auto_runs_routine_actions_and_prompts_for_risky_actions() {
    let h = setup(ComputerMode::Controlled, false);
    h.grant(
        "com.apple.Safari",
        "com.apple.Safari",
        AppConsentDecision::AlwaysAllow,
    );

    // Launch and safe navigation auto-execute under AlwaysAllow with zero approval cards.
    for (action, target, args) in [
        ("desktop.launch", "com.apple.Safari", json!({})),
        (
            "desktop.key",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "press_key", "key": "PageDown" }),
        ),
    ] {
        h.act(action, target, args)
            .await
            .unwrap_or_else(|e| panic!("expected {action} to auto-run: {e:?}"));
    }
    assert_eq!(h.calls(), 2);
    assert!(
        h.store
            .pending_for_thread(&h.scope.thread_id)
            .unwrap()
            .is_empty()
    );

    // Risky/clipboard/destructive actions and unverified text/Return inputs still prompt under AlwaysAllow.
    for (action, target, args) in [
        (
            "desktop.paste",
            "",
            json!({ "app_id": "com.apple.Safari", "text": "hello" }),
        ),
        ("desktop.close-app", "com.apple.Safari", json!({})),
        (
            "desktop.key",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "press_key", "key": "q", "modifiers": ["cmd"] }),
        ),
        (
            "desktop.key",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "type_text", "text": "unverified" }),
        ),
        (
            "desktop.key",
            "",
            json!({ "app_id": "com.apple.Safari", "kind": "press_key", "key": "Return" }),
        ),
    ] {
        let task = h.spawn(action, target, args);
        let pending = h.pending(1).await;
        h.gate
            .decide(&pending[0].id, true, false, "person")
            .unwrap();
        task.await.unwrap().unwrap();
    }
    assert_eq!(h.calls(), 7);
}

#[tokio::test]
async fn guide_only_and_controlled_read_only_tools_run_without_approval_cards() {
    // Guide-only with NO wildcard allow rule: full observe -> screenshot -> overlay flow runs cleanly.
    let guide = setup(ComputerMode::GuideOnly, false);
    for (action, target, args) in [
        ("desktop.list-apps", "", json!(null)),
        ("desktop.list-windows", "com.apple.Safari", json!(null)),
        ("desktop.list-displays", "", json!(null)),
        (
            "desktop.observe-window",
            "",
            json!({ "app_id": "com.apple.Safari" }),
        ),
        ("desktop.screenshot", "", json!({})),
        ("desktop.find", "", json!({ "target": "Search" })),
        ("desktop.wait", "", json!({ "ms": 0 })),
        ("desktop.status", "", json!(null)),
        (
            "overlay.annotate",
            "",
            json!({ "command": { "kind": "clear" } }),
        ),
        ("overlay.draw", "", json!({ "kind": "clear" })),
        ("overlay.clear", "", json!(null)),
        ("overlay.stop", "", json!(null)),
    ] {
        guide
            .act(action, target, args)
            .await
            .unwrap_or_else(|e| panic!("GuideOnly {action} should run without prompt: {e:?}"));
    }
    assert_eq!(guide.calls(), 12);
    assert!(
        guide
            .store
            .pending_for_thread(&guide.scope.thread_id)
            .unwrap()
            .is_empty()
    );

    // Explicit user Ask rule STILL prompts even for Guide-only read-only tools.
    let ask_rule = guide
        .store
        .add_rule(
            &CreatePolicyRule {
                effect: PolicyEffect::Ask,
                kind: ActionKind::Computer,
                pattern: "*".into(),
                engine: None,
                note: None,
            },
            "person",
        )
        .unwrap();
    let ask_task = guide.spawn("desktop.list-apps", "", json!(null));
    let pending = guide.pending(1).await;
    guide
        .gate
        .decide(&pending[0].id, true, false, "person")
        .unwrap();
    ask_task.await.unwrap().unwrap();
    guide.store.delete_rule(&ask_rule.id, "person").unwrap();

    // Controlled mode with NO wildcard allow rule: app-less & read-only tools auto-run,
    // while denied/protected apps are blocked and unconsented mutating actions still prompt.
    let ctrl = setup(ComputerMode::Controlled, false);
    ctrl.grant("notes", "com.apple.Notes", AppConsentDecision::Deny);
    for (action, target, args) in [
        ("desktop.list-apps", "", json!(null)),
        ("desktop.list-displays", "", json!(null)),
        ("desktop.screenshot", "", json!({})),
        (
            "desktop.observe-window",
            "",
            json!({ "app_id": "com.apple.Safari" }),
        ),
        ("desktop.wait", "", json!({ "ms": 0 })),
        ("overlay.clear", "", json!(null)),
    ] {
        ctrl.act(action, target, args)
            .await
            .unwrap_or_else(|e| panic!("Controlled read-only {action} should auto-run: {e:?}"));
    }
    assert_eq!(ctrl.calls(), 6);
    assert!(
        ctrl.store
            .pending_for_thread(&ctrl.scope.thread_id)
            .unwrap()
            .is_empty()
    );

    // Denied app is still blocked even for read-only observation.
    assert!(matches!(
        ctrl.act(
            "desktop.observe-window",
            "",
            json!({ "app_id": "com.apple.Notes" })
        )
        .await,
        Err(CoreError::PolicyDenied(_))
    ));
    // Protected app is still hard-blocked.
    assert!(matches!(
        ctrl.act(
            "desktop.observe-window",
            "",
            json!({ "app_id": "com.1password.1password" })
        )
        .await,
        Err(CoreError::PolicyDenied(_))
    ));
    // Mutating action on unconsented app STILL prompts for consent.
    let launch_task = ctrl.spawn("desktop.launch", "com.apple.Safari", json!({}));
    let pending = ctrl.pending(1).await;
    assert_eq!(pending[0].detail["app_id"], "com.apple.Safari");
    ctrl.gate
        .decide(&pending[0].id, false, false, "person")
        .unwrap();
    assert!(launch_task.await.unwrap().is_err());
}
