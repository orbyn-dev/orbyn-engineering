use super::*;
use serde_json::json;

#[test]
fn every_action_is_tagged_and_unknown_fields_are_refused() {
    for body in [
        json!({ "type": "screenshot" }),
        json!({ "type": "frame" }),
        json!({ "type": "tap", "x": 0.5, "y": 0.25 }),
        json!({
            "type": "swipe",
            "x1": 0.1,
            "y1": 0.2,
            "x2": 0.8,
            "y2": 0.9,
            "duration_ms": 300
        }),
        json!({ "type": "type_text", "text": "hello world\n" }),
        json!({ "type": "rotate", "value": "landscape_left" }),
        json!({ "type": "button", "value": "recents" }),
        json!({ "type": "power_off" }),
        json!({ "type": "fold" }),
        json!({ "type": "unfold" }),
        json!({ "type": "hinge", "angle": 90 }),
        json!({ "type": "hinge_preset", "preset": "half_open" }),
    ] {
        serde_json::from_value::<DeviceActionInput>(body).unwrap();
    }
    assert!(serde_json::from_value::<DeviceActionInput>(json!({ "type": "scroll" })).is_err());
    assert!(serde_json::from_value::<DeviceActionInput>(json!({ "type": "tap" })).is_err());
    for body in [
        json!({ "type": "screenshot", "extra": true }),
        json!({ "type": "tap", "x": 0.5, "y": 0.5, "extra": true }),
        json!({
            "type": "swipe",
            "x1": 0.1,
            "y1": 0.2,
            "x2": 0.8,
            "y2": 0.9,
            "duration_ms": 300,
            "extra": true
        }),
        json!({ "type": "type_text", "text": "hello", "extra": true }),
        json!({ "type": "hinge", "angle": 90, "extra": true }),
    ] {
        assert!(serde_json::from_value::<DeviceActionInput>(body).is_err());
    }
}

#[test]
fn a_device_detail_is_the_device_fields_plus_actions() {
    let detail = DeviceDetail {
        device: Device {
            id: "android:Pixel_8".into(),
            name: "Pixel 8".into(),
            platform: DevicePlatform::Android,
            state: DeviceState::Booted,
            version: "14".into(),
            foldable: false,
            fold: None,
            orientation: Some(DeviceOrientation::Portrait),
            unresponsive_secs: None,
            exit_code: None,
            ended_secs_ago: None,
        },
        actions: vec![DeviceActionType::Screenshot, DeviceActionType::Rotate],
    };
    let value = serde_json::to_value(detail).unwrap();
    assert_eq!(value["id"], "android:Pixel_8");
    assert_eq!(value["name"], "Pixel 8");
    assert_eq!(value["actions"], json!(["screenshot", "rotate"]));
    assert!(value.get("device").is_none(), "{value}");
}

#[test]
fn an_action_serializes_as_its_tag_alone() {
    assert_eq!(
        serde_json::to_value(DeviceActionInput::Screenshot {}).unwrap(),
        json!({ "type": "screenshot" })
    );
    assert_eq!(
        serde_json::to_value(DeviceActionInput::Frame {}).unwrap(),
        json!({ "type": "frame" })
    );
    assert_eq!(
        serde_json::to_value(DeviceActionInput::Tap { x: 0.5, y: 0.25 }).unwrap(),
        json!({ "type": "tap", "x": 0.5, "y": 0.25 })
    );
    assert_eq!(
        serde_json::to_value(DeviceActionInput::TypeText {
            text: "hello world\n".into()
        })
        .unwrap(),
        json!({ "type": "type_text", "text": "hello world\n" })
    );
    assert_eq!(
        serde_json::to_value(DeviceActionInput::Hinge { angle: 90 }).unwrap(),
        json!({ "type": "hinge", "angle": 90 })
    );
    assert_eq!(
        serde_json::to_value(DeviceActionInput::Button {
            value: DeviceButton::Back
        })
        .unwrap(),
        json!({ "type": "button", "value": "back" })
    );
}

