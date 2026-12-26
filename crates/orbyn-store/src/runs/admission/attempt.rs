//! A send key belongs to one reviewed request. Only a committed admission can replay.
use crate::{
    Store,
    error::{CoreError, Result},
    util::sha256_hex,
};
use orbyn_contracts::{QueuedMessage, Run};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Serialize, de::DeserializeOwned};

pub struct SendAttempt {
    key: String,
    digest: String,
}

impl SendAttempt {
    pub fn new(key: &str, operation: &str, body: &impl Serialize) -> Result<Self> {
        if key.is_empty()
            || key.len() > 128
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return Err(CoreError::Invalid("Invalid Idempotency-Key.".into()));
        }
        Ok(Self {
            key: key.to_owned(),
            digest: sha256_hex(&serde_json::to_vec(&(operation, body))?),
        })
    }

    pub(crate) fn read<T: DeserializeOwned>(
        &self,
        db: &Connection,
        thread: &str,
    ) -> Result<Option<T>> {
        let found: Option<(String, String)> = db.query_row(
            "SELECT digest, receipt FROM send_attempts WHERE thread_id = ?1 AND attempt_key = ?2",
            params![thread, self.key], |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?;
        let Some((digest, receipt)) = found else {
            return Ok(None);
        };
        if digest != self.digest {
            return Err(CoreError::Stale(
                "This send key belongs to another message.".into(),
            ));
        }
        Ok(Some(serde_json::from_str(&receipt)?))
    }

    pub(crate) fn save(
        &self,
        tx: &Transaction<'_>,
        thread: &str,
        receipt: &impl Serialize,
    ) -> Result<()> {
        tx.execute(
            "INSERT INTO send_attempts (thread_id, attempt_key, digest, receipt) VALUES (?1, ?2, ?3, ?4)",
            params![thread, self.key, self.digest, serde_json::to_string(receipt)?],
        )?;
        Ok(())
    }

    pub fn replay_run(&self, store: &Store, thread: &str) -> Result<Option<Run>> {
        self.read(&store.reader(), thread)
    }

    pub fn replay_queue(
        &self,
        store: &Store,
        thread: &str,
        prompt: &str,
    ) -> Result<Option<QueuedMessage>> {
        self.read_queue(&store.reader(), thread, prompt)
    }

    pub(crate) fn read_queue(
        &self,
        db: &Connection,
        thread: &str,
        prompt: &str,
    ) -> Result<Option<QueuedMessage>> {
        let mut message = self.read::<QueuedMessage>(db, thread)?;
        if let Some(message) = &mut message {
            message.prompt = prompt.to_owned();
        }
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Admission,
        tests::{fixture, seed_attachment},
    };

    #[test]
    fn keyed_run_replays_after_restart_and_distinct_sends_stay_distinct() {
        let f = fixture();
        seed_attachment(&f.store, &f.thread, "shot");
        let ids = ["shot".to_owned()];
        let send = |db: &Store, attempt: &SendAttempt| {
            db.admit_prepared_once(
                Admission {
                    thread_id: &f.thread,
                    prompt: "ask",
                    actor: "user",
                },
                &ids,
                None,
                Some(attempt),
            )
        };
        let key = SendAttempt::new("first", "runs", &("ask", &ids)).unwrap();
        let (first, replay) = send(&f.store, &key).unwrap();
        assert!(!replay);
        assert!(f.store.remove_attachment("shot").is_err());
        f.store
            .finish_run(&first.id, orbyn_contracts::RunState::Failed, Some("done"))
            .unwrap();
        drop(f.store);
        let db = Store::open(&f.path, "epoch-b").unwrap();
        let (again, replay) = send(&db, &key).unwrap();
        assert!(replay);
        assert_eq!(first.id, again.id);
        let changed = SendAttempt::new("first", "runs", &("different", &ids)).unwrap();
        assert!(matches!(
            changed.replay_run(&db, &f.thread),
            Err(CoreError::Stale(_))
        ));
        let next = SendAttempt::new("second", "runs", &("ask", &ids)).unwrap();
        assert_ne!(first.id, send(&db, &next).unwrap().0.id);
    }

    #[test]
    fn concurrent_queue_retries_replay_the_receipt_after_promotion() {
        let f = fixture();
        let key = SendAttempt::new("queue-1", "queue", &"ask").unwrap();
        let send = || {
            f.store
                .enqueue_once(&f.thread, "ask", &[], &Default::default(), &key)
                .unwrap()
        };
        let (a, b) = std::thread::scope(|s| {
            let first = s.spawn(send);
            let second = send();
            (first.join().unwrap(), second)
        });
        assert_ne!(a.1, b.1);
        assert_eq!(a.0, b.0);
        assert!(f.store.admit_next(&f.thread, "user").unwrap().is_some());
        assert_eq!(send(), (a.0, true));
        assert!(f.store.list_queue(&f.thread).unwrap().is_empty());
        let changed = SendAttempt::new("queue-1", "runs", &"ask").unwrap();
        assert!(matches!(
            changed.replay_run(&f.store, &f.thread),
            Err(CoreError::Stale(_))
        ));
    }
}
