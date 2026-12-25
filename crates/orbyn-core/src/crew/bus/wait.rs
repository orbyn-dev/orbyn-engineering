//! `crew_ask`: a question that waits for its answer, at most 40 seconds (SPEC.md section 4).
//! With no answer in time it returns `pending`, and the answer arrives later as a message. An
//! answer posted while the asker waits comes back to the asker itself and is not sent again.

use std::sync::Arc;
use std::time::Duration;

use orbyn_contracts::{CrewError, CrewMessage, CrewObject};
use serde_json::{Value, json};
use tokio::time::Instant;

use super::deliver::wrap;
use super::rules::answer_to;
use super::{ASK_TOOL, Sender};
use crate::app::Core;
use crate::crew::leases::internal;
use crate::tools::mcp::McpBinding;

/// Stops waiting for a question when the ask ends however it ends, even if its call is dropped
/// (the tool's time budget) or fails.
struct Waiting<'a>(&'a Core, String);

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.stop_waiting(&self.1);
    }
}

/// The longest `crew_ask` waits, and how long it waits when it is not told.
const LONGEST_WAIT: u32 = 40;

/// How long one `wait_seconds` second lasts. A test build makes it a minute so a loaded machine cannot end an ask's wait before the
/// test's own answerer posts; the tests end their asks by an answer or the run ending, not by this clock. A compile-time pin keeps
/// production at one real second.
#[cfg(not(test))]
const ASK_SECOND: Duration = Duration::from_secs(1);
#[cfg(test)]
const ASK_SECOND: Duration = Duration::from_secs(60);

#[cfg(not(test))]
const _: () = assert!(ASK_SECOND.as_secs() == 1 && ASK_SECOND.subsec_nanos() == 0);

impl Core {
    /// `crew_ask`.
    pub async fn crew_ask_tool(
        self: &Arc<Self>,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        let sent = self.send_crew_message(binding, args, ASK_TOOL).await?;
        let asker = &sent.who;
        let question = sent.message.id.as_str().to_owned();
        let address = if asker.is_lead() {
            "lead"
        } else {
            asker.member.as_str()
        }
        .to_owned();
        let _waiting = Waiting(self, question.clone());
        let wait = sent
            .message
            .wait_seconds
            .unwrap_or(LONGEST_WAIT)
            .min(LONGEST_WAIT);
        let deadline = Instant::now() + ASK_SECOND * wait;
        let crew = asker.crew_id.as_str().to_owned();
        let outcome = loop {
            let notified = self.crew.bus.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some(answer) = self.answer_for(&crew, &question, &address)? {
                break Some(answer);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            // The asker's own run ending ends the wait (H7). The question was posted, so the
            // ask still answers: it is pending.
            if left.is_zero() || self.asker_run_ended(asker) {
                break None;
            }
            let _ = tokio::time::timeout(left, notified).await;
        };
        // Stop waiting under the lock, then look once more: an answer posted just now was
        // counted as returned here, so it must not be lost.
        let _bus = self.crew.bus.lock.lock().await;
        self.stop_waiting(&question);
        let answer = match outcome {
            Some(answer) => Some(answer),
            None => self.answer_for(&crew, &question, &address)?,
        };
        Ok(match answer {
            Some(answer) => self.answered_view(&question, &answer, !asker.is_lead()),
            None => json!({
                "state": "pending",
                "question": question,
                "note": "No answer yet. It arrives later as a message.",
            }),
        })
    }

    fn asker_run_ended(&self, asker: &Sender) -> bool {
        asker.task.as_deref().is_some_and(|task| {
            self.store
                .crew_task(task)
                .ok()
                .flatten()
                .is_none_or(|row| crate::crew::lifecycle::is_final(&row.state))
        })
    }

    /// What `crew_ask` returns for an answer. The text passes the same check on the way out as
    /// any message to a worker, against the keys as they are now: a key added since the answer
    /// was posted counts. Fails closed if answer-key needles cannot be read while `guard` is true.
    pub(crate) fn answered_view(&self, question: &str, answer: &CrewMessage, guard: bool) -> Value {
        let needles = if guard {
            match self.crew_key_needles(answer.crew_id.as_str()) {
                Ok(needles) => needles,
                Err(error) => {
                    tracing::warn!(
                        %error,
                        crew_id = %answer.crew_id,
                        question,
                        "could not load crew answer-key needles; withholding answer"
                    );
                    return json!({
                        "state": "answered",
                        "question": question,
                        "withheld": true,
                        "delivered_as": "A crew message for you was withheld because the answer-key guard could not be verified. Ask the lead if you need it.",
                    });
                }
            }
        } else {
            Vec::new()
        };
        let (text, withheld) = self.outbound(answer, guard, &needles);
        if withheld {
            return json!({
                "state": "answered",
                "question": question,
                "withheld": true,
                "delivered_as": text,
            });
        }
        json!({
            "state": "answered",
            "question": question,
            "answer": CrewObject::Message(answer.clone()).to_value(),
            "delivered_as": wrap(answer),
        })
    }

    fn stop_waiting(&self, question: &str) {
        if let Ok(mut waiting) = self.crew.bus.waiting.lock() {
            waiting.remove(question);
        }
    }

    fn answer_for(
        &self,
        crew: &str,
        question: &str,
        asker: &str,
    ) -> Result<Option<CrewMessage>, CrewError> {
        let log = self.store.crew_messages_in_crew(crew).map_err(internal)?;
        Ok(answer_to(log.iter().map(|(_, m)| m), question, asker).cloned())
    }
}
