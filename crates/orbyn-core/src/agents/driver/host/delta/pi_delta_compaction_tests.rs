//! Pi compaction mapping tests (R2): covered-item derivation fields and reported/estimated tokens.

use super::PiMapper;
use crate::agents::driver::EngineEvent;
use orbyn_contracts::AgUiEvent;
use serde_json::{Value, json};

/// Every non-response Pi event a recorded transcript sent, in order.
fn events_of(name: &str) -> Vec<Value> {
    let path = format!(
        "{}/../../engine-host/test/fixtures/pi/{name}.ndjson",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("a fixture line"))
        .filter(|line| line["type"] == "emit_inbound")
        .map(|line| line["frame"].clone())
        .filter(|frame| frame["type"] != "response")
        .collect()
}

#[test]
fn compaction_events_and_context_window_map_cleanly() {
    let mut mapper = PiMapper::default();
    let start = mapper.map(&json!({
        "type": "compaction_start",
        "reason": "manual"
    }));
    assert!(matches!(
        start.as_slice(),
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacting" && value["trigger"] == "manual"
    ));

    let end = mapper.map(&json!({
        "type": "compaction_end",
        "reason": "manual",
        "aborted": false,
        "result": {
            "summary": "Kept decisions.",
            "tokensBefore": 4000,
            "estimatedTokensAfter": 1200
        }
    }));
    assert!(matches!(
        end.as_slice(),
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted"
                && value["trigger"] == "manual"
                && value["beforeTokens"] == 4000
                && value["afterTokens"] == 1200
                && value["summary"] == "Kept decisions."
    ));

    let failed = mapper.map(&json!({
        "type": "compaction_end",
        "reason": "auto",
        "aborted": true,
        "errorMessage": "Stopped"
    }));
    assert!(matches!(
        failed.as_slice(),
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compaction_failed"
                && value["trigger"] == "auto"
                && value["cancelled"] == true
                && value["message"] == "Stopped"
    ));

    mapper.note_result_usage(Some(&json!({
        "compacted": true,
        "totalTokens": 1200,
        "contextWindow": 1_048_576
    })));
    let finished = mapper.finish();
    assert!(matches!(
        finished.as_slice(),
        [EngineEvent::Usage(usage)]
            if usage.total_tokens == Some(1200)
                && usage.context_window == Some(1_048_576)
    ));
}

#[test]
fn a_recorded_pi_compaction_has_no_count_until_the_engine_host_derives_one() {
    let ends: Vec<Value> = events_of("pi_compaction")
        .into_iter()
        .filter(|frame| frame["type"] == "compaction_end")
        .collect();
    assert_eq!(ends.len(), 2, "one refused and one completed compaction");
    assert!(
        ends[1]["result"]["firstKeptEntryId"].is_string(),
        "the recorded result names the retained entry"
    );
    assert!(ends[1]["result"].get("coveredItems").is_none());

    let failed = PiMapper::default().map(&ends[0]);
    assert!(matches!(
        failed.as_slice(),
        [EngineEvent::Agui(AgUiEvent::Custom { name, .. })] if name == "context.compaction_failed"
    ));

    // Raw Pi input has no count: the mapper never invents one.
    let raw = PiMapper::default().map(&ends[1]);
    match raw.as_slice() {
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })] if name == "context.compacted" => {
            assert_eq!(value["beforeTokens"], 1901);
            assert_eq!(value["afterTokens"], 1890);
            assert!(
                value["summary"]
                    .as_str()
                    .is_some_and(|text| text.contains("compaction-marker-4Z7Q"))
            );
            assert!(value.get("coveredItems").is_none());
            assert!(value.get("coveredItemsSource").is_none());
            assert!(value.get("coveredTokens").is_none());
        }
        other => panic!("expected one context.compacted, got {other:?}"),
    }

    // The engine-host's derived enrichment maps as coveredItems + source, and never tokens.
    let mut enriched = ends[1].clone();
    enriched["result"]["coveredItems"] = json!(8);
    enriched["result"]["coveredItemsSource"] = json!("derived");
    enriched["result"]["coveredTokens"] = json!(8806);
    let derived = PiMapper::default().map(&enriched);
    match derived.as_slice() {
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })] if name == "context.compacted" => {
            assert_eq!(value["coveredItems"], 8);
            assert_eq!(value["coveredItemsSource"], "derived");
            assert!(value.get("coveredTokens").is_none());
        }
        other => panic!("expected one context.compacted, got {other:?}"),
    }

    // A committed Pi row with no resolvable count still names the derivation source, never a count.
    let mut unresolved = ends[1].clone();
    unresolved["result"]["coveredItemsSource"] = json!("derived");
    let unresolved = PiMapper::default().map(&unresolved);
    match unresolved.as_slice() {
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })] if name == "context.compacted" => {
            assert_eq!(value["coveredItemsSource"], "derived");
            assert!(value.get("coveredItems").is_none());
            assert!(value.get("coveredTokens").is_none());
        }
        other => panic!("expected one context.compacted, got {other:?}"),
    }
}
