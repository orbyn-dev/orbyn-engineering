//! Thread-safe single-owner desktop audio arbiter preventing concurrent `AVAudioEngine`/`cpal`
//! and Bluetooth HFP contention across dictation, live voice, and preview streams.

use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AudioOwner {
    #[default]
    Idle,
    Dictation {
        session_id: String,
    },
    LiveVoice {
        session_id: String,
    },
    Preview {
        id: String,
    },
}

impl AudioOwner {
    pub const fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }
}

/// Active audio lease paired with a monotonic generation token to fence stale releases.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioLease {
    pub owner: AudioOwner,
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioLeaseGrant {
    pub lease: AudioLease,
    pub preempted: Option<AudioOwner>,
}

/// Thread-safe arbiter ensuring at most one desktop audio owner is active at a time.
/// Prefer [`Self::acquire_lease`] / [`Self::release_lease`] with unique per-session IDs so stale or ABA releases are rejected.
#[derive(Debug, Default)]
pub struct AudioArbiter {
    lease: Mutex<AudioLease>,
}

impl AudioArbiter {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, AudioLease> {
        self.lease.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn current(&self) -> AudioOwner {
        self.lock().owner.clone()
    }

    pub fn current_lease(&self) -> AudioLease {
        self.lock().clone()
    }

    /// Returns `true` iff `expected` is still the active non-idle lease (same owner & generation).
    pub fn is_current(&self, expected: &AudioLease) -> bool {
        let cur = self.lock();
        !expected.owner.is_idle()
            && cur.owner == expected.owner
            && cur.generation == expected.generation
    }

    /// Claims ownership, returning any previous non-idle owner that must be preempted.
    /// Re-acquiring with the same active owner is idempotent and returns `None`.
    pub fn acquire(&self, owner: AudioOwner) -> Option<AudioOwner> {
        self.acquire_lease(owner).preempted
    }

    /// Claims ownership and returns both the generation-stamped lease and any preempted owner.
    pub fn acquire_lease(&self, owner: AudioOwner) -> AudioLeaseGrant {
        let mut lease = self.lock();
        if lease.owner == owner {
            return AudioLeaseGrant {
                lease: lease.clone(),
                preempted: None,
            };
        }
        let prev = std::mem::replace(&mut lease.owner, owner);
        lease.generation = lease.generation.wrapping_add(1);
        let preempted = (!prev.is_idle()).then_some(prev);
        AudioLeaseGrant {
            lease: lease.clone(),
            preempted,
        }
    }

    /// Releases ownership only if the active owner matches `owner`; stale releases return `false`.
    pub fn release(&self, owner: &AudioOwner) -> bool {
        self.clear_if(|cur| !owner.is_idle() && cur.owner == *owner)
    }

    /// Generation-checked release preventing ABA stale releases when an identical ID is reused.
    pub fn release_lease(&self, expected: &AudioLease) -> bool {
        self.clear_if(|cur| {
            !expected.owner.is_idle()
                && cur.owner == expected.owner
                && cur.generation == expected.generation
        })
    }

    fn clear_if(&self, matches: impl FnOnce(&AudioLease) -> bool) -> bool {
        let mut lease = self.lock();
        if !matches(&lease) {
            return false;
        }
        lease.owner = AudioOwner::Idle;
        lease.generation = lease.generation.wrapping_add(1);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(id: &str) -> AudioOwner {
        AudioOwner::Dictation {
            session_id: id.into(),
        }
    }
    fn live(id: &str) -> AudioOwner {
        AudioOwner::LiveVoice {
            session_id: id.into(),
        }
    }
    fn preview(id: &str) -> AudioOwner {
        AudioOwner::Preview { id: id.into() }
    }

    #[test]
    fn acquire_preempts_previous_owner_and_transitions_cleanly() {
        let arbiter = AudioArbiter::new();
        assert_eq!(arbiter.current(), AudioOwner::Idle);
        assert_eq!(arbiter.acquire(dict("d-1")), None);
        assert_eq!(arbiter.acquire(live("lv-1")), Some(dict("d-1")));
        assert_eq!(arbiter.acquire(preview("p-1")), Some(live("lv-1")));
        assert_eq!(arbiter.acquire(AudioOwner::Idle), Some(preview("p-1")));
        assert_eq!(arbiter.current(), AudioOwner::Idle);
    }

    #[test]
    fn stale_release_by_owner_or_generation_is_ignored() {
        let arbiter = AudioArbiter::new();
        let first = arbiter.acquire_lease(dict("d-1"));
        assert_eq!(arbiter.acquire(live("lv-1")), Some(dict("d-1")));

        assert!(!arbiter.release(&dict("d-1")));
        assert!(!arbiter.release(&live("lv-2")));
        assert!(!arbiter.release(&AudioOwner::Idle));
        assert!(!arbiter.release_lease(&first.lease));
        assert_eq!(arbiter.current(), live("lv-1"));

        assert!(arbiter.release(&live("lv-1")));
        assert!(!arbiter.release(&live("lv-1")));

        // ABA generation check: stale lease with same preview ID cannot clear a newer lease.
        let p1 = arbiter.acquire_lease(preview("chime"));
        let lv = arbiter.acquire_lease(live("lv-2"));
        assert!(arbiter.release_lease(&lv.lease));
        let p2 = arbiter.acquire_lease(preview("chime"));
        assert_ne!(p1.lease.generation, p2.lease.generation);
        assert!(!arbiter.release_lease(&p1.lease));
        assert_eq!(arbiter.current(), preview("chime"));
        assert!(arbiter.release_lease(&p2.lease));
        assert!(!arbiter.is_current(&p2.lease));
        assert_eq!(arbiter.current(), AudioOwner::Idle);
    }

    #[test]
    fn idempotent_reacquire_does_not_self_preempt_or_bump_generation() {
        let arbiter = AudioArbiter::new();
        assert_eq!(arbiter.acquire(AudioOwner::Idle), None);
        assert_eq!(arbiter.current_lease().generation, 0);

        let initial = arbiter.acquire_lease(dict("d-1"));
        assert_eq!((initial.preempted, initial.lease.generation), (None, 1));
        let repeat = arbiter.acquire_lease(dict("d-1"));
        assert_eq!((repeat.preempted, repeat.lease), (None, initial.lease));
        assert_eq!(arbiter.acquire(dict("d-1")), None);
        assert_eq!(arbiter.current_lease().generation, 1);

        assert_eq!(arbiter.acquire(dict("d-2")), Some(dict("d-1")));
        assert_eq!(arbiter.current_lease().generation, 2);
    }
}