#[test]
fn the_hinge_range_belongs_to_the_schema() {
    for angle in [1, 90, 179] {
        let input: DeviceActionInput =
            serde_json::from_value(json!({ "type": "hinge", "angle": angle })).unwrap();
        assert!(input.is_valid());
    }
    for angle in [0, 180, 1000, -1] {
        let input: DeviceActionInput =
            serde_json::from_value(json!({ "type": "hinge", "angle": angle })).unwrap();
        assert!(!input.is_valid(), "{angle}");
    }
}

#[test]
fn pointer_fractions_and_durations_belong_to_the_schema() {
    for (x, y) in [(0.0, 0.0), (0.5, 0.25), (1.0, 1.0)] {
        let input = DeviceActionInput::Tap { x, y };
        assert!(input.is_valid(), "{x}, {y}");
    }
    for (x, y) in [
        (-0.01, 0.5),
        (1.01, 0.5),
        (0.5, -0.01),
        (0.5, 1.01),
        (f64::NAN, 0.5),
        (0.5, f64::INFINITY),
    ] {
        assert!(!DeviceActionInput::Tap { x, y }.is_valid(), "{x}, {y}");
    }

    for duration_ms in [50, 300, 2000] {
        assert!(
            DeviceActionInput::Swipe {
                x1: 0.0,
                y1: 0.0,
                x2: 1.0,
                y2: 1.0,
                duration_ms,
            }
            .is_valid(),
            "{duration_ms}"
        );
    }
    for duration_ms in [-1, 0, 49, 2001] {
        assert!(
            !DeviceActionInput::Swipe {
                x1: 0.0,
                y1: 0.0,
                x2: 1.0,
                y2: 1.0,
                duration_ms,
            }
            .is_valid(),
            "{duration_ms}"
        );
    }
    assert!(
        !DeviceActionInput::Swipe {
            x1: 0.0,
            y1: 0.0,
            x2: f64::NAN,
            y2: 1.0,
            duration_ms: 300,
        }
        .is_valid()
    );
}

#[test]
fn typed_text_is_one_to_two_hundred_safe_characters() {
    for text in [
        "a".to_owned(),
        "hello world".to_owned(),
        "abcXYZ019 .,_-@:/+=".to_owned(),
        "hello\nworld\n".to_owned(),
        "\n".to_owned(),
        "a".repeat(200),
    ] {
        assert!(
            DeviceActionInput::TypeText { text: text.clone() }.is_valid(),
            "{text:?}"
        );
    }
    for text in [
        String::new(),
        "a".repeat(201),
        "semi;colon".to_owned(),
        "pipe|".to_owned(),
        "amp&".to_owned(),
        "dollar$".to_owned(),
        "back`tick".to_owned(),
        "single'quote".to_owned(),
        "double\"quote".to_owned(),
        "back\\slash".to_owned(),
        "paren(thesis)".to_owned(),
        "angle<less".to_owned(),
        "greater>than".to_owned(),
        "star*".to_owned(),
        "percent%".to_owned(),
        "tab\there".to_owned(),
        "carriage\rreturn".to_owned(),
        "non-ascii é".to_owned(),
    ] {
        assert!(
            !DeviceActionInput::TypeText { text: text.clone() }.is_valid(),
            "{text:?}"
        );
    }
}

#[test]
fn an_absent_orientation_and_image_are_not_serialized() {
    let device = Device {
        id: "android:Pixel_8".into(),
        name: "Pixel 8".into(),
        platform: DevicePlatform::Android,
        state: DeviceState::Booted,
        version: "14".into(),
        foldable: false,
        fold: None,
        orientation: None,
        unresponsive_secs: None,
        exit_code: None,
        ended_secs_ago: None,
    };
    let value = serde_json::to_value(&device).unwrap();
    assert!(value.get("orientation").is_none());
    assert!(value.get("fold").is_none());
    let output = DeviceActionOutput {
        ok: true,
        device,
        image: None,
    };
    assert!(serde_json::to_value(output).unwrap().get("image").is_none());
}

#[test]
fn a_fold_without_a_reading_keeps_its_two_null_fields() {
    let fold = DeviceFold {
        posture: None,
        hinge_angle: None,
    };
    assert_eq!(
        serde_json::to_value(fold).unwrap(),
        json!({ "posture": null, "hinge_angle": null })
    );
}

