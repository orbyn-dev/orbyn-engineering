//! The page detail on Evidence: an Evidence stored without one keeps its bytes and its id, and one with it is capped.

use orbyn_contracts::{CrewObject, canonical_json, object_id};
use serde_json::json;

use super::{protocol_dir, read_json};

fn example() -> serde_json::Value {
    read_json(&protocol_dir().join("schemas/examples/evidence.valid.test-pass.json"))
}

/// `value` with the id its content now has.
fn sealed(mut value: serde_json::Value) -> serde_json::Value {
    value["id"] = json!("");
    value["id"] = json!(object_id(&value).unwrap());
    value
}

#[test]
fn an_evidence_without_a_page_serializes_to_the_same_bytes_and_id() {
    let value = example();
    let object = CrewObject::parse(&value).unwrap();
    let CrewObject::Evidence(evidence) = &object else {
        panic!("an evidence example");
    };
    assert!(evidence.page.is_none());
    assert_eq!(
        canonical_json(&object.to_value()).unwrap(),
        canonical_json(&value).unwrap()
    );
    assert_eq!(object.computed_id().unwrap(), object_id(&value).unwrap());
    assert!(!object.to_value().as_object().unwrap().contains_key("page"));
}

#[test]
fn a_page_detail_is_read_written_and_changes_the_id() {
    let mut value = example();
    value["page"] = json!({
        "kind": "accessibility",
        "violations": 2,
        "minor": 0,
        "moderate": 1,
        "serious": 1,
        "critical": 0,
        "rules": ["color-contrast"],
        "truncated": false,
    });
    let value = sealed(value);
    let object = CrewObject::parse(&value).unwrap();
    assert_eq!(object.to_value()["page"], value["page"]);
    assert_ne!(
        object.computed_id().unwrap(),
        object_id(&example()).unwrap()
    );
    assert!(
        !CrewObject::parse(&value).unwrap().to_value()["id"].is_null(),
        "a sealed row reads back"
    );
}

#[test]
fn a_page_detail_over_the_cap_is_refused() {
    for page in [
        json!({ "kind": "preview", "console_errors": 1, "first_errors": ["a", "b", "c", "d"] }),
        json!({ "kind": "preview", "console_errors": 1, "first_errors": ["y".repeat(201)] }),
        json!({
            "kind": "accessibility", "violations": 1, "minor": 0, "moderate": 0, "serious": 0,
            "critical": 1, "rules": (0..11).map(|n| format!("r{n}")).collect::<Vec<_>>(),
        }),
        json!({ "kind": "performance", "metric": "m".repeat(65), "measured": 1, "limit": 1, "unit": "ms" }),
    ] {
        let mut value = example();
        value["page"] = page.clone();
        let error = CrewObject::parse(&sealed(value)).unwrap_err();
        assert!(error.message.contains("page"), "{page}: {error:?}");
    }
}

#[test]
fn a_page_detail_holds_whole_numbers_only() {
    let mut value = example();
    value["page"] = json!({
        "kind": "visual", "differing_pixels": 10, "total_pixels": 1000, "limit_ppm": 5000, "truncated": false,
    });
    let read = CrewObject::parse(&sealed(value.clone()));
    assert!(read.is_ok(), "{read:?}");
    value["page"]["limit_ppm"] = json!(0.005);
    assert!(CrewObject::parse(&value).is_err());
}
