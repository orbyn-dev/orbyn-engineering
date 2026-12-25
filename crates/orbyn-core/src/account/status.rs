//! Account status: what is true now, published to the windows over the shell event
//! stream as `DataChanged { what: "account" }` (and `account:conflicts`). A status
//! carries a kind and a safe reason, never a request, a body or a key.

use std::sync::OnceLock;

use tokio::sync::watch;

use crate::util::swr::Notify;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignOutReason {
    /// The session ended; key material is destroyed by the sign-out path, and the
    /// settings and the outbox stay.
    SessionEnded,
    AccountGone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseReason {
    ProtectionAdvanced,
    DeletionScheduled,
    InvalidKeyboardFile,
    /// The server refused the zone and said not to retry; other zones continue.
    ZoneFailed,
    /// The record is over its size limit and is not uploaded.
    TooLarge,
    /// The person paused sync. Neutral, not an error.
    ByPerson,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncState {
    SignedOut {
        reason: Option<SignOutReason>,
    },
    SigningIn,
    /// Signed in, with this computer's settings not joined to the account's yet.
    NotConnected,
    Online,
    Syncing,
    Offline {
        since_unix: i64,
    },
    /// Refused for now; no retry before the wait is over.
    Throttled {
        retry_after_secs: u64,
    },
    Paused {
        reason: PauseReason,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountStatus {
    pub state: SyncState,
    /// Fields waiting in the outbox.
    pub waiting: usize,
    /// Settings kept local because they are over a limit.
    pub not_synced: usize,
    /// Lost offline edits the person has not looked at yet.
    pub conflicts: usize,
    /// Fields from the account stamped too far ahead of this clock to apply. They are
    /// kept and passed on.
    pub held_back: usize,
    /// Unix seconds of the last time sync caught up; kept by the hub, not the worker.
    pub last_synced: Option<i64>,
}

impl Default for AccountStatus {
    fn default() -> Self {
        Self {
            state: SyncState::SignedOut { reason: None },
            waiting: 0,
            not_synced: 0,
            conflicts: 0,
            held_back: 0,
            last_synced: None,
        }
    }
}

/// Holds the current status and tells the windows when it changes.
pub struct StatusHub {
    tx: watch::Sender<AccountStatus>,
    write: std::sync::Mutex<()>,
    notify: OnceLock<Notify>,
}

impl Default for StatusHub {
    fn default() -> Self {
        Self {
            tx: watch::channel(AccountStatus::default()).0,
            write: std::sync::Mutex::new(()),
            notify: OnceLock::new(),
        }
    }
}

impl StatusHub {
    pub fn set_notify(&self, notify: Notify) {
        let _ = self.notify.set(notify);
    }

    pub fn current(&self) -> AccountStatus {
        self.tx.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<AccountStatus> {
        self.tx.subscribe()
    }

    /// Publishes `next` when it differs, and says so on the event stream. A change in
    /// the conflict count also names `account:conflicts`.
    pub fn publish(&self, next: AccountStatus) {
        let changed = {
            let guard = self
                .write
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            self.publish_locked(&guard, next)
        };
        self.emit_notify(changed);
    }

    pub fn update(&self, change: impl FnOnce(&mut AccountStatus)) {
        let changed = {
            let guard = self
                .write
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut next = self.tx.borrow().clone();
            change(&mut next);
            self.publish_locked(&guard, next)
        };
        self.emit_notify(changed);
    }

    fn publish_locked(
        &self,
        _guard: &std::sync::MutexGuard<'_, ()>,
        mut next: AccountStatus,
    ) -> Option<bool> {
        let previous = self.tx.borrow().clone();
        next.last_synced = match next.state {
            SyncState::SignedOut { .. } => None,
            SyncState::Online
                if previous.state != SyncState::Online || previous.waiting != next.waiting =>
            {
                Some(crate::util::unix_now())
            }
            _ => previous.last_synced,
        };
        if previous == next {
            return None;
        }
        let conflicts_changed = previous.conflicts != next.conflicts;
        self.tx.send_replace(next);
        Some(conflicts_changed)
    }

    fn emit_notify(&self, changed: Option<bool>) {
        let Some(conflicts_changed) = changed else {
            return;
        };
        if let Some(notify) = self.notify.get() {
            notify("account");
            if conflicts_changed {
                notify("account:conflicts");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};

    use super::*;

    #[test]
    fn concurrent_update_and_publish_are_serialized() {
        for _ in 0..32 {
            let hub = Arc::new(StatusHub::default());
            hub.publish(AccountStatus {
                state: SyncState::Syncing,
                conflicts: 2,
                ..Default::default()
            });

            let barrier = Arc::new(Barrier::new(2));
            let h1 = Arc::clone(&hub);
            let b1 = Arc::clone(&barrier);
            let t1 = std::thread::spawn(move || {
                b1.wait();
                h1.update(|s| {
                    for _ in 0..32 {
                        std::thread::yield_now();
                    }
                    s.conflicts = 0;
                });
            });

            let h2 = Arc::clone(&hub);
            let b2 = Arc::clone(&barrier);
            let t2 = std::thread::spawn(move || {
                b2.wait();
                h2.publish(AccountStatus {
                    state: SyncState::Online,
                    conflicts: 2,
                    ..Default::default()
                });
            });

            t1.join().unwrap();
            t2.join().unwrap();

            // Under either serialized order (update-then-publish or publish-then-update),
            // the Online transition must never be clobbered back to Syncing.
            assert_eq!(hub.current().state, SyncState::Online);
        }
    }

    #[test]
    fn concurrent_updates_preserve_both_field_mutations() {
        for _ in 0..32 {
            let hub = Arc::new(StatusHub::default());
            hub.publish(AccountStatus {
                state: SyncState::Online,
                conflicts: 3,
                waiting: 1,
                ..Default::default()
            });

            let barrier = Arc::new(Barrier::new(2));
            let h1 = Arc::clone(&hub);
            let b1 = Arc::clone(&barrier);
            let t1 = std::thread::spawn(move || {
                b1.wait();
                h1.update(|s| {
                    for _ in 0..32 {
                        std::thread::yield_now();
                    }
                    s.conflicts = 0;
                });
            });

            let h2 = Arc::clone(&hub);
            let b2 = Arc::clone(&barrier);
            let t2 = std::thread::spawn(move || {
                b2.wait();
                h2.update(|s| {
                    s.waiting = 7;
                });
            });

            t1.join().unwrap();
            t2.join().unwrap();

            let final_status = hub.current();
            assert_eq!(final_status.conflicts, 0);
            assert_eq!(final_status.waiting, 7);
        }
    }
}
