use std::collections::HashMap;

use orbyn_contracts::RunState;
use serde::{Deserialize, Serialize};

use super::{BotWakeOutcome, ChannelWakeCoordinator};
use orbyn_store::Store;
use orbyn_util::error::CoreError;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedWakeBatch {
    pub parent_thread_id: String,
    pub batch_run_id: String,
    #[serde(default)]
    pub pending_tasks: Vec<String>,
    #[serde(default)]
    pub outcomes: Vec<BotWakeOutcome>,
    #[serde(default)]
    pub parent_ended: bool,
    #[serde(default)]
    pub parent_cancelled_or_failed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedWakeState {
    #[serde(default)]
    pub batches: Vec<PersistedWakeBatch>,
    #[serde(default)]
    pub consecutive_wakes: HashMap<String, u32>,
    /// Goal follow-up wake counters (CI recheck / idle goal), separate from batch wakes.
    #[serde(default)]
    pub goal_wakes: HashMap<String, u32>,
}

impl PersistedWakeState {
    pub fn is_empty(&self) -> bool {
        self.batches.is_empty() && self.consecutive_wakes.is_empty() && self.goal_wakes.is_empty()
    }
}

/// Loads persisted wake batches and consecutive counters from SQLite, reconciling against
/// current thread and run states after startup recovery.
pub fn load_wake_coordinator(store: &Store) -> ChannelWakeCoordinator {
    let raw = match store.crew_channel_wake_state() {
        Ok(Some(raw)) => raw,
        Ok(None) => return ChannelWakeCoordinator::default(),
        Err(err) => {
            tracing::warn!(%err, "could not read persisted crew channel wake state");
            return ChannelWakeCoordinator::default();
        }
    };
    let mut state: PersistedWakeState = match serde_json::from_str(&raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            tracing::warn!(%err, "ignoring malformed persisted crew channel wake state");
            return ChannelWakeCoordinator::default();
        }
    };

    let mut dirty = false;
    let thread_alive = |thread_id: &str| -> bool {
        match store.thread(thread_id) {
            Ok(thread) => thread
                .lifecycle
                .as_ref()
                .and_then(|l| l.archived_at.as_ref())
                .is_none(),
            Err(CoreError::NotFound(_)) => false,
            Err(_) => true,
        }
    };

    let mut kept_batches = Vec::with_capacity(state.batches.len());
    for mut batch in state.batches {
        if batch.parent_cancelled_or_failed || !thread_alive(&batch.parent_thread_id) {
            dirty = true;
            continue;
        }
        match store.run(&batch.batch_run_id) {
            Ok(run) if run.state == RunState::Completed => {
                if !batch.parent_ended {
                    batch.parent_ended = true;
                    dirty = true;
                }
                kept_batches.push(batch);
            }
            Ok(run) if run.state.is_terminal() => {
                // Parent run ended Cancelled/Failed/Interrupted (including via startup recovery).
                dirty = true;
            }
            Ok(_) | Err(_) => {
                kept_batches.push(batch);
            }
        }
    }
    state.batches = kept_batches;

    let before_wakes = state.consecutive_wakes.len();
    state
        .consecutive_wakes
        .retain(|thread_id, count| *count > 0 && thread_alive(thread_id));
    if state.consecutive_wakes.len() != before_wakes {
        dirty = true;
    }
    let before_goal = state.goal_wakes.len();
    state
        .goal_wakes
        .retain(|thread_id, count| *count > 0 && thread_alive(thread_id));
    if state.goal_wakes.len() != before_goal {
        dirty = true;
    }

    let coord = ChannelWakeCoordinator::from_persisted(state);
    if dirty {
        save_wake_snapshot(store, &coord.snapshot());
    }
    coord
}

/// Persists `snapshot` to SQLite (or deletes the settings row when empty).
pub fn save_wake_snapshot(store: &Store, snapshot: &PersistedWakeState) {
    if snapshot.is_empty() {
        if let Err(err) = store.save_crew_channel_wake_state(None) {
            tracing::warn!(%err, "could not clear persisted crew channel wake state");
        }
        return;
    }
    match serde_json::to_string(snapshot) {
        Ok(encoded) => {
            if let Err(err) = store.save_crew_channel_wake_state(Some(&encoded)) {
                tracing::warn!(%err, "could not persist crew channel wake state");
            }
        }
        Err(err) => {
            tracing::warn!(%err, "could not serialize crew channel wake state");
        }
    }
}
