//! Persisted channel task turn window counters (survives daemon restarts).

use std::collections::HashMap;

use super::ThreadChannelService;

impl ThreadChannelService {
    /// Records a started turn for `task_id` and returns the updated total turn count for that task.
    pub fn record_task_turn_started(&self, thread_id: &str, task_id: &str) -> u32 {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let tracked = threads
            .get_mut(thread_id)
            .and_then(|rec| rec.tasks.iter_mut().rev().find(|t| t.task_id == task_id))
            .map(|task| {
                task.turns_used = task.turns_used.saturating_add(1);
                task.turns_used
            });
        let count = {
            let mut turns = self
                .task_turns
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let entry = turns
                .entry(thread_id.to_owned())
                .or_default()
                .entry(task_id.to_owned())
                .or_insert(0);
            *entry = match tracked {
                Some(count) => count,
                None => entry.saturating_add(1),
            };
            let count = *entry;
            while turns.values().map(HashMap::len).sum::<usize>() > 1024 {
                let oldest = turns
                    .iter()
                    .flat_map(|(thread, tasks)| {
                        tasks.keys().map(move |task| (thread.clone(), task.clone()))
                    })
                    .min();
                let Some((thread, task)) = oldest else { break };
                if let Some(tasks) = turns.get_mut(&thread) {
                    tasks.remove(&task);
                    if tasks.is_empty() {
                        turns.remove(&thread);
                    }
                }
            }
            self.persist_task_turns(&turns);
            count
        };
        drop(threads);
        count
    }

    /// Reads how many turns `task_id` has spent since dispatch or last user `"continue"`.
    pub fn task_turns_used(&self, thread_id: &str, task_id: &str) -> u32 {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        if let Some(count) = threads.get(thread_id).and_then(|rec| {
            rec.tasks
                .iter()
                .rev()
                .find(|t| t.task_id == task_id)
                .map(|t| t.turns_used)
        }) && count > 0
        {
            return count;
        }
        self.task_turns
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(thread_id)
            .and_then(|tasks| tasks.get(task_id))
            .copied()
            .unwrap_or(0)
    }
}
