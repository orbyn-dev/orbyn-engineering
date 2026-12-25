//! The registry of multiplexed streams (`GET /api/stream`): one open connection per window carries many topics, each fed by a task
//! that sends into the stream's bounded queue. A stream belongs to the credential that opened it. Closing a stream (the client left,
//! or it fell too far behind) ends every task it started, which releases what they hold: shell watches and explorer leases.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use orbyn_core::{CoreError, RawThreadEvent};
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

/// How many frames a stream may hold unread before its client counts as too far behind.
pub const QUEUE: usize = 1024;
/// Topics one stream may carry.
pub const MAX_TOPICS: usize = 64;
/// Streams one credential may hold open.
pub const MAX_STREAMS: usize = 16;

/// What goes into the queue: the topic and its `seq` (the thread log's, else none), then an event or a control word.
pub struct Out {
    pub topic: String,
    pub seq: Option<i64>,
    pub body: Body,
}

pub enum Body {
    /// The payload the topic's separate route sends.
    Event(Value),
    /// A stored thread event streamed via `serde_json::value::RawValue` without
    /// deserializing into `AgUiEvent` or building a `serde_json::Value` tree.
    RawThreadEvent(RawThreadEvent),
    /// `resync` (re-read, then subscribe from 0) or `closed` with its reason.
    Control(&'static str, Option<&'static str>),
}

struct Entry {
    principal: String,
    tx: mpsc::Sender<Out>,
    tasks: HashMap<String, AbortHandle>,
}

/// How long a client may take no frame before its stream is closed.
pub const PATIENCE: std::time::Duration = std::time::Duration::from_secs(30);

pub struct Hub {
    streams: Mutex<HashMap<String, Entry>>,
    patience: std::time::Duration,
}

impl Default for Hub {
    fn default() -> Self {
        Self::with_patience(PATIENCE)
    }
}

/// A stream that ended, never was, or belongs to another credential: all one answer (410 `gone`), so a client can tell it from a
/// missing thread (404 `not_found`) and cannot learn whether another credential's stream exists.
fn gone() -> CoreError {
    CoreError::Gone("That stream has ended. Open the stream again.".into())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Ends the stream when its response is dropped.
pub struct Lease {
    hub: Arc<Hub>,
    id: String,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.hub.close(&self.id);
    }
}

impl Hub {
    /// A hub whose streams close after `patience` without a taken frame. Tests pass a short one; the service uses [`PATIENCE`].
    pub fn with_patience(patience: std::time::Duration) -> Self {
        Self {
            streams: Mutex::default(),
            patience,
        }
    }

    pub fn patience(&self) -> std::time::Duration {
        self.patience
    }

    /// Opens a stream for `principal`, or refuses when it already holds the most it may.
    pub fn open(
        self: &Arc<Self>,
        principal: &str,
    ) -> Result<(String, mpsc::Receiver<Out>, Lease), CoreError> {
        let mut streams = lock(&self.streams);
        if streams
            .values()
            .filter(|entry| entry.principal == principal)
            .count()
            >= MAX_STREAMS
        {
            return Err(CoreError::RateLimited(
                "Too many streams are open. Close a window and try again.".into(),
            ));
        }
        let id = orbyn_core::util::random_token()?;
        let (tx, rx) = mpsc::channel(QUEUE);
        streams.insert(
            id.clone(),
            Entry {
                principal: principal.to_owned(),
                tx,
                tasks: HashMap::new(),
            },
        );
        let lease = Lease {
            hub: self.clone(),
            id: id.clone(),
        };
        Ok((id, rx, lease))
    }

    /// The queue of a stream `principal` owns. Another credential's stream, or one that ended, is not found.
    pub fn sender(&self, id: &str, principal: &str) -> Result<mpsc::Sender<Out>, CoreError> {
        match lock(&self.streams).get(id) {
            Some(entry) if entry.principal == principal => Ok(entry.tx.clone()),
            _ => Err(gone()),
        }
    }

