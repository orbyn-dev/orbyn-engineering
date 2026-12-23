//! Full-document validation and value-redaction checks for `PUT /api/settings`.

use serde_json::{Value, json};

use crate::support::{Options, Service, TempDir};

async fn put_value(service: &Service, path: &str, body: Value) -> (u16, Value) {
    let response = service
        .client
        .put(format!("{}{path}", service.url))
        .bearer_auth(&service.token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn the_settings_write_returns_and_keeps_the_document_and_a_refusal_changes_nothing() {
    let dir = TempDir::new();
    let service = Service::start(&dir.path().join("data"), Options::default());
    let mut accepted = service.json("/api/settings").await;
    accepted["title_instructions"] = json!("Sentence case");
    accepted["auto_settle"]["after_days"] = json!(10);
    accepted["snooze_presets"] = json!([{ "label": "Soon", "minutes": 15 }]);
    accepted["background_update_checks"] = json!(false);
    let (code, echoed) = put_value(&service, "/api/settings", accepted.clone()).await;
    assert_eq!(code, 200, "{echoed}");
    assert_eq!(echoed, accepted, "the write returns the stored document");
    assert_eq!(service.json("/api/settings").await, accepted);

    // The write needs the service token, and a refused one changes nothing.
    let mut other = accepted.clone();
    other["title_instructions"] = json!("Other");
    let anonymous = service
        .client
        .put(format!("{}/api/settings", service.url))
        .json(&other)
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);

    let long = "x".repeat(2_001);
    let refusals = [
        (
            "a snooze of zero minutes",
            "/snooze_presets/0/minutes",
            json!(0),
        ),
        (
            "a snooze past 30 days",
            "/snooze_presets/0/minutes",
            json!(30 * 24 * 60 + 1),
        ),
        (
            "auto-settle after zero days",
            "/auto_settle/after_days",
            json!(0),
        ),
        (
            "auto-settle past a year",
            "/auto_settle/after_days",
            json!(366),
        ),
        (
            "overlong title instructions",
            "/title_instructions",
            json!(long),
        ),
        (
            "a field of the wrong type",
            "/auto_settle/after_days",
            json!("soon"),
        ),
        ("a negative snooze", "/snooze_presets/0/minutes", json!(-5)),
    ];
    for (what, pointer, bad) in refusals {
        let mut document = accepted.clone();
        *document.pointer_mut(pointer).unwrap() = bad;
        let (code, body) = put_value(&service, "/api/settings", document).await;
        assert_eq!(code, 400, "{what}: {body}");
        assert_eq!(
            service.json("/api/settings").await,
            accepted,
            "{what} left the stored settings unchanged"
        );
    }
    for field in ["auto_settle", "snooze_presets", "title_instructions"] {
        let mut missing = accepted.clone();
        missing.as_object_mut().unwrap().remove(field);
        let (code, body) = put_value(&service, "/api/settings", missing).await;
        assert_eq!(code, 400, "a document without required `{field}`: {body}");
        assert_eq!(service.json("/api/settings").await, accepted);
    }
    for field in ["after_days", "on_merge", "keep_pull_requests"] {
        let mut partial = accepted.clone();
        partial["auto_settle"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        let (code, body) = put_value(&service, "/api/settings", partial).await;
        assert_eq!(
            code, 400,
            "a document without required auto_settle.`{field}`: {body}"
        );
        assert_eq!(service.json("/api/settings").await, accepted);
    }
    for (pointer, sentinel) in [
        ("/auto_settle/after_days", "secret-after-days-sentinel"),
        ("/update_track", "secret-update-track-sentinel"),
    ] {
        let mut bad = accepted.clone();
        if pointer == "/update_track" {
            bad["update_track"] = json!(sentinel);
        } else {
            *bad.pointer_mut(pointer).unwrap() = json!(sentinel);
        }
        let (code, body) = put_value(&service, "/api/settings", bad).await;
        assert_eq!(code, 400, "{pointer}: {body}");
        assert!(
            !body.to_string().contains(sentinel),
            "400 reply must not echo caller-supplied value: {body}"
        );
        assert_eq!(service.json("/api/settings").await, accepted);
    }

    // Explicit nulls for nullable required keys remain accepted.
    let mut nullable = accepted.clone();
    nullable["title_instructions"] = Value::Null;
    nullable["auto_settle"]["after_days"] = Value::Null;
    let (code, body) = put_value(&service, "/api/settings", nullable.clone()).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(service.json("/api/settings").await, nullable);

    // The limits themselves are allowed, and the stored document survives a restart.
    let mut edge = accepted.clone();
    edge["snooze_presets"] = json!(vec![json!({ "label": "x", "minutes": 30 * 24 * 60 }); 8]);
    edge["auto_settle"]["after_days"] = json!(365);
    edge["title_instructions"] = json!("y".repeat(2_000));
    let (code, body) = put_value(&service, "/api/settings", edge.clone()).await;
    assert_eq!(code, 200, "{body}");
    let service = service.restart();
    assert_eq!(service.json("/api/settings").await, edge);
    service.stop().await;
}
