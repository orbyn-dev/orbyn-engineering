//! Build bounded conversation context for a new engine session.

use orbyn_contracts::AgUiEvent;

use super::HANDOFF_BUDGET_CHARS;
use crate::Store;
use crate::error::Result;

impl Store {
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
