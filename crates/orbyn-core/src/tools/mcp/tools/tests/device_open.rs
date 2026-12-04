use super::*;

/// The simctl boot calls the fake saw, as argv.
fn boots(w: &DeviceWorld) -> Vec<Value> {
    w.fake
        .calls()
        .into_iter()
        .filter(|call| call["tool"] == "xcrun" && call["args"][1] == "boot")
        .map(|call| call["args"].clone())
        .collect()
}

#[tokio::test]
async fn open_boots_a_shutdown_device_once_and_answers_the_row_read_back() {
    let w = DeviceWorld::new(Fake::devices).await;
    let answer = w
        .core
        .call_orbyn_tool(
            &w.binding,
            "orbyn_device_open",
            &json!({ "device_id": "ios:UDID-2" }),
        )
        .await
        .unwrap();
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["device"]["id"], "ios:UDID-2");
    assert!(
        matches!(
            answer["device"]["state"].as_str(),
            Some("booted" | "booting")
        ),
        "{answer}"
    );
    assert_eq!(boots(&w), vec![json!(["simctl", "boot", "UDID-2"])]);
    let audit = w.audit();
    let row = the_one(&audit, "device.tool.open");
    assert_eq!(row.actor, "engine:alpha");
    assert_eq!(row.target, "ios:UDID-2");
    assert_eq!(row.detail, json!({}));
    the_gate_allowed_once(&audit, "orbyn_device_open");
}

#[tokio::test]
async fn open_on_a_booted_device_answers_ok_without_a_second_boot() {
    let w = DeviceWorld::new(Fake::devices).await;
    let answer = w
        .core
        .call_orbyn_tool(
            &w.binding,
            "orbyn_device_open",
            &json!({ "device_id": "ios:UDID-1" }),
        )
        .await
        .unwrap();
    assert_eq!(answer["ok"], true);
    assert_eq!(answer["device"]["state"], "booted");
    assert!(boots(&w).is_empty(), "a booted device was booted again");
    // The call is still audited once.
    the_one(&w.audit(), "device.tool.open");
}

#[tokio::test]
async fn open_twice_inside_the_cap_passes_the_rate_limit_through() {
    let w = DeviceWorld::new(|fake| {
        fake.devices()
            .with_start_cap(std::time::Duration::from_secs(10))
    })
    .await;
    let args = json!({ "device_id": "ios:UDID-2" });
    w.core
        .call_orbyn_tool(&w.binding, "orbyn_device_open", &args)
        .await
        .unwrap();
    // The simulator went down again, so the second call would boot it inside the window.
    w.fake.set("ios_fold_state", "Shutdown");
    let (text, error) = w.call_text("orbyn_device_open", args).await;
    assert!(error, "{text}");
    assert_eq!(text, crate::devices::START_RATE_LIMITED_MESSAGE);
    assert_eq!(boots(&w).len(), 1);
}

#[tokio::test]
async fn open_with_a_path_like_or_unknown_id_is_not_found_and_runs_nothing() {
    let w = DeviceWorld::new(Fake::devices).await;
    for id in ["/Users/alice/private.png", "ios:NOPE"] {
        let (text, error) = w
            .call_text("orbyn_device_open", json!({ "device_id": id }))
            .await;
        assert!(error, "{text}");
        assert_eq!(text, crate::devices::DEVICE_NOT_FOUND_MESSAGE);
    }
    assert!(boots(&w).is_empty());
    let rows: Vec<_> = w
        .audit()
        .into_iter()
        .filter(|row| row.action == "device.tool.open")
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].target, "ios:NOPE");
    assert_eq!(rows[1].target, "-");
    assert!(!serde_json::to_string(&rows).unwrap().contains("alice"));
}

#[tokio::test]
async fn open_on_a_booting_device_is_not_booted_again() {
    let w = DeviceWorld::new(Fake::devices).await;
    w.fake.set("ios_fold_state", "Booting");
    let answer = w
        .core
        .call_orbyn_tool(
            &w.binding,
            "orbyn_device_open",
            &json!({ "device_id": "ios:UDID-2" }),
        )
        .await
        .unwrap();
    // A device already coming up is ok and is not booted again.
    assert_eq!(answer["device"]["state"], "booting");
    assert!(boots(&w).is_empty());
}

#[tokio::test]
async fn the_open_tool_asks_a_person_to_boot_that_device() {
    let w = DeviceWorld::new(Fake::devices)
        .await
        .in_mode(PermissionMode::Supervised);
    let core = w.core.clone();
    let binding = w.binding.clone();
    let call = tokio::spawn(async move {
        core.call_orbyn_tool(
            &binding,
            "orbyn_device_open",
            &json!({ "device_id": "ios:UDID-2" }),
        )
        .await
    });
    let pending = wait_for_pending_approval(&w).await;
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].summary, "Start device ios:UDID-2");
    assert_eq!(pending[0].detail, json!({ "device_id": "ios:UDID-2" }));
    assert!(w.fake.calls().is_empty(), "booted before the answer");
    w.core
        .gate
        .decide(&pending[0].id, true, false, "test")
        .unwrap();
    let answer = call.await.unwrap().unwrap();
    assert_eq!(answer["ok"], true);
    assert_eq!(boots(&w).len(), 1);
}

#[tokio::test]
async fn open_needs_a_device_id() {
    let w = DeviceWorld::new(Fake::devices).await;
    let (text, error) = w.call_text("orbyn_device_open", json!({})).await;
    assert!(error, "{text}");
    assert_eq!(text, "device_id is required.");
    assert!(w.fake.calls().is_empty());
}
