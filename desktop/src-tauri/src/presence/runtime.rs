use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::protocol::{Answer, PresenceError};

/// The requests waiting for an answer, by request id.
#[derive(Default)]
pub struct Requests {
    waiting: Mutex<HashMap<String, Sender<Answer>>>,
    next: AtomicU64,
}

pub(super) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A request that has been registered and not yet answered. Dropping it forgets the request.
pub struct Pending<'a> {
    id: String,
    receiver: Receiver<Answer>,
    requests: &'a Requests,
}

impl Requests {
    /// Registers a new request. Its id is made only of letters and digits, so the service takes it.
    pub fn open(&self) -> Pending<'_> {
        let id = format!("presence-{}", self.next.fetch_add(1, Ordering::Relaxed));
        let (sender, receiver) = channel();
        locked(&self.waiting).insert(id.clone(), sender);
        Pending {
            id,
            receiver,
            requests: self,
        }
    }

    /// Gives an answer to the request it names. An id nobody waits for (late, repeated or made up) is ignored.
    pub fn deliver(&self, request_id: &str, answer: Answer) -> bool {
        let sender = locked(&self.waiting).remove(request_id);
        sender.is_some_and(|sender| sender.send(answer).is_ok())
    }

    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        locked(&self.waiting).len()
    }
}

impl Pending<'_> {
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Waits for the answer, or gives up after `timeout`.
    pub fn wait(self, timeout: Duration) -> Result<Answer, PresenceError> {
        match self.receiver.recv_timeout(timeout) {
            Ok(answer) => Ok(answer),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                Err(PresenceError::Timeout)
            }
        }
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        locked(&self.requests.waiting).remove(&self.id);
    }
}

/// The shell's state for this feature: the waiting requests and the one open approval.
#[derive(Default)]
pub struct Presence {
    requests: Requests,
    open: Mutex<bool>,
    /// True while a dialog is on screen, even after its answer stopped being waited for.
    dialog: Arc<AtomicBool>,
}

/// Held while an approval is open. Dropping it lets the next one start.
pub struct Flight<'a>(&'a Presence);

impl Presence {
    /// Starts the one approval that may be open, or says `busy`.
    pub fn begin(&self) -> Result<Flight<'_>, PresenceError> {
        let mut open = locked(&self.open);
        if *open || self.dialog.load(Ordering::SeqCst) {
            return Err(PresenceError::Busy);
        }
        *open = true;
        Ok(Flight(self))
    }

    pub fn requests(&self) -> &Requests {
        &self.requests
    }

    pub(super) fn dialog_flag(&self) -> Arc<AtomicBool> {
        self.dialog.clone()
    }
}

/// Runs a blocking dialog off this thread and waits for the person at most `limit`. A native dialog cannot be closed from here, so when
/// the limit passes the approval ends with `timeout` and a click that comes later is thrown away, but `flag` stays set until the dialog
/// is really gone: a new approval answers `busy` rather than stacking a second dialog on the first.
pub fn ask_with_limit(
    flag: &Arc<AtomicBool>,
    limit: Duration,
    show: impl FnOnce() -> bool + Send + 'static,
) -> Result<bool, PresenceError> {
    ask_with_limit_then(flag, limit, show, || {})
}

pub(super) fn ask_with_limit_then(
    flag: &Arc<AtomicBool>,
    limit: Duration,
    show: impl FnOnce() -> bool + Send + 'static,
    on_exit: impl FnOnce() + Send + 'static,
) -> Result<bool, PresenceError> {
    if flag.swap(true, Ordering::SeqCst) {
        return Err(PresenceError::Busy);
    }
    struct Release<F: FnOnce()>(Arc<AtomicBool>, Option<F>);
    impl<F: FnOnce()> Drop for Release<F> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
            if let Some(on_exit) = self.1.take() {
                on_exit();
            }
        }
    }
    let (sender, receiver) = channel();
    let release = Release(flag.clone(), Some(on_exit));
    std::thread::spawn(move || {
        let _release = release;
        let _ = sender.send(show());
    });
    match receiver.recv_timeout(limit) {
        Ok(approved) => Ok(approved),
        Err(RecvTimeoutError::Timeout) => Err(PresenceError::Timeout),
        Err(RecvTimeoutError::Disconnected) => Err(PresenceError::Dialog),
    }
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        *locked(&self.0.open) = false;
    }
}
