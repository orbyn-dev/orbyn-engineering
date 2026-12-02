//! The person's answer to one waiting item, typed for them without opening the terminal.
//!
//! The service writes what the person chose, and one Enter, to the pty of the terminal the item belongs to, exactly as typed
//! text would arrive over the terminal socket, so the watcher clears the item as `input` through the path that already exists.
//! A secret is never answered here: its text would travel through the service. Neither the text nor the choice is stored,
//! logged or put in the audit row, which names the thread, terminal, item and kind only.

use std::time::{Duration, Instant};

use orbyn_contracts::{TerminalAnswerYesNo, TerminalAttentionAnswer, TerminalAttentionKind};
use serde_json::json;

use super::{Notice, lock};
use crate::app::Core;
use crate::error::{CoreError, Result};

/// The longest text one answer may carry.
pub(crate) const MAX_ANSWER_BYTES: usize = 4096;
/// How many answers one thread takes in one window.
pub(crate) const ANSWERS_PER_WINDOW: usize = 10;
pub(crate) const WINDOW: Duration = Duration::from_secs(60);

fn invalid(message: &str) -> CoreError {
    CoreError::Invalid(message.into())
}

/// What the answer is, once its shape is checked: the text to write before the Enter.
fn typed(answer: &TerminalAttentionAnswer, kind: TerminalAttentionKind) -> Result<String> {
    match (&answer.text, answer.yes_no) {
        (Some(text), None) => {
            if text.is_empty() {
                return Err(invalid("Answer with text or yes or no."));
            }
            if text.len() > MAX_ANSWER_BYTES {
                return Err(invalid("That answer is too long."));
            }
            if text.chars().any(char::is_control) {
                return Err(invalid("That answer has control characters."));
            }
            Ok(text.clone())
        }
        (None, Some(choice)) => {
            if kind != TerminalAttentionKind::YesNo {
                return Err(invalid("This question takes text."));
            }
            Ok(match choice {
                TerminalAnswerYesNo::Yes => "y",
                TerminalAnswerYesNo::No => "n",
            }
            .to_owned())
        }
        _ => Err(invalid("Answer with text or yes or no.")),
    }
}

impl Core {
    /// Answers the waiting item `answer.item_id` of `terminal` in `thread_id`. The thread, its terminal and the item must exist;
    /// a secret is refused before the text is read, and an item that is no longer waiting is refused rather than guessed at.
    pub fn answer_terminal_attention(
        &self,
        thread_id: &str,
        terminal_id: &str,
        answer: &TerminalAttentionAnswer,
        actor: &str,
    ) -> Result<()> {
        self.store.thread(thread_id)?;
        let session = self
            .terminals
            .named(thread_id, terminal_id)
            .filter(|session| session.is_alive())
            .ok_or_else(|| CoreError::NotFound("terminal".into()))?;
        let kind = self
            .attention
            .open_items(thread_id)
            .into_iter()
            .find_map(|notice| match notice {
                Notice::Waiting {
                    terminal_id: at,
                    id,
                    kind,
                    ..
                } if at == terminal_id && id == answer.item_id => Some(kind),
                _ => None,
            })
            .ok_or_else(|| invalid("That question is not waiting any more."))?;
        if kind == TerminalAttentionKind::Secret {
            return Err(invalid("Open the terminal to answer this one."));
        }
        let mut line = typed(answer, kind)?;
        self.take_answer_slot(thread_id)?;
        // Audited before it is typed, like opening a file in an editor: a store that cannot record the answer must not
        // leave one in the terminal with no row. The row names ids only, so a write that then fails still reads as an attempt.
        self.record_user_audit(
            actor,
            "terminal.attention_answer",
            thread_id,
            thread_id,
            json!({
                "terminal": terminal_id,
                "item": answer.item_id,
                "kind": match kind {
                    TerminalAttentionKind::Question => "question",
                    TerminalAttentionKind::YesNo => "yes_no",
                    TerminalAttentionKind::Secret => "secret",
                },
            }),
        )?;
        line.push('\r');
        let written = session.write(line.as_bytes());
        // The typed line leaves memory as soon as it is written, whatever came of the write.
        line.clear();
        written?;
        Ok(())
    }

    /// Counts one answer against the thread's window, or refuses it.
    pub(super) fn take_answer_slot(&self, thread_id: &str) -> Result<()> {
        let now = Instant::now();
        let mut answers = lock(&self.attention.answers);
        let times = answers.entry(thread_id.to_owned()).or_default();
        times.retain(|at| now.duration_since(*at) < WINDOW);
        if times.len() >= ANSWERS_PER_WINDOW {
            return Err(CoreError::RateLimited(
                "Too many answers just now. Wait a minute, or open the terminal.".into(),
            ));
        }
        times.push(now);
        Ok(())
    }
}
