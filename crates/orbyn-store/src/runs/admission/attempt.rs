//! A send key belongs to one reviewed request. Only a committed admission can replay.
use crate::{
    Store,
    error::{CoreError, Result},
    util::sha256_hex,
};
use orbyn_contracts::{CrewThreadMode, QueuedMessage, Run};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Serialize, de::DeserializeOwned};

pub struct SendAttempt {
    harness: Option<String>,
    key: String,
    digest: String,
    pub(crate) expected: Option<CrewThreadMode>,
    runtime: ChannelMode,
}

#[derive(Clone, Copy, Default)]
pub struct ChannelMode {
    pub enabled: bool,
    pub live: Option<CrewThreadMode>,
}

// ':' is excluded from client idempotency keys. These private receipts share the
// thread's lifetime and contain only a digest, never a model, URL or credential.
fn marker(id: &str) -> String {
    format!(":harness-image:{id}")
}

fn fingerprint(binding: &orbyn_contracts::ExpectedHarness) -> Result<String> {
    Ok(sha256_hex(&serde_json::to_vec(binding)?))
}

fn changed() -> CoreError {
    CoreError::Stale(
        "The image destination changed. Review the conversation and attach again.".into(),
    )
}

impl Store {
    pub fn check_image_destination(
        &self,
        thread: &str,
        ids: &[String],
        selected: Option<&orbyn_contracts::ExpectedHarness>,
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let digest = selected.map(fingerprint).transpose()?;
        let db = self.reader();
        for id in ids {
            let saved: Option<String> = db
                .query_row(
                    "SELECT digest FROM send_attempts WHERE thread_id = ?1 AND attempt_key = ?2",
                    params![thread, marker(id)],
                    |row| row.get(0),
                )
                .optional()?;
            if saved.is_some() && saved != digest {
                return Err(changed());
            }
        }
        Ok(())
    }
}

impl SendAttempt {
    pub fn expecting_harness(
        mut self,
        binding: Option<&orbyn_contracts::ExpectedHarness>,
    ) -> Result<Self> {
        self.harness = binding.map(fingerprint).transpose()?;
        Ok(self)
    }

    pub(crate) fn pin_images(
        &self,
        tx: &Transaction<'_>,
        thread: &str,
        ids: &[String],
    ) -> Result<()> {
        let Some(digest) = &self.harness else {
            return Ok(());
        };
        if ids.is_empty() {
            return Err(changed());
        }
        for id in ids {
            let saved = tx.execute(
                "INSERT INTO send_attempts (thread_id, attempt_key, digest, receipt)
                 SELECT ?1, ?2, ?3, 'null' FROM attachments a JOIN threads t ON t.id = a.thread_id
                 WHERE a.thread_id = ?1 AND a.id = ?4 AND t.engine = 'orbyn-harness'
                 ON CONFLICT(thread_id, attempt_key) DO UPDATE SET digest = excluded.digest
                 WHERE send_attempts.digest = excluded.digest",
                params![thread, marker(id), digest, id],
            )?;
            if saved != 1 {
                return Err(changed());
            }
        }
        Ok(())
    }
}

impl Store {
    /// The writer that admits or promotes the message fixes its audience for the entire turn.
    pub fn active_run_mode(&self, thread: &str) -> Result<Option<CrewThreadMode>> {
        let raw: Option<String> = self
            .reader()
            .query_row(
                "SELECT expected_mode FROM runs WHERE thread_id = ?1
             AND state IN ('admitted','starting','running','awaiting_approval')",
                [thread],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        Ok(raw.as_deref().map(serde_json::from_str).transpose()?)
    }
}

impl ChannelMode {
    pub(crate) fn check(
        &self,
        tx: &Transaction<'_>,
        thread: &str,
        expected: CrewThreadMode,
    ) -> Result<()> {
        let saved = Store::crew_thread_mode_in(tx, thread)?;
        let matches = if self.enabled {
            saved == Some(expected) && self.live.is_none_or(|mode| mode == expected)
        } else {
            expected == CrewThreadMode::Solo && saved != Some(CrewThreadMode::Team)
        };
        if !matches {
            return Err(CoreError::Stale(
                "The conversation mode changed. Review the destination.".into(),
            ));
        }
        Ok(())
    }
}

impl SendAttempt {
    pub fn expecting(mut self, expected: CrewThreadMode, runtime: ChannelMode) -> Result<Self> {
        self.digest = sha256_hex(&serde_json::to_vec(&(&self.digest, expected))?);
        self.expected = Some(expected);
        self.runtime = runtime;
        Ok(self)
    }

