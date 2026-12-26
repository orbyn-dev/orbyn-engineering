//! Build bounded conversation context for a new engine session.

use std::collections::{HashMap, HashSet};

use orbyn_contracts::{AgUiEvent, HistoricalItem, HistoricalItemKind, Thread, ThreadEvent};
use rusqlite::{OptionalExtension, params};

use super::HANDOFF_BUDGET_CHARS;
use super::budget::HandoffBudget;
use super::selector::{SelectedHistory, extract_historical_items, select_history};
use crate::error::Result;
use crate::util::{new_id, now};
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
    /// A side conversation gets an independent, supervised session. Snapshot
    /// only visible message text, never a live engine id, approvals or run events.
    /// Reading the search index and creating the child in one transaction keeps
    /// a streaming parent from changing the selected text halfway through.
    pub fn create_side_chat(&self, parent: &Thread, title: &str) -> Result<Thread> {
        let id = new_id();
        self.commit(|tx, _| {
            let mut query = tx.prepare(
                "SELECT m.role, substr(m.text, -?2) FROM thread_messages m
                 LEFT JOIN runs r ON r.id = m.run_key
                 WHERE m.thread_id = ?1 AND m.role IN ('user', 'assistant') AND m.text <> ''
                   AND (r.state IS NULL OR r.state <> 'cancelled')
                   AND m.seq > COALESCE((
                       SELECT MAX(seq) FROM thread_events
                       WHERE thread_id = ?1 AND json_valid(event)
                         AND json_extract(event, '$.type') = 'CUSTOM'
                         AND json_extract(event, '$.name') = 'thread.cleared'
                   ), 0)
                   AND NOT (m.role = 'user' AND LTRIM(m.text, ?3) GLOB ?4)
                 ORDER BY m.seq DESC LIMIT 128",
            )?;
            let mut budget = HANDOFF_BUDGET_CHARS;
            let mut lines = Vec::new();
            // Match trim_start on the full prompt before SQL clips its tail or counts rows.
            const WHITESPACE: &str = concat!(
                "\t\n\x0b\x0c\r \u{85}\u{a0}\u{1680}\u{2000}\u{2001}\u{2002}\u{2003}",
                "\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}",
                "\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}",
            );
            let nudge = format!("{}*", crate::threads::CHIEF_NUDGE_TAG_PREFIX);
            let mut rows = query.query(params![parent.id, budget as i64, WHITESPACE, nudge])?;
            while let Some(row) = rows.next()? {
                let role: String = row.get(0)?;
                let text: String = row.get(1)?;
                let prefix = format!("{role}: ");
                let cost = prefix.len() + usize::from(!lines.is_empty());
                if budget <= cost {
                    break;
                }
                let len = text.chars().count();
                let keep = len.min(budget - cost);
                let tail: String = text.chars().skip(len - keep).collect();
                lines.push(format!("{prefix}{tail}"));
                budget -= cost + keep;
            }
            lines.reverse();
            let context = (!lines.is_empty()).then(|| lines.join("\n"));
            // Re-read the parent's binding at insert, refusing a removed or
            // moved project. The side never inherits elevated permissions.
            let inserted = tx.execute(
                "INSERT INTO threads (id, project_id, title, engine, model, cwd, worktree_path,
                    worktree_branch, worktree_base, skill_profile, created_at, updated_at, position,
                    parent_thread_id, relation, handoff, scratch, effort, options, permission_mode)
                 SELECT ?1, project_id, ?2, engine, model, cwd, worktree_path, worktree_branch,
                    worktree_base, skill_profile, ?3, ?3, (SELECT COALESCE(MIN(position), 0) - 1 FROM threads),
                    id, 'side_chat', ?4, scratch, effort, options, 'supervised'
                 FROM threads WHERE id = ?5 AND project_id = ?6 AND removed_project_name IS NULL",
                params![id, title, now(), context, parent.id, parent.project_id],
            )?;
            if inserted != 1 {
                return Err(crate::error::CoreError::NotFound("parent thread".into()));
            }
            Ok(())
        })?;
        self.thread(&id)
    }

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
