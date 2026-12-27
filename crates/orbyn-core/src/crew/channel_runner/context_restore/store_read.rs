//! Store-backed reads of a worker's latest context-restore selection. They replace a fixed
//! first-5,000-events prefix: the newest compacted row is looked up directly and the
//! crew.context_restore rows are read filtered and paged, so a long thread's latest episode,
//! selection and pending request stay visible.

use orbyn_contracts::{SessionContextRestore, ThreadEvent};
use serde_json::Value;

use crate::store::Store;

use super::{
    EVENT, latest_completed_compaction, parse_episode, read_state_for_episode, restore_event,
};

/// The worker's latest selection state (for SessionWorker.context_restore), using the latest
/// completed compaction episode as the current one.
pub(crate) fn read_state(events: &[ThreadEvent]) -> Option<SessionContextRestore> {
    let latest = latest_completed_compaction(events)?;
    read_state_at(events, latest)
}

/// The worker's latest selection state read from durable rows: the newest compacted row (no
/// first-5,000-events scan) and the filtered/paged crew.context_restore rows. Used by restart
/// reconciliation so a long thread's latest episode and selection stay visible.
pub(crate) fn read_state_from_store(
    store: &Store,
    thread_id: &str,
) -> Option<SessionContextRestore> {
    let latest = store
        .latest_custom_event_row(thread_id, "context.compacted")
        .ok()
        .flatten()?
        .seq;
    let mut events = Vec::new();
    let mut after = 0;
    loop {
        let page = store
            .custom_events_after(thread_id, EVENT, after, 1_000)
            .ok()?;
        let Some(last) = page.last().map(|row| row.seq) else {
            break;
        };
        events.extend(page);
        after = last;
    }
    read_state_at(&events, latest)
}

fn read_state_at(events: &[ThreadEvent], latest: i64) -> Option<SessionContextRestore> {
    // The newest selection event overall wins. A pending or superseded selection on an older
    // episode still reads (as superseded) so the UI can show why it did not apply; an older applied/
    // cancelled/unavailable selection is history and the current episode has no state yet.
    let newest = events.iter().rev().find_map(|row| {
        let value = restore_event(row)?;
        let state = value.get("state").and_then(Value::as_str)?;
        let episode = value
            .get("episode")
            .and_then(Value::as_str)
            .and_then(parse_episode)?;
        Some((episode, state))
    });
    match newest {
        Some((episode, state))
            if episode != latest && matches!(state, "requested" | "superseded") =>
        {
            read_state_for_episode(events, episode, Some(latest), None)
        }
        _ => read_state_for_episode(events, latest, Some(latest), None),
    }
}
