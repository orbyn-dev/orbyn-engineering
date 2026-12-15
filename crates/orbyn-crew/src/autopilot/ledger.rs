//! Pure ledger sanitization helpers: redacting secrets, withholding answer-key needles,
//! and bounding string lengths before storage or display.

use serde_json::{Value, json};

use orbyn_redaction::{Redactor, cut_safely};

use crate::{redact, refuse_leak, refuse_secret, withhold};

const LONGEST: usize = 400;

fn clean(value: &Value, needles: &[String], person: &Redactor) -> Value {
    match value {
        Value::String(text) => {
            // The person's patterns see the whole text; the cut never leaves part of a value behind.
            let text = person.labelled(&withhold(&redact(text), needles));
            Value::String(cut_safely(&text, LONGEST))
        }
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| clean(v, needles, person)).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), clean(item, needles, person)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The row as it is stored: cleaned, then scanned; free text is dropped if the scan still objects.
/// The stored row is never masked by the person's own patterns (see `safe_masked`).
pub fn safe(body: &Value, needles: &[String]) -> Value {
    safe_masked(body, needles, &Redactor::default())
}

/// `safe` with the person's patterns applied to the text before it is cut, for a row that is shown.
pub fn safe_masked(body: &Value, needles: &[String], person: &Redactor) -> Value {
    let cleaned = clean(body, needles, person);
    if refuse_secret(&cleaned).is_ok() && refuse_leak(&cleaned, needles).is_ok() {
        cleaned
    } else {
        json!({ "withheld": "the row failed the secret or answer-key check" })
    }
}

/// The words the requester reads: redacted, the key's text withheld, and never empty.
pub fn shown(reason: &str, needles: &[String]) -> String {
    shown_masked(reason, needles, &Redactor::default())
}

