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
fn live_pill_is_never_persisted_as_main_window_and_uses_app_route() {
    assert_ne!(LIVE_PILL_WINDOW, "main");
    assert_eq!(LIVE_PILL_WINDOW, "live-pill");
    assert_eq!(
        live_pill_target_url(),
        WebviewUrl::App("index.html#/live-pill".into())
    );
}

#[test]
fn live_pill_capability_grants_strictly_minimal_permissions() {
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
        allow-live-pill-hide allow-live-pill-set-bounds allow-live-pill-show allow-live-pill-state \
        allow-live-pill-toggle allow-voice-cancel allow-voice-start allow-voice-status allow-voice-stop \
        core:event:default core:window:allow-start-dragging"
        .split_whitespace()
        .collect();
    assert_eq!(granted, expected);
}
