use orbyn_contracts::{AppConsentDecision, ComputerMode};
use serde_json::json;

use super::setup;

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
