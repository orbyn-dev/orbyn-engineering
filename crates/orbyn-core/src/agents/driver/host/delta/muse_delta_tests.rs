use orbyn_contracts::AgUiEvent;
use serde_json::json;

use super::muse_delta::MuseMapper;
use crate::agents::driver::EngineEvent;

#[test]
fn agent_message_started_then_completed_without_deltas_emits_single_start_and_end() {
    let mut mapper = MuseMapper::default();
    let mut events = mapper.map(&json!({
        "method": "item/started",
        "params": { "item": { "kind": "agentMessage", "itemId": "m1" } }
    }));
    events.extend(mapper.map(&json!({
        "method": "item/completed",
        "params": { "item": { "kind": "agentMessage", "itemId": "m1", "text": "Done." } }
    })));
    events.extend(mapper.finish());

    let agui: Vec<&AgUiEvent> = events
        .iter()
        .filter_map(|e| match e {
            EngineEvent::Agui(a) => Some(a),
            _ => None,
        })
        .collect();
    assert_eq!(
        agui,
        vec![
            &AgUiEvent::TextMessageStart {
                message_id: "muse-text-m1".into(),
                role: "assistant".into(),
            },
            &AgUiEvent::TextMessageContent {
                message_id: "muse-text-m1".into(),
                delta: "Done.".into(),
            },
            &AgUiEvent::TextMessageEnd {
                message_id: "muse-text-m1".into(),
            },
        ]
    );
}