/// `shown` with the person's patterns applied before the text is cut.
pub fn shown_masked(reason: &str, needles: &[String], person: &Redactor) -> String {
    let text = person.labelled(withhold(&redact(reason), needles).trim());
    let text = cut_safely(&text, 300);
    if text.is_empty() || refuse_leak(&json!(text), needles).is_err() {
        "No reason can be shown.".to_owned()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_loses_a_secret_and_the_key_text_before_it_is_stored() {
        let needles = vec!["orbyn-key-marker-77".to_owned()];
        let body = json!({
            "reason": "token = abcdefgh12345678 and orbyn-key-marker-77 ran",
            "nested": [format!("ghp_{}", "a1".repeat(19))],
        });
        let stored = safe(&body, &needles).to_string();
        assert!(!stored.contains("abcdefgh12345678"));
        assert!(!stored.contains("orbyn-key-marker-77"));
        assert!(!stored.contains("ghp_"));
        assert_eq!(shown("", &needles), "No reason can be shown.");
    }

    #[test]
    fn a_cut_never_leaves_the_front_of_a_value_behind() {
        let secret = format!("ACME-{}", "Q9Z8".repeat(8));
        // The secret straddles the 400 (stored) and 300 (shown) cuts, either side of the edge.
        for lead in [372, 390, 398, 400] {
            let text = format!("{}{secret} tail", "a ".repeat(lead / 2));
            let stored = safe(&json!({ "reason": text }), &[]).to_string();
            assert!(
                !stored.contains("ACME") && !stored.contains("Q9Z8"),
                "{lead}"
            );
        }
        for lead in [272, 290, 298, 300] {
            let text = format!("{}{secret} tail", "a ".repeat(lead / 2));
            let shown = shown(&text, &[]);
            assert!(!shown.contains("ACME") && !shown.contains("Q9Z8"), "{lead}");
        }
    }

    #[test]
    fn a_shown_row_has_the_persons_patterns_applied_before_it_is_cut() {
        use orbyn_redaction::Custom;
        let person = Redactor::only(vec![Custom {
            name: "Acme key",
            regex: regex::Regex::new("ACME-[A-Z0-9]{32}").unwrap(),
            applies_to: orbyn_contracts::PatternScope::Anywhere,
        }]);
        let secret = format!("ACME-{}", "Q9Z8".repeat(8));
        for lead in [272, 280, 290, 298] {
            let text = format!("{}{secret} tail", "a ".repeat(lead / 2));
            let reason = shown_masked(&text, &[], &person);
            assert!(
                !reason.contains("ACME") && !reason.contains("Q9Z8"),
                "{lead}"
            );
            assert_eq!(
                reason.matches("[hidden: ").count(),
                reason.matches(']').count()
            );
        }
        let text = format!("{}{secret} tail", "a ".repeat(190));
        let row = safe_masked(&json!({ "reason": text }), &[], &person).to_string();
        assert!(!row.contains("ACME") && !row.contains("Q9Z8"));
        assert!(row.contains("[hidden: Acme key]"));
    }

    fn assert_no_value_fragment(cut: &str, cap: usize, value: &str) {
        assert!(!cut.contains("ACME"), "{cut}");
        let chars: Vec<char> = value.chars().collect();
        for window in chars.windows(16) {
            let window: String = window.iter().collect();
            assert!(!cut.contains(&window), "{window} survived in {cut}");
        }
        assert!(cut.chars().count() <= cap, "{cut}");
        assert_eq!(
            cut.matches("[hidden: ").count(),
            cut.matches(']').count(),
            "a marker was split: {cut}"
        );
    }

    #[test]
    fn a_person_value_longer_than_the_cut_never_shows_its_head() {
        use orbyn_redaction::Custom;
        let person = Redactor::only(vec![Custom {
            name: "Acme key",
            regex: regex::Regex::new("ACME-[A-Z0-9]{400}").unwrap(),
            applies_to: orbyn_contracts::PatternScope::Anywhere,
        }]);
        let secret = format!("ACME-{}", "Q9Z8".repeat(100));
        let other = format!("ACME-{}", "X7W6".repeat(100));
        assert!(secret.chars().count() > LONGEST);
        for (cap, lead, stored, marker_shown) in [
            (LONGEST, 0usize, true, true),
            (LONGEST, 100, true, true),
            (LONGEST, 390, true, false),
            (300usize, 0, false, true),
            (300, 100, false, true),
            (300, 290, false, false),
        ] {
            let text = format!(
                "{}{secret} {} {other} tail",
                "a ".repeat(lead / 2),
                "b".repeat(cap + 100)
            );
            let cut = if stored {
                safe_masked(&json!({ "reason": text }), &[], &person)["reason"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            } else {
                shown_masked(&text, &[], &person)
            };
            assert_no_value_fragment(&cut, cap, &secret);
            assert_no_value_fragment(&cut, cap, &other);
            assert_eq!(
                cut.contains("[hidden: Acme key]"),
                marker_shown,
                "{cap}/{lead}: {cut}"
            );
        }

        let spaced = format!("ACME KEY-{}", "Q9Z8".repeat(100));
        let spaced_person = Redactor::only(vec![Custom {
            name: "Acme key",
            regex: regex::Regex::new("ACME KEY-[A-Z0-9]{400}").unwrap(),
            applies_to: orbyn_contracts::PatternScope::Anywhere,
        }]);
        for (cap, lead, stored, marker_shown) in [
            (LONGEST, 0usize, true, true),
            (LONGEST, 390, true, false),
            (300usize, 0, false, true),
            (300, 290, false, false),
        ] {
            let text = format!(
                "{}{spaced} {} tail",
                "a ".repeat(lead / 2),
                "b".repeat(cap + 100)
            );
            let cut = if stored {
                safe_masked(&json!({ "reason": text }), &[], &spaced_person)["reason"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            } else {
                shown_masked(&text, &[], &spaced_person)
            };
            assert_no_value_fragment(&cut, cap, &spaced);
            assert_eq!(
                cut.contains("[hidden: Acme key]"),
                marker_shown,
                "{cap}/{lead}: {cut}"
            );
        }
    }
}
