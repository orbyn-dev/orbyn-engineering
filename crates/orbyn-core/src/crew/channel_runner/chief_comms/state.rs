//! In-memory per-run state for `ToolOnly` Chief of Staff communication (`#4668` / `#4671`).

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, MutexGuard, PoisonError};

use orbyn_contracts::ChiefMessageKind;

use crate::app::Core;

/// Maximum explicit `crew_tell_user` messages permitted in a single Chief run.
pub const MAX_TELL_USER_CALLS_PER_RUN: u32 = 12;

const MAX_TRACKED_RUNS: usize = 256;
const COMMIT_LOCK_STRIPES: usize = 16;

/// A sanitized, durably committed user-facing Chief message recorded during a `ToolOnly` run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedChiefMessage {
    pub message_id: String,
    pub kind: ChiefMessageKind,
    pub text: String,
}

/// Active per-run state for `crew_tell_user` deduplication, caps, settlement, and voice parity.
#[derive(Clone, Debug, Default)]
pub struct ChiefCommsRunState {
    pub call_count: u32,
    pub idempotency_map: HashMap<String, String>,
    pub last_message_sig: Option<(ChiefMessageKind, [u8; 32], String)>,
    pub committed_messages: Vec<CommittedChiefMessage>,
    pub spoken_message_ids: HashSet<String>,
    pub pending_nudge: bool,
}

impl ChiefCommsRunState {
    pub(crate) fn find_duplicate(
        &self,
        idempotency_key: Option<&str>,
        kind: ChiefMessageKind,
        message_sha256: &[u8; 32],
    ) -> Option<(String, ChiefMessageKind)> {
        if let Some(key) = idempotency_key
            && let Some(existing_id) = self.idempotency_map.get(key)
        {
            let existing_kind = self
                .committed_messages
                .iter()
                .find(|msg| msg.message_id == *existing_id)
                .map_or(kind, |msg| msg.kind);
            return Some((existing_id.clone(), existing_kind));
        }
        if let Some((last_kind, last_hash, last_id)) = &self.last_message_sig
            && *last_kind == kind
            && *last_hash == *message_sha256
        {
            return Some((last_id.clone(), *last_kind));
        }
        None
    }

    pub(crate) fn record_committed(
        &mut self,
        call_index: u32,
        message_id: String,
        kind: ChiefMessageKind,
        sanitized_message: String,
        message_sha256: [u8; 32],
        idempotency_key: Option<String>,
    ) {
        self.call_count = call_index;
        if let Some(key) = idempotency_key {
            self.idempotency_map.insert(key, message_id.clone());
        }
        self.last_message_sig = Some((kind, message_sha256, message_id.clone()));
        self.committed_messages.push(CommittedChiefMessage {
            message_id,
            kind,
            text: sanitized_message,
        });
    }

    #[allow(dead_code, reason = "used by Slice 4 mid-run Voice deduplication")]
    pub(crate) fn mark_spoken(&mut self, message_id: String) -> bool {
        self.spoken_message_ids.len() < MAX_TELL_USER_CALLS_PER_RUN as usize
            && self.spoken_message_ids.insert(message_id)
    }

    #[allow(dead_code, reason = "used by Slice 4 mid-run Voice deduplication")]
    pub(crate) fn was_spoken(&self, message_id: &str) -> bool {
        self.spoken_message_ids.contains(message_id)
    }
}

/// Bounded, thread-safe in-memory registry of active `ChiefCommsRunState` keyed by `run_id`.
pub(crate) struct ChiefCommsRegistry {
    runs: Mutex<HashMap<String, ChiefCommsRunState>>,
    commit_locks: [Mutex<()>; COMMIT_LOCK_STRIPES],
    /// Threads that already consumed their single Case-4 empty-turn nudge since the last human message.
    nudged_threads: Mutex<HashSet<String>>,
}

impl Default for ChiefCommsRegistry {
    fn default() -> Self {
        Self {
            runs: Mutex::new(HashMap::new()),
            commit_locks: std::array::from_fn(|_| Mutex::new(())),
            nudged_threads: Mutex::new(HashSet::new()),
        }
    }
}