    /// Records the task that feeds `topic`, ending the one it replaces (a second subscribe restarts the topic).
    pub fn attach(
        &self,
        id: &str,
        principal: &str,
        topic: &str,
        task: AbortHandle,
    ) -> Result<(), CoreError> {
        let mut streams = lock(&self.streams);
        let entry = match streams.get_mut(id) {
            Some(entry) if entry.principal == principal => entry,
            _ => {
                task.abort();
                return Err(gone());
            }
        };
        if !entry.tasks.contains_key(topic) && entry.tasks.len() >= MAX_TOPICS {
            task.abort();
            return Err(CoreError::Invalid("Too many topics.".into()));
        }
        if let Some(old) = entry.tasks.insert(topic.to_owned(), task) {
            old.abort();
        }
        Ok(())
    }

    /// Ends one topic's task. A topic that was not subscribed is not an error: the desired end state is no subscription.
    pub fn detach(&self, id: &str, principal: &str, topic: &str) -> Result<(), CoreError> {
        let mut streams = lock(&self.streams);
        match streams.get_mut(id) {
            Some(entry) if entry.principal == principal => {
                if let Some(task) = entry.tasks.remove(topic) {
                    task.abort();
                }
                Ok(())
            }
            _ => Err(gone()),
        }
    }

    /// Removes a stream and ends all its tasks. Closing twice is harmless.
    pub fn close(&self, id: &str) {
        if let Some(entry) = lock(&self.streams).remove(id) {
            for task in entry.tasks.into_values() {
                task.abort();
            }
        }
    }

    /// How many streams are open, for the count a test reads.
    pub fn open_count(&self) -> usize {
        lock(&self.streams).len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending() -> AbortHandle {
        tokio::spawn(std::future::pending::<()>()).abort_handle()
    }

    #[tokio::test]
    async fn a_stream_belongs_to_the_credential_that_opened_it() {
        let hub = Arc::new(Hub::default());
        let (id, _rx, _lease) = hub.open("alice").unwrap();
        assert!(hub.sender(&id, "alice").is_ok());
        assert!(matches!(hub.sender(&id, "bob"), Err(CoreError::Gone(_))));
        assert!(matches!(
            hub.attach(&id, "bob", "shell", pending()),
            Err(CoreError::Gone(_))
        ));
        assert!(matches!(
            hub.detach(&id, "bob", "shell"),
            Err(CoreError::Gone(_))
        ));
        assert!(matches!(
            hub.sender("nope", "alice"),
            Err(CoreError::Gone(_))
        ));
    }

    #[tokio::test]
    async fn one_credential_holds_at_most_sixteen_streams_and_a_closed_one_frees_its_place() {
        let hub = Arc::new(Hub::default());
        let held: Vec<_> = (0..MAX_STREAMS)
            .map(|_| hub.open("alice").unwrap())
            .collect();
        assert!(matches!(hub.open("alice"), Err(CoreError::RateLimited(_))));
        assert!(
            hub.open("bob").is_ok(),
            "another credential has its own allowance"
        );
        drop(held);
        assert_eq!(hub.open_count(), 0);
        assert!(hub.open("alice").is_ok());
    }

    #[tokio::test]
    async fn a_stream_takes_sixty_four_topics_a_second_subscribe_replaces_and_close_ends_every_task()
     {
        let hub = Arc::new(Hub::default());
        let (id, _rx, lease) = hub.open("alice").unwrap();
        let first = tokio::spawn(std::future::pending::<()>());
        hub.attach(&id, "alice", "thread:a", first.abort_handle())
            .unwrap();
        let replaced = tokio::spawn(std::future::pending::<()>());
        hub.attach(&id, "alice", "thread:a", replaced.abort_handle())
            .unwrap();
        assert!(
            first.await.unwrap_err().is_cancelled(),
            "the replaced task ended"
        );
        for n in 1..MAX_TOPICS {
            hub.attach(&id, "alice", &format!("thread:{n}"), pending())
                .unwrap();
        }
        assert!(matches!(
            hub.attach(&id, "alice", "one-too-many", pending()),
            Err(CoreError::Invalid(m)) if m == "Too many topics."
        ));
        drop(lease);
        assert!(
            replaced.await.unwrap_err().is_cancelled(),
            "closing the stream ended its tasks"
        );
        assert!(matches!(hub.sender(&id, "alice"), Err(CoreError::Gone(_))));
    }
}
