use super::types::LivePillApprovalDecision;
use super::*;

#[test]
fn positions_pill_near_top_center_of_active_monitor() {
    let monitor = LogicalBounds {
        x: 100.0,
        y: 20.0,
        width: 1440.0,
        height: 900.0,
    };
    let (w, h) = preset_size_for_mode(LivePillMode::Ready);
    let (x, y) = top_center_position_in_bounds(monitor, w, h);
    assert_eq!(x, 100.0 + (1440.0 - w) / 2.0);
    assert_eq!(y, 20.0 + TOP_MARGIN_PX);
}

#[test]
fn clamps_invalid_and_extreme_bounds_cleanly() {
    assert_eq!(clamp_pill_size(50.0, 10.0), (MIN_WIDTH, MIN_HEIGHT));
    assert_eq!(clamp_pill_size(2000.0, 999.0), (MAX_WIDTH, MAX_HEIGHT));
    assert_eq!(
        clamp_pill_size(f64::NAN, f64::INFINITY),
        preset_size_for_mode(LivePillMode::Ready)
    );
}

#[test]
fn recenters_horizontally_when_expanding_and_collapsing() {
    let monitor = LogicalBounds {
        x: 0.0,
        y: 0.0,
        width: 1440.0,
        height: 900.0,
    };
    let (ready_w, _) = preset_size_for_mode(LivePillMode::Ready);
    let (approval_w, _) = preset_size_for_mode(LivePillMode::Approval);
    let start_x = (1440.0 - ready_w) / 2.0;
    let expanded_x = recenter_horizontal_for_resize(start_x, ready_w, approval_w, monitor);
    assert!(((expanded_x + approval_w / 2.0) - (start_x + ready_w / 2.0)).abs() < 0.001);

    // Near right edge clamps within monitor margins.
    let clamped_x = recenter_horizontal_for_resize(1300.0, ready_w, approval_w, monitor);
    assert!(clamped_x + approval_w <= monitor.width - EDGE_MARGIN_PX + 0.001);
}

