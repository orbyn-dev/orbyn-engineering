//! Wake-budget counters: settled batches and goal follow-ups keep separate allowances.

use std::collections::HashMap;

use super::ChannelWakeCoordinator;

impl ChannelWakeCoordinator {
    /// Resets both consecutive auto-wake counters when a human sends a new message.
    pub fn on_human_message(&mut self, parent_thread_id: &str) -> bool {
        let batch = self.consecutive_wakes.remove(parent_thread_id).is_some();
        let goal = self.goal_wakes.remove(parent_thread_id).is_some();
        batch || goal
    }

    /// Discards all pending batches for `parent_thread_id` (manual cancel / force-stop / stop_all).
    pub fn clear_thread(&mut self, parent_thread_id: &str) -> bool {
        let before_batches = self.batches.len();
        let before_tasks = self.task_to_batch.len();
        self.batches
            .retain(|(thread_id, _), _| thread_id != parent_thread_id);
        self.task_to_batch
            .retain(|(thread_id, _), _| thread_id != parent_thread_id);
        self.batches.len() != before_batches || self.task_to_batch.len() != before_tasks
    }

    pub fn has_pending_batches(&self, parent_thread_id: &str) -> bool {
        self.batches
            .keys()
            .any(|(thread_id, _)| thread_id == parent_thread_id)
    }

    pub fn pending_batch_count(&self, parent_thread_id: &str) -> u32 {
        u32::try_from(
            self.batches
                .keys()
                .filter(|(thread_id, _)| thread_id == parent_thread_id)
                .count(),
        )
        .unwrap_or(u32::MAX)
    }

    pub fn pending_batch_bots(&self, parent_thread_id: &str) -> Vec<String> {
        let mut bots = Vec::new();
        for ((thread_id, _), batch) in &self.batches {
            if thread_id != parent_thread_id {
                continue;
            }
            for outcome in &batch.outcomes {
                if !bots.contains(&outcome.bot_id) {
                    bots.push(outcome.bot_id.clone());
                }
            }
        }
        bots.sort();
        bots
    }

    fn reserve_in(map: &mut HashMap<String, u32>, thread: &str, max: u32) -> bool {
        let count = map.entry(thread.to_owned()).or_default();
        if *count >= max {
            return false;
        }
        *count += 1;
        true
    }

    /// Read-only check for one more goal follow-up wake (CI recheck or idle-goal reminder).
    pub fn can_reserve_goal_wake(&self, thread: &str, max: u32) -> bool {
        self.goal_wakes.get(thread).copied().unwrap_or(0) < max
    }

    /// Consumes one goal follow-up wake, separate from settled-batch wakes.
    pub fn reserve_goal_wake(&mut self, thread: &str, max: u32) -> bool {
        Self::reserve_in(&mut self.goal_wakes, thread, max)
    }

    /// Consumes one settled-batch wake (including early goal-progress releases).
    pub(super) fn reserve_batch_wake(&mut self, thread: &str, max: u32) -> bool {
        Self::reserve_in(&mut self.consecutive_wakes, thread, max)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn consecutive_wakes_for(&self, parent_thread_id: &str) -> u32 {
        self.batch_wakes_for(parent_thread_id) + self.goal_wakes_for(parent_thread_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn batch_wakes_for(&self, parent_thread_id: &str) -> u32 {
        self.consecutive_wakes
            .get(parent_thread_id)
            .copied()
            .unwrap_or(0)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn goal_wakes_for(&self, parent_thread_id: &str) -> u32 {
        self.goal_wakes.get(parent_thread_id).copied().unwrap_or(0)
    }
}
