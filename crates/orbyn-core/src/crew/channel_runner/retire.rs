use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{CrewGoal, Thread, ThreadBotsResponse};

use super::ChannelRunRegistry;
use super::wake::build_crew_handoff;
use crate::app::Core;
use crate::crew::channel_wake::BotWakeOutcome;
use crate::crew::guard::redact;
use crate::crew::profile::ProjectCrewStore;
use crate::error::Result as CoreResult;
use crate::source_control::git::{git, primary_checkout};
use crate::util::canonicalize;

impl Core {
    /// Retires all Crew channel bot sessions belonging to `thread_id` (Region D
    /// `Dormant -> Retired`) when the thread is archived or deleted, and removes unshared
    /// bot worktrees when `profile.cleanup_worktrees` is enabled.
    pub(crate) fn retire_crew_channel_thread(&self, thread_id: &str, project_id: &str) {
        if let Err(err) = self.stop_active_goal(thread_id) {
            tracing::warn!(%err, %thread_id, "could not close archived Crew goal");
        }
        let retired = self.crew.channels.retire_thread(thread_id);
        if let Err(error) = self.settle_orphaned_direct_messages_for_thread(
            thread_id,
            "Archived before this message started.",
            "Archived before the run was confirmed.",
        ) {
            tracing::warn!(%error, %thread_id, "could not settle archived direct messages");
        }
        let (active_children, cleared): (Vec<String>, Vec<String>) = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut children = Vec::new();
            reg.goal_idle_rounds.remove(thread_id);
            crate::crew::stall::clear_parent(&mut reg, thread_id);
            let ChannelRunRegistry {
                active_by_child,
                active_run_fence_by_child,
                goal_proofs,
                ..
            } = &mut *reg;
            active_by_child.retain(|child_id, entry| {
                if entry.parent_thread_id == thread_id {
                    active_run_fence_by_child.remove(child_id);
                    goal_proofs.remove(&entry.task_id);
                    children.push(child_id.clone());
                    false
                } else {
                    true
                }
            });
            let mut persisted_children = Vec::new();
            reg.persistent_child.retain(|(parent, _), child| {
                if parent == thread_id {
                    persisted_children.push(child.clone());
                    false
                } else {
                    true
                }
            });
            reg.wake.clear_thread(thread_id);
            let mut cleared = children.clone();
            cleared.extend(persisted_children);
            (children, cleared)
        };
        self.invalidate_wake_baselines(thread_id, &cleared);
        for child_id in &cleared {
            if self.store.thread(child_id).is_ok() {
                let _ = self.persist_retired_worker_handoff(thread_id, child_id, None);
            }
        }
        for child_id in active_children {
            if let Ok(stale_queued) = self.store.list_queue(&child_id) {
                for queued in stale_queued {
                    let _ = self.store.remove_queued(&queued.id);
                }
            }
            if let Ok(Some(run)) = self.store.thread(&child_id).map(|t| t.active_run) {
                let _ = self.runs.cancel(&run.id);
            }
        }
        let cleanup = ProjectCrewStore::new(self.store.clone())
            .profile(project_id)
            .ok()
            .is_some_and(|p| p.cleanup_worktrees);
        if !cleanup || retired.is_empty() {
            return;
        }
        let to_remove = self.collect_worktrees_to_remove(thread_id, project_id, &retired);
        if to_remove.is_empty() {
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                for wt in to_remove {
                    if !wt.exists() {
                        continue;
                    }
                    let Ok(primary) = primary_checkout(&wt).await else {
                        continue;
                    };
                    let wt_canon = canonicalize(&wt).unwrap_or_else(|_| wt.clone());
                    if primary == wt_canon {
                        continue;
                    }
                    let target = wt_canon.to_string_lossy().into_owned();
                    let _ = git(&primary, &["worktree", "remove", "--", &target]).await;
                }
            });
        }
    }

    pub(super) fn collect_worktrees_to_remove(
        &self,
        thread_id: &str,
        project_id: &str,
        retired: &[(String, Option<String>)],
    ) -> Vec<PathBuf> {
        let live_threads = match self.store.list_threads(Some(project_id), false) {
            Ok(threads) => threads,
            Err(error) => {
                tracing::warn!(
                    %error,
                    %thread_id,
                    %project_id,
                    "could not list live threads while retiring Crew channel thread; skipping worktree cleanup"
                );
                return Vec::new();
            }
        };
        let project_root = self
            .store
            .project(project_id)
            .ok()
            .map(|p| PathBuf::from(p.path))
            .map(|p| canonicalize(&p).unwrap_or(p));
        let live_ids: BTreeSet<&str> = live_threads
            .iter()
            .filter(|t| t.id != thread_id)
            .map(|t| t.id.as_str())
            .collect();
        let active_cwds: BTreeSet<PathBuf> = live_threads
            .iter()
            .filter(|t| {
                t.id != thread_id
                    && t.lifecycle
                        .as_ref()
                        .and_then(|l| l.parent_thread_id.as_deref())
                        .is_none_or(|parent| parent != thread_id && live_ids.contains(parent))
            })
            .map(|t| {
                let p = PathBuf::from(&t.cwd);
                canonicalize(&p).unwrap_or(p)
            })
            .collect();
        let mut to_remove: Vec<PathBuf> = Vec::new();
        for (_, worktree) in retired {
            let Some(path) = worktree else {
                continue;
            };
            let wt = PathBuf::from(path);
            let wt_key = canonicalize(&wt).unwrap_or_else(|_| wt.clone());
            if active_cwds.contains(&wt_key) {
                continue;
            }
            if project_root.as_ref().is_some_and(|root| root == &wt_key) {
                continue;
            }
            if !to_remove.contains(&wt_key) {
                to_remove.push(wt_key);
            }
        }
        to_remove
    }

    pub(in crate::crew) fn stop_goal_workers(
        self: &Arc<Self>,
        thread: &Thread,
        goal: &CrewGoal,
    ) -> CoreResult<()> {
        let ids: HashSet<_> = goal.attempts.iter().map(|a| a.task_id.as_str()).collect();
        let children = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.goal_idle_rounds.remove(&thread.id);
            reg.goal_ci_rechecks.remove(&thread.id);
            crate::crew::stall::clear_parent(&mut reg, &thread.id);
            reg.wake.discard_goal_tasks(&thread.id, &ids);
            for task in &ids {
                reg.goal_proofs.remove(*task);
                reg.task_target_repo.remove(*task);
                reg.helper_caller_by_task.remove(*task);
            }
            let mut children = Vec::new();
            let ChannelRunRegistry {
                active_by_child,
                active_run_fence_by_child,
                ..
            } = &mut *reg;
            active_by_child.retain(|child, run| {
                if run.parent_thread_id == thread.id && ids.contains(run.task_id.as_str()) {
                    active_run_fence_by_child.remove(child);
                    children.push(child.clone());
                    return false;
                }
                true
            });
            children
        };
        self.persist_crew_wake_state();
        for child in children {
            if let Ok(worker) = self.store.thread(&child)
                && let Some(run) = worker.active_run
            {
                let _ = self.runs.cancel(&run.id);
            }
        }
        self.crew.channels.discard_goal_routes(&thread.id, &ids);
        for snap in self.crew.bot_drain.remove_goal_tasks(&thread.id, &ids)? {
            self.crew.channels.sync_bot_finished(
                &thread.id,
                &snap.bot_id,
                &snap,
                "Stopped".into(),
                None,
                None,
            );
        }
        if let Some(run_id) = self.store.remove_goal_wakes(&thread.id, &goal.id)? {
            let _ = self.runs.cancel(&run_id);
        }
        self.kick_channel_drain(thread.project_id.clone());
        Ok(())
    }

    /// Cancels ONLY the named bot's active worker run on `thread_id` (NEVER cancelling the parent
    /// Chief of Staff run), pauses/settles its drain slot cleanly so `"continue"` can resume it,
    /// releases its `max_parallel_bots` slot, and returns the updated thread bots snapshot.
    pub(crate) fn stop_channel_bot(
        self: &Arc<Self>,
        thread_id: &str,
        bot_id: &str,
    ) -> CoreResult<ThreadBotsResponse> {
        let needle = bot_id.trim();
        let canonical_bot_id = {
            let current = self.crew.channels.thread_bots(thread_id);
            current
                .bots
                .iter()
                .find(|b| {
                    b.bot_id.eq_ignore_ascii_case(needle) || b.bot_name.eq_ignore_ascii_case(needle)
                })
                .map(|b| b.bot_id.clone())
                .or_else(|| {
                    self.crew
                        .bot_drain
                        .thread_snapshots(thread_id)
                        .into_iter()
                        .find(|s| s.bot_id.eq_ignore_ascii_case(needle))
                        .map(|s| s.bot_id)
                })
                .unwrap_or_else(|| needle.to_owned())
        };

        let (stopped_child, stopped_active, fallback_child_id) = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let active_key = reg
                .active_by_child
                .iter()
                .find(|(_, run)| {
                    run.parent_thread_id == thread_id
                        && (run.bot_id.eq_ignore_ascii_case(&canonical_bot_id)
                            || run.bot_name.eq_ignore_ascii_case(needle))
                })
                .map(|(child_id, _)| child_id.clone());
            let removed = active_key
                .as_ref()
                .and_then(|child_id| reg.remove_active_child(child_id));
            if let Some(active) = &removed {
                reg.goal_proofs.remove(&active.task_id);
            }
            let persistent = reg
                .persistent_child
                .get(&(thread_id.to_owned(), canonical_bot_id.clone()))
                .cloned();
            (active_key, removed, persistent)
        };

        // Cancel ONLY this bot's worker run — never the parent thread's run.
        let child_to_cancel = stopped_child.as_deref().or(fallback_child_id.as_deref());
        if let Some(child_id) = child_to_cancel
            && let Ok(child) = self.store.thread(child_id)
            && let Some(active_run) = child.active_run
        {
            let _ = self.runs.cancel(&active_run.id);
        }

        let task_id = stopped_active
            .as_ref()
            .map(|a| a.task_id.clone())
            .or_else(|| {
                self.crew
                    .bot_drain
                    .snapshot(thread_id, &canonical_bot_id)
                    .and_then(|s| s.active_task_id)
            })
            .unwrap_or_default();

        let handoff = child_to_cancel.and_then(|cid| {
            self.persist_retired_worker_handoff(
                thread_id,
                cid,
                (!task_id.is_empty()).then_some(task_id.as_str()),
            )
        });

        if !task_id.is_empty()
            && self
                .store
                .crew_goal(thread_id)?
                .is_some_and(|g| g.attempts.iter().any(|a| a.task_id == task_id))
        {
            self.record_goal_outcome(
                thread_id,
                &task_id,
                "cancelled",
                Some("Worker stopped by the person."),
            );
            self.pause_current_goal(
                thread_id,
                "A worker was stopped. Review its changes before resuming.",
            );
        }
        let _ = self.crew.channels.pause_bot_task(
            thread_id,
            &canonical_bot_id,
            &task_id,
            "Stopped".to_owned(),
            handoff.clone(),
            None,
        );

        if let Some(active) = stopped_active {
            let outcome_target = self.resolve_bot_outcome_target(
                thread_id,
                &active.origin,
                active.caller_thread_id.as_deref(),
            );
            self.post_bot_outcome_to_parent(super::drain::BotOutcomePost {
                parent_thread_id: &outcome_target,
                bot_id: &active.bot_id,
                bot_name: &active.bot_name,
                role: active.role,
                task_id: &active.task_id,
                child_thread_id: stopped_child.as_deref(),
                child_run: None,
                worktree: active.worktree.as_deref(),
                status: "Stopped",
                summary: handoff.as_deref(),
                error: None,
                review_gate: None,
                caller_run_id: active.batch_run_id.as_deref(),
            });
            self.record_cos_wake_outcome(
                &outcome_target,
                &active.project_id,
                BotWakeOutcome {
                    review_notice: None,
                    bot_id: active.bot_id.clone(),
                    bot_name: active.bot_name.clone(),
                    task_id: active.task_id.clone(),
                    status: "Stopped".to_owned(),
                    summary: handoff,
                    error: None,
                },
            );
            self.kick_channel_drain(active.project_id);
        } else if let Some(snap) = self.crew.bot_drain.snapshot(thread_id, &canonical_bot_id) {
            self.kick_channel_drain(snap.project_id);
        }

        // A queued direct message whose waiting item this stop dropped is settled honestly; a
        // message still waiting behind a paused item or already delivered is left alone.
        if let Err(error) = self.settle_orphaned_direct_messages_for_thread(
            thread_id,
            "Stopped before this message started.",
            "Stopped before the run was confirmed.",
        ) {
            tracing::warn!(%error, %thread_id, "could not settle stopped direct messages");
        }

        Ok(self.crew.channels.thread_bots(thread_id))
    }

    /// Cancels all active delegated bot runs on `thread_id`, clears queued tasks and pending
    /// Chief-of-Staff wake batches, resets `ThreadChannelService::stop_all`, and returns the
    /// updated thread bots snapshot (never cancelling the parent Chief of Staff run).
    pub(crate) fn stop_all_channel_bots(
        self: &Arc<Self>,
        thread_id: &str,
    ) -> CoreResult<ThreadBotsResponse> {
        self.stop_active_goal(thread_id)?;
        let (stopped_runs, persistent_children) = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.goal_idle_rounds.remove(thread_id);
            crate::crew::stall::clear_parent(&mut reg, thread_id);
            reg.wake.clear_thread(thread_id);
            let active_keys: Vec<String> = reg
                .active_by_child
                .iter()
                .filter(|(_, run)| run.parent_thread_id == thread_id)
                .map(|(child_id, _)| child_id.clone())
                .collect();
            let mut removed = Vec::with_capacity(active_keys.len());
            for child_id in active_keys {
                if let Some(entry) = reg.remove_active_child(&child_id) {
                    reg.goal_proofs.remove(&entry.task_id);
                    removed.push((child_id, entry));
                }
            }
            let persistent: Vec<String> = reg
                .persistent_child
                .iter()
                .filter(|((parent, _), _)| parent == thread_id)
                .map(|(_, child_id)| child_id.clone())
                .collect();
            (removed, persistent)
        };

        let mut cleared: Vec<String> = persistent_children.clone();
        cleared.extend(stopped_runs.iter().map(|(child_id, _)| child_id.clone()));
        self.invalidate_wake_baselines(thread_id, &cleared);

        let mut affected_projects: BTreeSet<String> = self
            .crew
            .bot_drain
            .thread_snapshots(thread_id)
            .into_iter()
            .map(|s| s.project_id)
            .collect();

        let mut cancelled_children: BTreeSet<String> = BTreeSet::new();
        for (child_id, active) in &stopped_runs {
            affected_projects.insert(active.project_id.clone());
            cancelled_children.insert(child_id.clone());
            if let Ok(child) = self.store.thread(child_id)
                && let Some(active_run) = child.active_run
            {
                let _ = self.runs.cancel(&active_run.id);
            }
        }
        for child_id in persistent_children {
            if cancelled_children.insert(child_id.clone())
                && let Ok(child) = self.store.thread(&child_id)
                && let Some(active_run) = child.active_run
            {
                let _ = self.runs.cancel(&active_run.id);
            }
        }

        self.crew.channels.stop_all(thread_id);

        for (child_id, active) in stopped_runs {
            let handoff = self.persist_retired_worker_handoff(
                thread_id,
                &child_id,
                Some(active.task_id.as_str()),
            );
            let outcome_target = self.resolve_bot_outcome_target(
                thread_id,
                &active.origin,
                active.caller_thread_id.as_deref(),
            );
            self.post_bot_outcome_to_parent(super::drain::BotOutcomePost {
                parent_thread_id: &outcome_target,
                bot_id: &active.bot_id,
                bot_name: &active.bot_name,
                role: active.role,
                task_id: &active.task_id,
                child_thread_id: Some(&child_id),
                child_run: None,
                worktree: active.worktree.as_deref(),
                status: "Stopped",
                summary: handoff.as_deref(),
                error: None,
                review_gate: None,
                caller_run_id: active.batch_run_id.as_deref(),
            });
        }

        for project_id in affected_projects {
            self.kick_channel_drain(project_id);
        }
        // Stop All clears every queued item; queued direct messages become declined and rows whose
        // slot was granted but whose run never confirmed become uncertain, never stuck queued.
        if let Err(error) = self.settle_orphaned_direct_messages_for_thread(
            thread_id,
            "Stopped all bots before this message started.",
            "Stopped all bots before the run was confirmed.",
        ) {
            tracing::warn!(%error, %thread_id, "could not settle stopped direct messages");
        }

        Ok(self.crew.channels.thread_bots(thread_id))
    }

    fn persist_retired_worker_handoff(
        &self,
        parent_thread_id: &str,
        child_thread_id: &str,
        task_id: Option<&str>,
    ) -> Option<String> {
        let leg = self.store.recovery_handoff(child_thread_id).ok();
        let legacy = leg
            .as_deref()
            .map(|t| redact(t).trim().to_owned())
            .filter(|t| !t.is_empty());
        let child = self.store.thread(child_thread_id).ok()?;
        let goal = self
            .store
            .crew_goal(parent_thread_id)
            .ok()
            .flatten()
            .map(|g| g.plan.objective);
        let mut outcomes = Vec::new();
        if let Some(tid) = task_id
            && let Ok(Some(task)) = self.store.crew_task(tid)
        {
            let d = task
                .stop_reason
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&task.state);
            outcomes.push(format!("task {}: {}", task.id, d.trim()));
        }
        outcomes.extend(legacy.iter().cloned());
        let eng = Some(child.engine.as_str());
        let built = build_crew_handoff(
            &self.store,
            child_thread_id,
            eng,
            None,
            goal.as_deref(),
            None,
            &outcomes,
        )
        .ok();
        let sum = built
            .map(|h| redact(&h.summary_text).trim().to_owned())
            .filter(|s| !s.is_empty());
        legacy.or(sum)
    }
}

#[cfg(test)]
mod tests {
    use super::super::restore::latest_crew_handoff;
    use super::super::wake::tests::crew_threads;
    use crate::testing::TempDir;
    use orbyn_contracts::{AgUiEvent, ContextHandoffStrategy};

    #[test]
    fn worker_retire_handoff_persists_crew_handoff_and_preserves_redacted_fallback() {
        let dir = TempDir::new();
        let (core, lead, worker) = crew_threads(&dir);
        let secret = "sk-ant-secret1234567890abcd";
        let ev = AgUiEvent::TextMessageContent {
            message_id: "m1".into(),
            delta: format!("Last step {secret}"),
        };
        core.store.append_thread_event(&worker.id, &ev).unwrap();
        let s = core
            .persist_retired_worker_handoff(&lead.id, &worker.id, None)
            .unwrap();
        assert!(!s.contains(secret));
        let saved = latest_crew_handoff(&core.store, &worker.id).unwrap();
        assert_eq!(saved.strategy, ContextHandoffStrategy::CrewHandoff);
        assert!(!saved.summary_text.contains(secret));
    }
}
