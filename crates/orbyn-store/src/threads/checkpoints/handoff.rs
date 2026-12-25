//! Build bounded conversation context for a new engine session.

use std::collections::{HashMap, HashSet};

use orbyn_contracts::{AgUiEvent, HistoricalItem, HistoricalItemKind, ThreadEvent};
use rusqlite::{OptionalExtension, params};

use super::HANDOFF_BUDGET_CHARS;
use super::budget::HandoffBudget;
use super::selector::{SelectedHistory, extract_historical_items, select_history};
use crate::error::Result;
use crate::{Store, event_row};

fn rewound_through(event: &ThreadEvent) -> Option<i64> {
    let AgUiEvent::Custom { name, value } = &event.event else {
        return None;
    };
    if name != "thread.rewound" {
        return None;
    }
    value.get("through").and_then(serde_json::Value::as_i64)
}

impl Store {
    /// Candidate handoff events up to `through`, respecting `/clear`, rewinds,
    /// cancelled runs, and `excluded_runs`.
    pub fn effective_handoff_events(
        &self,
        thread_id: &str,
        through: i64,
        excluded_runs: &[String],
    ) -> Result<Vec<ThreadEvent>> {
        self.effective_handoff_events_with_clear(thread_id, through, excluded_runs)
            .map(|(_, events)| events)
    }

    pub(super) fn effective_handoff_events_with_clear(
        &self,
        thread_id: &str,
        through: i64,
        excluded_runs: &[String],
    ) -> Result<(i64, Vec<ThreadEvent>)> {
        if through <= 0 {
            return Ok((0, Vec::new()));
        }
        let conn = self.reader();
        let clear_seq: i64 = conn
            .query_row(
                "SELECT MAX(seq) FROM thread_events
                 WHERE thread_id = ?1
                   AND seq <= ?2
                   AND json_valid(event)
                   AND json_extract(event, '$.type') = 'CUSTOM'
                   AND json_extract(event, '$.name') = 'thread.cleared'",
                params![thread_id, through],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()?
            .flatten()
            .unwrap_or(0);

        let excluded: HashSet<&str> = excluded_runs.iter().map(String::as_str).collect();
        let mut statement = conn.prepare_cached(
            "SELECT te.thread_id, te.seq, te.run_id, te.ts, te.event
             FROM thread_events te
             LEFT JOIN runs r ON r.id = te.run_id
             WHERE te.thread_id = ?1
               AND te.seq > ?2
               AND te.seq <= ?3
               AND (r.state IS NULL OR r.state <> 'cancelled')
             ORDER BY te.seq ASC",
        )?;
        let rows = statement.query_map(params![thread_id, clear_seq, through], event_row)?;
        let mut events = Vec::new();
        for row in rows {
            let event = row?;
            if event
                .run_id
                .as_deref()
                .is_some_and(|id| excluded.contains(id))
            {
                continue;
            }
            events.push(event);
        }

        let mut min_through = i64::MAX;
        let mut kept = Vec::with_capacity(events.len());
        for event in events.into_iter().rev() {
            let rewind = rewound_through(&event).filter(|&t| t < event.seq);
            if rewind.is_none() && event.seq <= min_through {
                kept.push(event);
            }
            if let Some(t) = rewind {
                min_through = min_through.min(t);
            }
        }
        kept.reverse();
        Ok((clear_seq, kept))
    }

    /// The conversation up to `through`, within budget, keeping the newest text.
    pub fn handoff_text(&self, thread_id: &str, through: i64) -> Result<String> {
        self.handoff_excluding_runs(thread_id, through, &[])
    }

    pub fn handoff_excluding_runs(
        &self,
        thread_id: &str,
        through: i64,
        excluded: &[String],
    ) -> Result<String> {
        let events = self.effective_handoff_events(thread_id, through, excluded)?;
        let mut roles = HashMap::new();
        let mut lines: Vec<(String, String, String)> = Vec::new();
        for event in events {
            match event.event {
                AgUiEvent::TextMessageStart { message_id, role } => {
                    roles.insert(message_id, role);
                }
                AgUiEvent::TextMessageContent { message_id, delta } => {
                    let role = roles.get(&message_id).cloned().unwrap_or_default();
                    match lines.last_mut() {
                        Some((id, _, body)) if *id == message_id => body.push_str(&delta),
                        _ => lines.push((message_id, role, delta)),
                    }
                }
                _ => {}
            }
        }
        let text = lines
            .into_iter()
            .filter(|(_, role, body)| !crate::threads::is_internal_chief_nudge_text(role, body))
            .map(|(_, role, body)| format!("{role}: {body}"))
            .collect::<Vec<_>>()
            .join("\n");
        let count = text.chars().count();
        Ok(if count > HANDOFF_BUDGET_CHARS {
            text.chars().skip(count - HANDOFF_BUDGET_CHARS).collect()
        } else {
            text
        })
    }

    /// Everything logged so far, up to the handoff budget.
    pub fn recovery_handoff(&self, thread_id: &str) -> Result<String> {
        self.handoff_text(thread_id, self.latest_seq(thread_id)?)
    }

    /// Extracts typed historical items up to `through`, respecting `/clear`,
    /// rewinds, cancelled runs, and `excluded_runs`.
    pub fn extract_thread_historical_items(
        &self,
        thread_id: &str,
        through: i64,
        excluded_runs: &[String],
    ) -> Result<Vec<HistoricalItem>> {
        let events = self.effective_handoff_events(thread_id, through, excluded_runs)?;
        Ok(extract_historical_items(thread_id, &events))
    }

    /// Builds a priority-selected, budget-bounded structured handoff up to `through`.
    pub fn build_selected_handoff(
        &self,
        thread_id: &str,
        through: i64,
        excluded_runs: &[String],
        budget: &HandoffBudget,
    ) -> Result<SelectedHistory> {
        let items = self.extract_thread_historical_items(thread_id, through, excluded_runs)?;
        let mut pinned_constraints = Vec::new();
        let mut active_plan: Option<HistoricalItem> = None;
        let mut candidates = Vec::with_capacity(items.len());
        for item in items {
            match item.kind {
                HistoricalItemKind::PinnedConstraint => pinned_constraints.push(item),
                HistoricalItemKind::ActivePlan => active_plan = Some(item),
                _ => candidates.push(item),
            }
        }
        Ok(select_history(
            thread_id,
            &candidates,
            &pinned_constraints,
            active_plan.as_ref(),
            budget,
        ))
    }
}