impl ChiefCommsRegistry {
    pub(crate) fn lock_commit(&self, run_id: &str) -> MutexGuard<'_, ()> {
        let mut hasher = DefaultHasher::new();
        run_id.hash(&mut hasher);
        let stripe = hasher.finish() as usize % self.commit_locks.len();
        self.commit_locks[stripe]
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn lock_runs(&self) -> MutexGuard<'_, HashMap<String, ChiefCommsRunState>> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn snapshot(&self, run_id: &str) -> Option<ChiefCommsRunState> {
        self.lock_runs().get(run_id).cloned()
    }

    pub(crate) fn with_run_mut<R>(
        &self,
        run_id: &str,
        update: impl FnOnce(&mut ChiefCommsRunState) -> R,
    ) -> R {
        let mut runs = self.lock_runs();
        if !runs.contains_key(run_id)
            && runs.len() >= MAX_TRACKED_RUNS
            && let Some(evict) = runs.keys().min().cloned()
        {
            runs.remove(&evict);
        }
        update(runs.entry(run_id.to_owned()).or_default())
    }

    pub(crate) fn clear(&self, run_id: &str) {
        let _commit = self.lock_commit(run_id);
        self.lock_runs().remove(run_id);
    }

    pub(crate) fn set_pending_nudge(&self, run_id: &str) {
        self.with_run_mut(run_id, |state| state.pending_nudge = true);
    }

    pub(crate) fn take_pending_nudge(&self, run_id: &str) -> bool {
        let mut runs = self.lock_runs();
        runs.get_mut(run_id)
            .is_some_and(|state| std::mem::take(&mut state.pending_nudge))
    }

    /// Claims the single Case-4 nudge slot for `thread_id` since the last human message.
    pub(crate) fn try_claim_thread_nudge(&self, thread_id: &str) -> bool {
        let mut nudged = self
            .nudged_threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if nudged.contains(thread_id) {
            return false;
        }
        if nudged.len() >= MAX_TRACKED_RUNS
            && let Some(evict) = nudged.iter().min().cloned()
        {
            nudged.remove(&evict);
        }
        nudged.insert(thread_id.to_owned())
    }

    pub(crate) fn clear_thread_nudge(&self, thread_id: &str) {
        self.nudged_threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(thread_id);
    }
}

impl Core {
    pub(crate) fn clear_chief_comms_run_state(&self, run_id: &str) {
        self.crew.chief_comms.clear(run_id);
    }

    pub(crate) fn take_pending_chief_nudge(&self, run_id: &str) -> bool {
        self.crew.chief_comms.take_pending_nudge(run_id)
    }

    #[allow(dead_code, reason = "used by Slice 4 runtime consumers and tests")]
    pub(crate) fn chief_comms_run_state(&self, run_id: &str) -> Option<ChiefCommsRunState> {
        self.crew.chief_comms.snapshot(run_id)
    }

    pub(crate) fn chief_comms_committed_messages(
        &self,
        run_id: &str,
    ) -> Vec<CommittedChiefMessage> {
        self.crew
            .chief_comms
            .snapshot(run_id)
            .map(|state| state.committed_messages)
            .unwrap_or_default()
    }

    #[allow(dead_code, reason = "used by Slice 4 mid-run Voice deduplication")]
    pub(crate) fn record_chief_comms_spoken(&self, run_id: &str, message_id: &str) -> bool {
        self.crew
            .chief_comms
            .with_run_mut(run_id, |state| state.mark_spoken(message_id.to_owned()))
    }

    #[allow(dead_code, reason = "used by Slice 4 mid-run Voice deduplication")]
    pub(crate) fn chief_comms_was_spoken(&self, run_id: &str, message_id: &str) -> bool {
        self.crew
            .chief_comms
            .snapshot(run_id)
            .is_some_and(|state| state.was_spoken(message_id))
    }
}
