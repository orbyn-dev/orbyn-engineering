use super::scrub::Scrub;
use super::*;
use crate::crew::autopilot::merge::risk::Rate;

#[test]
fn two_keys_that_mask_to_the_same_label_are_both_kept() {
    let scrub = Scrub {
        needles: Vec::new(),
        person: std::sync::Arc::new(crate::redaction::Redactor::with(
            &std::collections::BTreeSet::new(),
            Vec::new(),
        )),
    };
    // Two different keys of the same built-in format: both show as the same label, and the
    // old map kept only the second.
    let row = scrub.mask_keys(serde_json::json!({
        "AKIAIOSFODNN7EXAMPLE": "first",
        "ASIAIOSFODNN7EXAMPLE": "second",
    }));
    let keys: Vec<&str> = row
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys.len(), 2, "neither key may hide the other: {row}");
    assert!(
        keys.iter()
            .all(|key| key.contains("[hidden: AWS access key]")),
        "{row}"
    );
    assert_ne!(keys[0], keys[1], "the repeat got a suffix: {row}");
    let shown = row.to_string();
    assert!(
        shown.contains(r#""first""#) && shown.contains(r#""second""#),
        "both values stay: {row}"
    );
}

#[test]
fn a_page_is_bounded() {
    assert_eq!(
        Page::new(None, None).unwrap(),
        Page {
            limit: 50,
            offset: 0
        }
    );
    assert!(Page::new(Some(0), None).is_err());
    assert!(Page::new(Some(201), None).is_err());
    assert!(Page::new(Some(200), Some(100_000)).is_ok());
    assert!(Page::new(None, Some(100_001)).is_err());
    let page = Page {
        limit: 2,
        offset: 0,
    };
    assert_eq!(page.next(5), Some(2));
    assert_eq!(page.next(2), None);
}

#[test]
fn an_id_is_plain_characters_and_never_a_path() {
    for good in ["task-1", "sha256:abc123", "crew_1.x"] {
        assert!(valid_id(good).is_ok(), "{good}");
    }
    for bad in ["", "../x", "a/b", "a b", ".hidden", "a\\b", &"x".repeat(97)] {
        assert!(valid_id(bad).is_err(), "{bad}");
    }
    assert!(valid_commit(&"a".repeat(40)).is_ok());
    assert!(valid_commit(&"a".repeat(64)).is_ok());
    assert!(valid_commit("abc1234").is_err(), "a prefix is not a commit");
    assert!(valid_commit("xyz1234").is_err());
}

#[test]
fn a_rate_counts_from_the_minimum_sample() {
    let few = rate_wire(Rate {
        merges: 9,
        reverts: 9,
    });
    assert!(!few.counts);
    let many = rate_wire(Rate {
        merges: 10,
        reverts: 3,
    });
    assert!(many.counts);
    assert_eq!(many.revert_permille, 300);
    assert_eq!(rate_wire(Rate::default()).revert_permille, 0);
}
