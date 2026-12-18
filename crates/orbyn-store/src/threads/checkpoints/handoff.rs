//! Build bounded conversation context for a new engine session.

use orbyn_contracts::{AgUiEvent, Thread};
use rusqlite::params;

use crate::util::{new_id, now};

use super::HANDOFF_BUDGET_CHARS;
use crate::Store;
use crate::error::Result;

impl Store {
    /// A side conversation gets an independent, supervised session. Snapshot
    /// only visible message text, never a live engine id, approvals or run events.
    /// Reading the search index and creating the child in one transaction keeps
    /// a streaming parent from changing the selected text halfway through.
    pub fn create_side_chat(&self, parent: &Thread, title: &str) -> Result<Thread> {
        let id = new_id();
        self.commit(|tx, _| {
            let mut query = tx.prepare(
                "SELECT role, substr(text, -?2) FROM thread_messages
                 WHERE thread_id = ?1 AND role IN ('user', 'assistant') AND text <> ''
                 ORDER BY seq DESC LIMIT 128",
            )?;
            let mut budget = HANDOFF_BUDGET_CHARS;
            let mut lines = Vec::new();
            let mut rows = query.query(params![parent.id, budget as i64])?;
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
        let mut roles = std::collections::HashMap::new();
        let mut lines: Vec<(String, String)> = Vec::new();
        let mut cursor = 0;
        'log: loop {
            let batch = self.events_after(thread_id, cursor, 500)?;
            let Some(last) = batch.last() else { break };
            cursor = last.seq;
            for event in batch {
                if event.seq > through {
                    break 'log;
                }
                if event
                    .run_id
                    .as_ref()
                    .is_some_and(|id| excluded.contains(id))
                {
                    continue;
                }
                match event.event {
                    AgUiEvent::TextMessageStart { message_id, role } => {
                        roles.insert(message_id, role);
                    }
                    AgUiEvent::TextMessageContent { message_id, delta } => {
                        let role = roles.get(&message_id).cloned().unwrap_or_default();
                        match lines.last_mut() {
                            Some((id, text)) if *id == message_id => text.push_str(&delta),
                            _ => lines.push((message_id, format!("{role}: {delta}"))),
                        }
                    }
                    _ => {}
                }
            }
        }
        let text = lines
            .into_iter()
            .map(|(_, line)| line)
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
}