    pub(crate) fn check_mode(&self, tx: &Transaction<'_>, thread: &str) -> Result<()> {
        if let Some(expected) = self.expected {
            self.runtime.check(tx, thread, expected)?;
        }
        Ok(())
    }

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
            expected: None,
            harness: None,
            runtime: ChannelMode::default(),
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
    fn reviewed_upload_pins_are_atomic_immutable_and_thread_scoped() {
        let f = fixture();
        f.store
            .writer()
            .execute(
                "UPDATE threads SET engine='orbyn-harness' WHERE id=?1",
                [&f.thread],
            )
            .unwrap();
        seed_attachment(&f.store, &f.thread, "shot");
        let mut dest = orbyn_contracts::ExpectedHarness {
            model_id: "visual".into(),
            profile_id: "lab".into(),
            revision: 1,
            probe_generation: "g1".into(),
        };
        let pin = |binding: &orbyn_contracts::ExpectedHarness, ids: &[String]| {
            let attempt =
                SendAttempt::new("send", "queue", &"ask")?.expecting_harness(Some(binding))?;
            f.store
                .commit(|tx, _| attempt.pin_images(tx, &f.thread, ids))
        };
        let ids = vec!["shot".to_string()];
        assert!(SendAttempt::new(":harness-image:shot", "runs", &"ask").is_err());
        assert!(pin(&dest, &["shot".into(), "missing".into()]).is_err());
        f.store
            .check_image_destination(&f.thread, &ids, None)
            .unwrap();
        pin(&dest, &ids).unwrap();
        pin(&dest, &ids).unwrap();
        assert!(
            f.store
                .check_image_destination(&f.thread, &ids, None)
                .is_err()
        );
        f.store
            .check_image_destination(&f.thread, &ids, Some(&dest))
            .unwrap();
        dest.probe_generation = "g2".into();
        assert!(pin(&dest, &ids).is_err());
        assert!(
            f.store
                .check_image_destination(&f.thread, &ids, Some(&dest))
                .is_err()
        );
        f.store.remove_attachment("shot").unwrap();
        f.store
            .check_image_destination(&f.thread, &ids, None)
            .unwrap();
    }

    #[test]
    fn expected_mode_is_checked_at_both_queue_admission_and_promotion() {
        let f = fixture();
        let key = SendAttempt::new("send", "queue", &"ask")
            .unwrap()
            .expecting(CrewThreadMode::Solo, ChannelMode::default())
            .unwrap();
        let set = |mode| f.store.set_crew_thread_mode(&f.thread, mode).unwrap();
        let send = || {
            f.store
                .enqueue_once(&f.thread, "ask", &[], &Default::default(), &key)
        };
        set(CrewThreadMode::Team);
        assert!(matches!(send(), Err(CoreError::Stale(_))));
        set(CrewThreadMode::Solo);
        let (message, _) = send().unwrap();
        set(CrewThreadMode::Team);
        assert!(matches!(
            f.store.admit_next(&f.thread, "user"),
            Err(CoreError::Stale(_))
        ));
        assert_eq!(f.store.list_queue(&f.thread).unwrap(), [message]);
        set(CrewThreadMode::Solo);
        let (run, _) = f.store.admit_next(&f.thread, "user").unwrap().unwrap();
        set(CrewThreadMode::Team);
        assert_eq!(
            f.store.active_run_mode(&f.thread).unwrap(),
            Some(CrewThreadMode::Solo)
        );
        f.store
            .finish_run(&run.id, orbyn_contracts::RunState::Failed, Some("done"))
            .unwrap();
        assert_eq!(f.store.active_run_mode(&f.thread).unwrap(), None);
    }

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
