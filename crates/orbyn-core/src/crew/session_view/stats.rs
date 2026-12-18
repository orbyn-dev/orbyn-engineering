//! S4 per-session stats for the session view: reuse the usage-session aggregation (one
//! definition of turns, steps, cache hit and decode speed) and the recorded effective
//! `engine.selection`; never infer a missing value and never borrow a parent's or child's.

use std::collections::BTreeMap;

use orbyn_contracts::{
    AgUiEvent, ModelSelection, SessionStats, SessionWorker, ThreadEvent, UsageSessionRow,
};

use crate::app::Core;

fn trimmed(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// The latest recorded `engine.selection` for one thread: the model, effort and options the
/// last actual turn on that thread sent.
fn selection_of(events: Option<&[ThreadEvent]>) -> Option<ModelSelection> {
    events?.iter().rev().find_map(|row| match &row.event {
        AgUiEvent::Custom { name, value } if name == "engine.selection" => {
            serde_json::from_value(value.clone()).ok()
        }
        _ => None,
    })
}

fn effective(selection: Option<ModelSelection>) -> (Option<String>, Option<String>) {
    match selection {
        Some(selection) => (trimmed(selection.model), trimmed(selection.effort)),
        None => (None, None),
    }
}

fn from_row(row: &UsageSessionRow, selection: Option<ModelSelection>) -> SessionStats {
    let (effective_model, effective_effort) = effective(selection);
    SessionStats {
        turns: row.turns,
        steps_completed: row.steps,
        cache_hit_percent: row.cache_hit.map(|hit| (hit * 100.0).clamp(0.0, 100.0)),
        cache_read_tokens: row.cache_read_tokens,
        cache_write_tokens: row.cache_write_tokens,
        tokens_per_second: row.speed_tokens_per_second,
        effective_model,
        effective_effort,
        measured_zero: row.measured_zero,
        unknown: row.unknown,
    }
}

fn measured_zero(selection: Option<ModelSelection>) -> SessionStats {
    let (effective_model, effective_effort) = effective(selection);
    SessionStats {
        turns: Some(0),
        steps_completed: Some(0),
        cache_hit_percent: None,
        cache_read_tokens: None,
        cache_write_tokens: None,
        tokens_per_second: None,
        effective_model,
        effective_effort,
        measured_zero: true,
        unknown: false,
    }
}

fn stats_for(
    core: &Core,
    rows: &BTreeMap<&str, &UsageSessionRow>,
    thread: &str,
    events: Option<&[ThreadEvent]>,
) -> Option<SessionStats> {
    let selection = selection_of(events);
    if let Some(row) = rows.get(thread) {
        return Some(from_row(row, selection));
    }
    // A known thread with no runs is a measured zero, like `/api/usage/sessions`; a thread with
    // runs is always in the rows map, so absence here cannot hide unknown usage.
    core.store
        .thread(thread)
        .ok()
        .map(|_| measured_zero(selection))
}

/// Fill each worker's stats from its own thread, and return the selected thread's stats. A
/// worker without a thread keeps `None`; a failed usage read leaves every reading absent.
pub(super) fn apply(
    core: &Core,
    selected_thread: &str,
    events_by_thread: &BTreeMap<String, Vec<ThreadEvent>>,
    workers: &mut [SessionWorker],
) -> Option<SessionStats> {
    let page = core.usage.session_page(&core.store, None, None).ok()?;
    let rows: BTreeMap<&str, &UsageSessionRow> = page
        .sessions
        .iter()
        .map(|row| (row.thread_id.as_str(), row))
        .collect();
    for worker in workers.iter_mut() {
        let Some(thread) = worker.worker_thread_id.as_deref() else {
            continue;
        };
        worker.stats = stats_for(
            core,
            &rows,
            thread,
            events_by_thread.get(thread).map(Vec::as_slice),
        );
    }
    stats_for(
        core,
        &rows,
        selected_thread,
        events_by_thread.get(selected_thread).map(Vec::as_slice),
    )
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{ModelSelection, UsageSessionRow};
    use serde_json::json;

    use super::*;

    fn row() -> UsageSessionRow {
        UsageSessionRow {
            thread_id: "thread-1".into(),
            project_id: "project-1".into(),
            title: "Worker".into(),
            bot: Some("Builder".into()),
            engine: "claude".into(),
            account: "claude".into(),
            session: Some("session-1".into()),
            turns: Some(6),
            steps: Some(141),
            cumulative_tokens: Some(8_049_685),
            uncached_input_tokens: Some(1_000_000),
            cache_read_tokens: Some(6_000_000),
            cache_write_tokens: Some(1_000_000),
            output_tokens: Some(49_685),
            cache_hit: Some(0.75),
            unknown_requests: 0,
            speed_tokens_per_second: Some(65.0),
            context_used_tokens: Some(50_000),
            context_window_tokens: Some(200_000),
            context_percent: Some(25.0),
            last_at: "2026-12-17T01:00:00Z".into(),
            measured_zero: false,
            unknown: false,
        }
    }

    fn selection() -> ModelSelection {
        ModelSelection {
            model: Some("claude-sonnet-4-6".into()),
            effort: Some("high".into()),
            options: Default::default(),
        }
    }

    #[test]
    fn measured_usage_maps_counts_rates_percent_and_effective_selection() {
        let stats = from_row(&row(), Some(selection()));
        assert_eq!(stats.turns, Some(6));
        assert_eq!(stats.steps_completed, Some(141));
        assert_eq!(
            stats.cache_hit_percent,
            Some(75.0),
            "fraction becomes 0..100"
        );
        assert_eq!(stats.cache_read_tokens, Some(6_000_000));
        assert_eq!(stats.cache_write_tokens, Some(1_000_000));
        assert_eq!(stats.tokens_per_second, Some(65.0));
        assert_eq!(stats.effective_model.as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(stats.effective_effort.as_deref(), Some("high"));
        assert!(!stats.measured_zero);
        assert!(!stats.unknown);
    }

    #[test]
    fn unknown_or_absent_usage_stays_absent_never_zero() {
        let mut unknown = row();
        unknown.turns = None;
        unknown.steps = None;
        unknown.cache_hit = None;
        unknown.cache_read_tokens = None;
        unknown.cache_write_tokens = None;
        unknown.speed_tokens_per_second = None;
        unknown.unknown = true;
        let stats = from_row(&unknown, None);
        assert!(stats.turns.is_none());
        assert!(stats.steps_completed.is_none());
        assert!(stats.cache_hit_percent.is_none());
        assert!(stats.tokens_per_second.is_none());
        assert!(
            stats.effective_model.is_none(),
            "no selection is not inferred"
        );
        assert!(stats.effective_effort.is_none());
        assert!(stats.unknown);
        assert!(!stats.measured_zero);
    }

    #[test]
    fn a_known_thread_with_no_runs_is_measured_zero_only_for_counts() {
        let stats = measured_zero(None);
        assert_eq!(stats.turns, Some(0));
        assert_eq!(stats.steps_completed, Some(0));
        assert!(stats.cache_hit_percent.is_none());
        assert!(stats.cache_read_tokens.is_none());
        assert!(stats.tokens_per_second.is_none());
        assert!(stats.measured_zero);
        assert!(!stats.unknown);
    }

    #[test]
    fn the_latest_selection_wins_and_empty_values_are_not_a_reading() {
        let events = vec![
            ThreadEvent {
                seq: 1,
                thread_id: "thread-1".into(),
                run_id: None,
                ts: "2026-12-17T00:00:00Z".into(),
                event: AgUiEvent::Custom {
                    name: "engine.selection".into(),
                    value: json!({ "model": "old-model", "effort": "low" }),
                },
            },
            ThreadEvent {
                seq: 2,
                thread_id: "thread-1".into(),
                run_id: None,
                ts: "2026-12-17T00:01:00Z".into(),
                event: AgUiEvent::Custom {
                    name: "engine.selection".into(),
                    value: json!({ "model": "  ", "effort": "max" }),
                },
            },
        ];
        let selection = selection_of(Some(events.as_slice())).expect("selection");
        let (model, effort) = effective(Some(selection));
        assert!(
            model.is_none(),
            "a blank model is absent, not an empty model"
        );
        assert_eq!(effort.as_deref(), Some("max"));
        assert!(selection_of(None).is_none());
    }
}
