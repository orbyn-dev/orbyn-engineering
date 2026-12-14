//! `GET /api/audit` over HTTP: a stored row's `detail` is masked when it is read, in its values and
//! in its keys, and the fields a screen reads stay readable. The row itself is never rewritten. A
//! redaction setting that does not read fails the whole read instead of showing the rows unscrubbed.

use orbyn_contracts::{PatternKind, PatternScope, RedactionPatternInput};
use orbyn_core::CoreConfig;
use orbyn_core::store::AuditRecord;
use serde_json::{Value, json};

use super::fixture::{self, Served};

fn serve(name: &str) -> Served {
    fixture::serve_configured(
        &format!("orbynd-audit-{name}"),
        false,
        fixture::default_access(),
        "token",
        |dir, config| {
            *config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
            config.engines.lookup_latest = false;
        },
    )
}

/// A row as a permission ask writes it: engine-supplied JSON in `detail`.
fn ask(app: &Served, detail: Value) {
    app.core
        .store
        .append_audit(&AuditRecord {
            actor: "local".into(),
            action: "permission.ask".into(),
            target: "cargo test".into(),
            decision: None,
            source: "unknown".into(),
            thread_id: None,
            run_id: None,
            detail,
        })
        .unwrap();
}

/// The permission row's stored `detail`, as written (a later redaction row may be newest).
fn ask_detail(app: &Served) -> String {
    app.core
        .store
        .list_audit(None, 50)
        .unwrap()
        .into_iter()
        .find(|event| event.action == "permission.ask")
        .unwrap()
        .detail
        .to_string()
}

fn pattern(app: &Served, name: &str, text: &str) {
    app.core
        .save_redaction_pattern(
            "local",
            None,
            &RedactionPatternInput {
                name: name.into(),
                pattern: text.into(),
                kind: PatternKind::Text,
                applies_to: PatternScope::Anywhere,
                accept_broad: None,
            },
        )
        .unwrap();
}

async fn audit(app: &Served) -> (u16, String) {
    let (status, _, text) = app
        .call_raw(
            "GET",
            "/api/audit?limit=50",
            None,
            Some("token"),
            None,
            None,
        )
        .await;
    (status, text)
}

#[tokio::test]
async fn a_secret_in_a_stored_detail_is_masked_on_read_in_a_value_and_in_a_key() {
    let app = serve("mask");
    // A synthetic canary, never a real secret: a value and a key the person asked to hide.
    let canary = format!("{}-{}", "zebra", "canary");
    let mut nested = serde_json::Map::new();
    nested.insert(canary.clone(), json!(["a", 1, true, null]));
    ask(
        &app,
        json!({
            "note": format!("the {canary} field was read"),
            "nested": Value::Object(nested),
        }),
    );
    // Stored as written.
    let stored = ask_detail(&app);
    assert!(stored.contains(&canary));
    pattern(&app, "Canary", &canary);

    let (status, text) = audit(&app).await;
    assert_eq!(status, 200, "{text}");
    assert!(
        !text.contains(&canary),
        "a detail value or key escaped the person's patterns: {text}"
    );
    assert!(text.contains("[hidden: Canary]"), "not masked by name");
    // The fields a screen reads, and the ordinary keys around the canary, stay readable.
    for field in [
        "\"action\":\"permission.ask\"",
        "cargo test",
        "note",
        "nested",
    ] {
        assert!(text.contains(field), "the field {field} was over-masked");
    }
    // The read never rewrites what is stored.
    assert_eq!(ask_detail(&app), stored);
}

#[tokio::test]
async fn a_redaction_setting_that_does_not_read_fails_the_read_instead_of_showing_the_rows() {
    let app = serve("unreadable");
    ask(
        &app,
        json!({ "note": "nothing a screen should see without the patterns" }),
    );
    app.core
        .store
        .set_setting("redaction", "{ not json")
        .unwrap();
    let (status, text) = audit(&app).await;
    assert_eq!(status, 500, "{text}");
    assert!(text.contains("internal"), "{text}");
    assert!(!text.contains("nothing a screen"), "{text}");
}