#[test]
fn the_default_agent_access_state_keeps_its_request_and_grant_null() {
    let state = AgentAccessState {
        enabled: false,
        request: None,
        requests: Vec::new(),
        grant: None,
        reason: None,
    };
    assert_eq!(
        serde_json::to_value(state).unwrap(),
        json!({ "enabled": false, "request": null, "grant": null })
    );
}

#[test]
fn agent_access_state_serializes_waiting_requests_and_defaults_missing_requests() {
    let legacy = json!({
        "enabled": true,
        "request": { "id": "req-1", "agent": "Claude Code", "device": "iPhone 16", "thread": "t-1" },
        "grant": null
    });
    let decoded: AgentAccessState = serde_json::from_value(legacy).unwrap();
    assert!(decoded.requests.is_empty());
    assert_eq!(
        decoded.request.as_ref().map(|r| r.id.as_str()),
        Some("req-1")
    );

    let first = AgentDeviceRequest {
        id: "req-1".into(),
        agent: "Claude Code".into(),
        device: "iPhone 16".into(),
        thread: Some("t-1".into()),
    };
    let second = AgentDeviceRequest {
        id: "req-2".into(),
        agent: "Claude Code".into(),
        device: "iPad Pro".into(),
        thread: Some("t-2".into()),
    };
    let multi = AgentAccessState {
        enabled: true,
        request: Some(second.clone()),
        requests: vec![first, second],
        grant: None,
        reason: None,
    };
    let encoded = serde_json::to_value(&multi).unwrap();
    assert_eq!(encoded["request"]["id"], "req-2");
    assert_eq!(encoded["requests"][0]["id"], "req-1");
    assert_eq!(encoded["requests"][1]["id"], "req-2");
}

#[test]
fn an_agent_grant_omits_an_unset_answer_and_keeps_its_thread_null() {
    let grant = AgentDeviceGrant {
        agent: "claude".into(),
        device: "android:Pixel_8".into(),
        scope: AgentGrantScope::Once,
        thread: None,
        by: None,
        mode: None,
        paused: false,
    };
    let value = serde_json::to_value(grant).unwrap();
    assert_eq!(value["scope"], "once");
    assert!(value["thread"].is_null(), "{value}");
    assert!(value.get("by").is_none(), "{value}");
    assert!(value.get("mode").is_none(), "{value}");

    let grant = AgentDeviceGrant {
        agent: "claude".into(),
        device: "android:Pixel_8".into(),
        scope: AgentGrantScope::Thread,
        thread: Some("thread-1".into()),
        by: Some(AgentGrantBy::Lead),
        mode: Some("full_access".into()),
        paused: false,
    };
    let value = serde_json::to_value(grant).unwrap();
    assert_eq!(value["scope"], "thread");
    assert_eq!(value["thread"], "thread-1");
    assert_eq!(value["by"], "lead");
    assert_eq!(value["mode"], "full_access");
}

#[test]
fn a_tools_state_round_trips_and_keeps_unreadable_fields_null() {
    let state = DeviceToolsState {
        controls: vec![
            ToolControl::Appearance,
            ToolControl::IncreaseContrast,
            ToolControl::ReduceMotion,
            ToolControl::TextSize,
            ToolControl::Bold,
            ToolControl::Location,
            ToolControl::Permissions,
            ToolControl::Push,
        ],
        appearance: ToolsAppearance {
            mode: Some(AppearanceMode::Dark),
            increase_contrast: Some(true),
            reduce_motion: None,
        },
        text: ToolsText {
            step: 3,
            name: "Default".into(),
            bold: None,
        },
        location: ToolsLocation {
            place: Some("Berlin".into()),
            latitude: None,
            longitude: None,
            places: vec!["Berlin".into(), "Tokyo".into()],
        },
        permissions: vec![ToolsPermission {
            id: "camera".into(),
            name: "Camera".into(),
            app: "com.example.app".into(),
            asked_once: None,
            decision: None,
        }],
        push: ToolsPush {
            apps: vec!["com.example.app".into()],
        },
    };
    let value = serde_json::to_value(&state).unwrap();
    assert_eq!(value["controls"][0], "appearance");
    assert_eq!(value["appearance"]["mode"], "dark");
    assert!(value["appearance"]["reduce_motion"].is_null(), "{value}");
    assert!(value["text"]["bold"].is_null(), "{value}");
    assert!(value["location"]["latitude"].is_null(), "{value}");
    assert!(value["permissions"][0]["decision"].is_null(), "{value}");
    assert_eq!(
        serde_json::from_value::<DeviceToolsState>(value).unwrap(),
        state
    );
}

