//! Questions an engine puts to the person. The row is durable; the waiter is the
//! engine's blocked request, which hears the answer, or nothing on a dismissal.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts::{Question, QuestionRequest, QuestionState};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::error::{CoreError, Result};
use crate::store::Store;
use crate::util::new_id;

pub type Answers = BTreeMap<String, Vec<String>>;

/// `None` means dismissed, expired, or the run ended.
type Reply = oneshot::Sender<Option<Answers>>;

pub struct QuestionDesk {
    store: Arc<Store>,
    timeout: Duration,
    waiters: Mutex<HashMap<String, Reply>>,
}

impl QuestionDesk {
    pub fn new(store: Arc<Store>, timeout: Duration) -> Self {
        Self {
            store,
            timeout,
            waiters: Mutex::new(HashMap::new()),
        }
    }

    /// Opens a question and waits for the person. Anything but an answer, a
    /// failed write included, comes back as `None`.
    pub async fn ask(&self, run_id: &str, questions: Vec<Question>) -> Option<Answers> {
        self.ask_with_wait(run_id, questions, None, |_| {}).await
    }

    /// Like [`ask`](Self::ask), invoking `on_wait(true)` once the pending question row
    /// is durably open and `on_wait(false)` immediately when the wait ends or is dropped.
    pub async fn ask_with_wait<F>(
        &self,
        run_id: &str,
        questions: Vec<Question>,
        cancel: Option<&CancellationToken>,
        on_wait: F,
    ) -> Option<Answers>
    where
        F: Fn(bool) + Send + Sync,
    {
        // The waiter must exist before the row does, or a fast answer is lost.
        let id = new_id();
        let (reply, answer) = oneshot::channel();
        self.lock().insert(id.clone(), reply);
        if let Err(error) = self.store.create_question(&id, run_id, &questions) {
            tracing::debug!(%error, "could not open a question");
            self.lock().remove(&id);
            return None;
        }
        on_wait(true);
        let _wait_notify = QuestionWaitGuard { on_wait: &on_wait };
        let (answered, withdrawn) = match cancel {
            Some(cancel) => tokio::select! {
                biased;
                result = tokio::time::timeout(self.timeout, answer) => {
                    (Some(result), false)
                }
                () = cancel.cancelled() => (None, true),
            },
            None => (
                Some(tokio::time::timeout(self.timeout, answer).await),
                false,
            ),
        };
        match (answered, withdrawn) {
            (Some(Ok(Ok(answers))), _) => answers,
            _ => {
                self.lock().remove(&id);
                let (state, actor) = if withdrawn {
                    (QuestionState::Dismissed, "system:engine")
                } else {
                    (QuestionState::Expired, "system:timeout")
                };
                let _ = self.store.settle_question(&id, state, None, None, actor);
                None
            }
        }
    }

    pub fn answer(
        &self,
        id: &str,
        answers: Answers,
        attachments: BTreeMap<String, Vec<String>>,
        actor: &str,
    ) -> Result<QuestionRequest> {
        let request = self.store.question(id)?;
        let held = self.store.list_attachments(&request.thread_id)?;
        for (key, values) in &answers {
            let question = request
                .questions
                .iter()
                .find(|question| question.id == *key)
                .ok_or_else(|| {
                    CoreError::Invalid("That question is not part of this request.".into())
                })?;
            if values.len() > 1 && !question.multi_select {
                return Err(CoreError::Invalid("That question takes one answer.".into()));
            }
        }
        if request
            .questions
            .iter()
            .any(|question| !answers.contains_key(&question.id))
        {
            return Err(CoreError::Invalid("Answer every question.".into()));
        }
        for (key, files) in &attachments {
            if !request.questions.iter().any(|question| question.id == *key) {
                return Err(CoreError::Invalid(
                    "That question is not part of this request.".into(),
                ));
            }
            for file in files {
                if !held.iter().any(|(attachment, _)| attachment.id == *file) {
                    return Err(CoreError::Invalid(
                        "That file is not part of this thread.".into(),
                    ));
                }
            }
        }
        let settled = self.store.settle_question(
            id,
            QuestionState::Answered,
            Some(&answers),
            Some(&attachments),
            actor,
        )?;
        self.wake(id, Some(answers));
        Ok(settled)
    }

    pub fn dismiss(&self, id: &str, actor: &str) -> Result<QuestionRequest> {
        let settled =
            self.store
                .settle_question(id, QuestionState::Dismissed, None, None, actor)?;
        self.wake(id, None);
        Ok(settled)
    }

    /// Closes every open question of a run so a blocked engine can stop.
    pub fn expire_run(&self, thread_id: &str, run_id: &str, actor: &str) -> Result<()> {
        let open = self
            .store
            .list_questions(Some(thread_id), Some(QuestionState::Pending))?;
        for request in open.into_iter().filter(|request| request.run_id == run_id) {
            match self
                .store
                .settle_question(&request.id, QuestionState::Expired, None, None, actor)
            {
                Ok(_) | Err(CoreError::QuestionClosed(_)) => self.wake(&request.id, None),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn wake(&self, id: &str, answers: Option<Answers>) {
        if let Some(reply) = self.lock().remove(id) {
            let _ = reply.send(answers);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Reply>> {
        self.waiters
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Calls `on_wait(false)` when a pending question wait settles or is dropped.
struct QuestionWaitGuard<'a, F: Fn(bool)> {
    on_wait: &'a F,
}

impl<F: Fn(bool)> Drop for QuestionWaitGuard<'_, F> {
    fn drop(&mut self) {
        (self.on_wait)(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::governance::approvals::tests::fixture;

    #[tokio::test]
    async fn a_withdrawn_question_is_dismissed_and_returns_no_answer() {
        let f = fixture();
        let desk = QuestionDesk::new(f.store.clone(), Duration::from_secs(30));
        let cancel = CancellationToken::new();
        let (run_id, cancellation) = (f.scope.run_id.clone(), cancel.clone());
        let waiting = tokio::spawn(async move {
            let questions = vec![Question {
                id: "q".into(),
                header: "Q".into(),
                question: "Proceed?".into(),
                options: Vec::new(),
                multi_select: false,
                allow_other: false,
                secret: false,
            }];
            desk.ask_with_wait(&run_id, questions, Some(&cancellation), |_| {})
                .await
        });
        let pending = crate::testing::poll_until(Duration::from_secs(2), || {
            f.store
                .list_questions(Some(&f.scope.thread_id), Some(QuestionState::Pending))
                .unwrap()
                .into_iter()
                .next()
        })
        .await
        .unwrap();
        cancel.cancel();
        assert!(waiting.await.unwrap().is_none());
        let settled = f.store.question(&pending.id).unwrap();
        assert_eq!(settled.state, QuestionState::Dismissed);
        assert_eq!(settled.decided_by.as_deref(), Some("system:engine"));
    }
}
