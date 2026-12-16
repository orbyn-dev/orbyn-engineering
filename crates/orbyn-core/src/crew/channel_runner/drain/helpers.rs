//! Provider availability and reusable child-thread helpers for the channel drain.

use std::sync::Arc;

use orbyn_contracts::{EngineStatus, Thread};

use crate::agents::driver::EngineDriver;
use crate::agents::provider_facts::ProviderFacts;
use crate::app::Core;

use super::super::unavailable_reason;

impl Core {
    pub(in crate::crew::channel_runner) fn check_bot_provider_available(
        &self,
        bot_name: &str,
        provider: &str,
        statuses: &[EngineStatus],
    ) -> std::result::Result<Arc<dyn EngineDriver>, String> {
        let Some(status) = statuses.iter().find(|s| s.id == provider) else {
            return Err(format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' is not installed or was removed"
            ));
        };
        if let Some(unavail) = ProviderFacts::of(status).unavailable() {
            return Err(format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' is unavailable ({})",
                unavailable_reason(&unavail)
            ));
        }
        if let Err(err) = self.engines.check_enabled(provider) {
            return Err(format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' is disabled ({})",
                err.public_message()
            ));
        }
        self.engines.driver(provider).map_err(|err| {
            format!(
                "NoSilentModelSwap: bot '{bot_name}' provider '{provider}' driver unavailable ({})",
                err.public_message()
            )
        })
    }

    pub(in crate::crew) fn find_reusable_child_thread(
        &self,
        parent_thread_id: &str,
        bot_id: &str,
        expected_engine: &str,
        expected_cwd: &str,
        expected_skill_profile: Option<&str>,
    ) -> Option<Thread> {
        let key = (parent_thread_id.to_owned(), bot_id.to_owned());
        let cached_id = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.persistent_child.get(&key).cloned()
        };

        let mut candidate_ids: Vec<String> = Vec::new();
        if let Some(id) = cached_id {
            candidate_ids.push(id);
        }
        // Rehydrate persistent child thread bindings from SQLite after daemon restarts so follow-up
        // delegations reuse the existing `Crew @<bot_id>` subagent thread instead of spawning duplicates.
        if let Ok(stored_ids) = self.store.find_crew_child_threads(parent_thread_id, bot_id) {
            for id in stored_ids {
                if !candidate_ids.contains(&id) {
                    candidate_ids.push(id);
                }
            }
        }

        for candidate_id in candidate_ids {
            {
                let reg = self
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if reg.active_by_child.contains_key(&candidate_id) {
                    continue;
                }
            }
            let Ok(thread) = self.store.thread(&candidate_id) else {
                continue;
            };
            let archived = thread
                .lifecycle
                .as_ref()
                .and_then(|l| l.archived_at.as_ref())
                .is_some();
            if !archived
                && thread.engine == expected_engine
                && thread.cwd == expected_cwd
                && thread.skill_profile.as_deref() == expected_skill_profile
                && thread.active_run.is_none()
            {
                let mut reg = self
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                reg.persistent_child.insert(key, thread.id.clone());
                return Some(thread);
            }
        }
        None
    }
}