#[test]
fn tools_changes_are_tagged_and_refuse_unknown_fields() {
    for body in [
        json!({ "type": "appearance", "mode": "dark" }),
        json!({ "type": "increase_contrast", "on": true }),
        json!({ "type": "reduce_motion", "on": false }),
        json!({ "type": "text_size", "step": 3 }),
        json!({ "type": "bold", "on": true }),
        json!({ "type": "location", "place": null }),
        json!({ "type": "location", "place": "Berlin" }),
        json!({
            "type": "location",
            "place": null,
            "latitude": 52.52,
            "longitude": 13.405
        }),
        json!({
            "type": "permission",
            "app": "com.example.app",
            "id": "camera",
            "decision": "grant"
        }),
    ] {
        serde_json::from_value::<DeviceToolChange>(body.clone())
            .unwrap_or_else(|error| panic!("{body}: {error}"));
    }
    assert_eq!(
        serde_json::to_value(DeviceToolChange::Location {
            place: None,
            latitude: None,
            longitude: None,
        })
        .unwrap(),
        json!({ "type": "location", "place": null })
    );
    for body in [
        json!({ "type": "show_elements", "on": false }),
        json!({ "type": "appearance", "mode": "dark", "extra": true }),
        json!({ "type": "location", "place": null, "extra": true }),
        json!({
            "type": "permission",
            "app": "com.example.app",
            "id": "camera",
            "decision": "allow"
        }),
    ] {
        assert!(serde_json::from_value::<DeviceToolChange>(body).is_err());
    }
}

#[test]
fn the_elements_answer_round_trips_and_refuses_unknown_fields() {
    let answer = DeviceElements {
        elements: vec![DeviceElement {
            label: "Sign in".into(),
            role: "Button".into(),
            bounds: ElementBounds {
                left: 10,
                top: 20,
                right: 110,
                bottom: 70,
            },
        }],
        truncated: false,
    };
    let value = serde_json::to_value(&answer).unwrap();
    assert_eq!(value["elements"][0]["bounds"]["right"], 110);
    assert_eq!(value["truncated"], false);
    assert_eq!(
        serde_json::from_value::<DeviceElements>(value.clone()).unwrap(),
        answer
    );
    let mut unknown = value;
    unknown["elements"][0]["id"] = json!("x");
    assert!(serde_json::from_value::<DeviceElements>(unknown).is_err());
}

#[test]
fn a_push_request_and_outcome_round_trip_and_refuse_unknown_fields() {
    let request = PushRequest {
        app: "com.example.app".into(),
        payload: r#"{"aps":{"alert":"Order shipped"}}"#.into(),
    };
    let value = serde_json::to_value(&request).unwrap();
    assert_eq!(
        serde_json::from_value::<PushRequest>(value.clone()).unwrap(),
        request
    );
    let mut unknown = value;
    unknown["bundle"] = json!("com.example.other");
    assert!(serde_json::from_value::<PushRequest>(unknown).is_err());

    let outcome = PushOutcome {
        ok: false,
        reason: Some("The simulator was not running.".into()),
    };
    let value = serde_json::to_value(&outcome).unwrap();
    assert_eq!(value["ok"], json!(false));
    assert_eq!(value["reason"], "The simulator was not running.");
    let mut unknown = value.clone();
    unknown["request"] = json!("granted");
    assert!(serde_json::from_value::<PushOutcome>(unknown).is_err());
    assert_eq!(
        serde_json::from_value::<PushOutcome>(value).unwrap(),
        outcome
    );
    assert_eq!(
        serde_json::to_value(PushOutcome {
            ok: true,
            reason: None,
        })
        .unwrap(),
        json!({ "ok": true })
    );
}