#[test]
fn live_pill_capability_grants_strictly_minimal_permissions_without_event_emit() {
    let cap: serde_json::Value =
        serde_json::from_str(include_str!("../../capabilities/live-pill.json")).unwrap();
    assert_eq!(cap["identifier"], "live-pill");
    assert_eq!(cap["windows"], serde_json::json!(["live-pill"]));
    assert_eq!(cap["local"], serde_json::json!(true));
    assert!(cap.get("remote").is_none());
    let mut granted: Vec<_> = cap["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap())
        .collect();
    granted.sort();
    let expected: Vec<&str> = "\
        allow-computer-safety-panic-stop allow-computer-safety-status allow-computer-safety-stop \
        allow-live-pill-action allow-live-pill-hide allow-live-pill-set-bounds allow-live-pill-state \
        core:event:allow-listen core:event:allow-unlisten core:window:allow-start-dragging"
        .split_whitespace()
        .collect();
    assert_eq!(granted, expected);
    assert!(!granted.contains(&"core:event:default"));
    assert!(!granted.iter().any(|p| p.contains("allow-voice")));
    assert!(!granted.contains(&"allow-live-pill-show"));
    assert!(!granted.contains(&"allow-live-pill-toggle"));
}

#[test]
fn typed_live_pill_action_and_sync_payloads_roundtrip() {
    let raw = r#"{"kind":"approval_decide","approvalId":"appr-1","decision":"allow_once","appId":"terminal","bundleOrAumid":"com.apple.Terminal","displayName":"Terminal"}"#;
    let parsed: LivePillAction = serde_json::from_str(raw).expect("valid approval action");
    assert_eq!(
        parsed,
        LivePillAction::ApprovalDecide {
            approval_id: "appr-1".to_owned(),
            decision: LivePillApprovalDecision::AllowOnce,
            app_id: Some("terminal".to_owned()),
            bundle_or_aumid: Some("com.apple.Terminal".to_owned()),
            display_name: Some("Terminal".to_owned()),
        }
    );

    let sync_raw = r#"{"mode":"voice","voicePhase":"listening","voiceMuted":false,"voiceElapsedSec":4,"pendingApproval":null,"decisionError":null}"#;
    let sync: LivePillSyncPayload = serde_json::from_str(sync_raw).expect("valid sync payload");
    assert_eq!(sync.mode, Some(LivePillMode::Voice));
    assert_eq!(sync.voice_elapsed_sec, Some(4));
    assert_eq!(sync.pending_approval, Some(None));
    assert_eq!(sync.decision_error, Some(None));
    let reencoded = serde_json::to_value(&sync).expect("serialize sync");
    assert_eq!(
        reencoded.get("pendingApproval"),
        Some(&serde_json::Value::Null)
    );
    assert_eq!(
        reencoded.get("decisionError"),
        Some(&serde_json::Value::Null)
    );
    assert!(reencoded.get("pauseReason").is_none());
}

#[test]
fn live_pill_origin_callers_are_strictly_scoped() {
    use crate::desktop_origin::{
        application, is_live_pill_caller, is_live_pill_only_caller, startup,
    };
    let service = url::Url::parse("http://127.0.0.1:30001/?token=test").unwrap();
    let WebviewUrl::App(path) = live_pill_target_url() else {
        panic!("expected a bundled live pill");
    };
    let pill_url = application(&service).join(path.to_str().unwrap()).unwrap();
    assert_eq!(pill_url.fragment(), Some("/live-pill"));
    assert!(is_live_pill_caller("main", &pill_url));
    assert!(is_live_pill_caller("live-pill", &pill_url));
    assert!(is_live_pill_only_caller("live-pill", &pill_url));
    assert!(!is_live_pill_only_caller("main", &pill_url));
    assert!(!is_live_pill_caller("preview-t1", &pill_url));
    assert!(!is_live_pill_caller("menubar", &pill_url));
    assert!(!is_live_pill_caller("live-pill", &startup()));
    assert!(!is_live_pill_only_caller("live-pill", &startup()));
}

#[test]
fn keyboard_focus_state_avoids_flicker_and_restores_saved_target_without_hijacking() {
    let mut focus = KeyboardFocusState::default();
    assert!(!focus.is_focused());
    assert_eq!(
        focus.action_for_show(None),
        ShowFocusAction::KeepNonActivating
    );
    assert!(!focus.should_skip_non_activating_config(ShowFocusAction::ActivateKeyboardFocus));

    assert!(focus.enter(Some(0x1234), true));
    assert!(!focus.enter(Some(0x9999), false));
    assert!(focus.should_skip_non_activating_config(ShowFocusAction::ActivateKeyboardFocus));
    assert!(focus.should_skip_non_activating_config(ShowFocusAction::KeepKeyboardFocus));
    assert!(!focus.should_skip_non_activating_config(ShowFocusAction::RestoreNonActivating));
    assert_eq!(
        focus.action_for_show(Some(false)),
        ShowFocusAction::RestoreNonActivating
    );

    // Leaving returns saved target + non_activating flag; non-Windows None never hijacks to main.
    assert_eq!(focus.leave(), (true, Some(0x1234), true));
    assert_eq!(focus.leave(), (false, None, false));
    assert_eq!(resolve_restore_target(true, true, None), None);
    assert_eq!(resolve_restore_target(true, false, Some(0x1234)), None);
    assert_eq!(resolve_restore_target(false, true, Some(0x1234)), None);
    assert_eq!(
        resolve_restore_target(true, true, Some(0x1234)),
        Some(0x1234)
    );
}

#[test]
fn focus_release_policy_keeps_dock_in_app_on_main_and_restores_on_escape_or_decision() {
    let default_opts: LivePillShowOptions =
        serde_json::from_str(r#"{"mode":"approval"}"#).expect("valid show options");
    assert_eq!(default_opts.focus, None);
    let focused_opts: LivePillShowOptions =
        serde_json::from_str(r#"{"mode":"approval","focus":true}"#).expect("valid focus options");
    assert_eq!(focused_opts.focus, Some(true));
    let release_action: LivePillAction =
        serde_json::from_str(r#"{"kind":"release_focus"}"#).expect("release_focus action");
    assert_eq!(release_action, LivePillAction::ReleaseFocus);

    assert_eq!(
        focus_release_for_action(&LivePillAction::DockInApp),
        FocusRelease::ReleaseWithoutRestore
    );
    assert_eq!(
        focus_release_for_action(&LivePillAction::ReleaseFocus),
        FocusRelease::ReleaseAndRestorePrevious
    );
    assert_eq!(
        focus_release_for_action(&LivePillAction::Dismiss),
        FocusRelease::ReleaseAndRestorePrevious
    );
    assert_eq!(
        focus_release_for_action(&LivePillAction::ComputerPanicStop),
        FocusRelease::ReleaseAndRestorePrevious
    );
    assert_eq!(
        focus_release_for_action(&LivePillAction::ApprovalDecide {
            approval_id: "appr-1".to_owned(),
            decision: LivePillApprovalDecision::Reject,
            app_id: None,
            bundle_or_aumid: None,
            display_name: None,
        }),
        FocusRelease::ReleaseAndRestorePrevious
    );
    assert_eq!(
        focus_release_for_action(&LivePillAction::VoiceToggleMute { muted: true }),
        FocusRelease::Keep
    );
}
