//! The shared JSON extractor over a real route: a wrong-typed value under a map key names the map's
//! field only, so the caller's key and value stay out of the 400 body. The formatting itself is
//! covered in `http::json`.

use serde_json::json;

use super::fixture;

/// `POST /api/questions/{id}/answer` takes `AnswerQuestion`, whose `answers` is a map. A wrong-typed
/// value under a key must name `answers` only: the key and the value are canaries.
#[tokio::test]
async fn a_refused_map_value_names_the_field_and_not_the_key() {
    let app = fixture::serve_configured(
        "orbynd-json-refusal-map-key",
        false,
        fixture::default_access(),
        "token",
        |_, config| {
            config.crew_confine_workers = false;
        },
    );
    let caller_key = "caller-chosen-key";
    let (status, body) = app
        .post_json(
            "/api/questions/q/answer",
            json!({ "answers": { "caller-chosen-key": 48190273 } }),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["code"], "invalid_input", "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("`answers`"), "{message}");
    assert!(
        !message.contains(caller_key),
        "the answer echoes the key: {message}"
    );
    assert!(
        !body.to_string().contains("48190273"),
        "the answer echoes a value: {body}"
    );
}
