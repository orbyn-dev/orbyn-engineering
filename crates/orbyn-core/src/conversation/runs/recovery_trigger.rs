//! Order 3 Slice 3: bounded host-triggered compaction, the context-rejection retry-once
//! and the closed records around them. All of this runs after a run has closed and its thread
//! is idle; it reuses the existing `/compact` admission path, never adds a scheduler, table,
//! ledger or summarizer, and is OFF unless the person opts in per project/global with
//! `context_recovery_host_trigger`.

use super::*;

use orbyn_contracts::ContextHandoffStrategy;

use super::overflow_rotation::{
    BG_WAIT_MSG, OverflowCheckInput, OverflowDecision, effective_model_window,
    estimate_text_tokens, evaluate_overflow, fresh_handoff_budget, has_active_background_work,
};
use crate::agents::context_recovery::{
    CompactionOwner, CompactionRoute, HostTriggerDecision, HostTriggerInputs, HostTriggerRun,
    PendingRetry, RecoveryCode, RecoveryExtras, RetryDecision, classify_context_rejection,
    current_generation, decide_host_trigger, decide_retry, effective_capacity, host_attempt_spent,
    is_channel_bot_child, latest_episode, pick_model_window, read_occupancy_from_store, retry_used,
    route_for, run_recovery_facts, write_recovery,
};
use crate::settings::preferences::stored_preference;
use crate::util::sha256_hex;

const HOST_TRIGGER_SETTING: &str = "context_recovery_host_trigger";

impl RunManager {
    fn note_trigger(
        &self,
        thread: &Thread,
        route: &CompactionRoute,
        generation: &str,
        code: RecoveryCode,
        extras: &RecoveryExtras<'_>,
    ) {
        if let Err(error) =
            write_recovery(&self.store, thread, None, route, generation, code, extras)
        {
            tracing::warn!(%error, thread = %thread.id, "could not record a host compaction observation");
        }
    }

    fn note_skip_owner(
        &self,
        thread: &Thread,
        route: &CompactionRoute,
        generation: &str,
        episode: Option<&str>,
        code: RecoveryCode,
    ) {
        self.note_trigger(
            thread,
            route,
            generation,
            code,
            &RecoveryExtras {
                episode,
                skip_owner_selected: true,
                ..Default::default()
            },
        );
    }

    fn host_trigger_enabled(&self, thread: &Thread) -> bool {
        stored_preference(&self.store, HOST_TRIGGER_SETTING, Some(&thread.project_id))
            .is_ok_and(|value| value == json!(true))
    }

    fn route_for_run(&self, thread: &Thread) -> CompactionRoute {
        match self.engines.driver(&thread.engine) {
            Ok(driver) => route_for(&self.store, &thread.engine, driver.as_ref()),
            Err(_) => CompactionRoute::unsupported(),
        }
    }

    async fn model_window(&self, thread: &Thread) -> Option<u64> {
        let catalog = self.engines.models(&thread.engine, false).await.ok()?;
        // A named model that the catalog does not list is unknown capacity: never borrow the
        // default/first model's window. Default/first applies only to an unnamed thread model.
        pick_model_window(&catalog.models, thread.model.as_deref())
    }

    /// Called by `RunManager` after every run closes and its thread has been drained. Never
    /// admits a run while another run or queued message owns the thread.
    pub(crate) async fn recovery_after_run(
        self: &Arc<Self>,
        thread_id: &str,
        run_id: &str,
        prompt: &str,
    ) {
        let Ok(thread) = self.store.thread(thread_id) else {
            return;
        };
        let route = self.route_for_run(&thread);
        let generation = current_generation(&self.store, thread_id, Some(run_id));
        let episode = latest_episode(&self.store, thread_id);
        let run = self.store.run(run_id).ok();
        let host_run = self
            .host_trigger_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(run_id);
        if let Some(_host) = host_run {
            let completed = run
                .as_ref()
                .is_some_and(|run| run.state == RunState::Completed);
            let extras = RecoveryExtras {
                episode: episode.as_deref(),
                compaction: Some(1),
                ..Default::default()
            };
            self.note_trigger(
                &thread,
                &route,
                &generation,
                if completed {
                    RecoveryCode::HostCompactionCompleted
                } else {
                    RecoveryCode::HostCompactionFailed
                },
                &extras,
            );
            let pending = self
                .pending_retries
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(thread_id);
            match (pending, completed) {
                (Some(pending), true) if pending.generation == generation => {
                    let reduced = RecoveryExtras {
                        episode: episode.as_deref(),
                        compaction: Some(1),
                        skip_owner_selected: true,
                        ..Default::default()
                    };
                    self.note_trigger(
                        &thread,
                        &route,
                        &generation,
                        RecoveryCode::ReductionSucceeded,
                        &reduced,
                    );
                    self.note_trigger(
                        &thread,
                        &route,
                        &generation,
                        RecoveryCode::RetryAllowed,
                        &reduced,
                    );
                    if let Err(error) =
                        self.admit(thread_id, &pending.prompt, "system:recovery_retry")
                    {
                        tracing::debug!(%error, thread = %thread_id, "could not admit the one retry");
                        self.pause_rejection(
                            &thread,
                            &route,
                            &generation,
                            RecoveryCode::RetryExhausted,
                            episode.as_deref(),
                        );
                    }
                }
                (Some(_pending), true) => {
                    // The session/generation changed between the rejection and the host
                    // compaction (new session or engine restart); replaying the held prompt under
                    // a different generation is unsafe, so clear it and pause with a named cause.
                    self.pause_rejection(
                        &thread,
                        &route,
                        &generation,
                        RecoveryCode::StaleGeneration,
                        episode.as_deref(),
                    );
                }
                (Some(_pending), false) => {
                    self.pause_rejection(
                        &thread,
                        &route,
                        &generation,
                        RecoveryCode::RetryExhausted,
                        episode.as_deref(),
                    );
                }
                (None, _) => {}
            }
            return;
        }

        // The run window is that run's own events, paged, and the rest of the decision reads the
        // filtered/paged recovery records and newest usage/compaction rows. No decision depends
        // on a fixed first-5,000-events thread prefix.
        let facts = run_recovery_facts(&self.store, thread_id, run_id);
        let channel_bot = is_channel_bot_child(&thread)
            || self
                .crew
                .get()
                .and_then(Weak::upgrade)
                .is_some_and(|core| core.is_channel_bot_thread(thread_id));
        let acted = facts.acted;
        let native_reduction = facts.native_reduction;
        let failed = run
            .as_ref()
            .is_some_and(|run| run.state == RunState::Failed);
        if failed {
            let error = run
                .as_ref()
                .and_then(|run| run.error.as_deref())
                .unwrap_or("");
            let classified = classify_context_rejection(error, facts.error_code.as_deref());
            if let Some(_rejection) = classified {
                let base = RecoveryExtras {
                    episode: episode.as_deref(),
                    ..Default::default()
                };
                self.note_trigger(
                    &thread,
                    &route,
                    &generation,
                    RecoveryCode::ContextRejected,
                    &base,
                );
                if channel_bot {
                    // Q4: channel bots pause on the channel path (run_ended owns the checkpoint);
                    // never auto-continue or host-trigger outside channel tracking.
                    self.note_skip_owner(
                        &thread,
                        &route,
                        &generation,
                        episode.as_deref(),
                        RecoveryCode::ReplayUnsafe,
                    );
                    return;
                }
                let pause = |code| {
                    self.pause_rejection(&thread, &route, &generation, code, episode.as_deref())
                };
                let retry_already = retry_used(&self.store, thread_id, &generation);
                let host_used = host_attempt_spent(&self.store, thread_id, &generation);
                match decide_retry(true, acted, native_reduction, retry_already) {
                    RetryDecision::Retry => {
                        for code in [RecoveryCode::ReductionSucceeded, RecoveryCode::RetryAllowed] {
                            self.note_skip_owner(
                                &thread,
                                &route,
                                &generation,
                                episode.as_deref(),
                                code,
                            );
                        }
                        if let Err(error) = self.admit(thread_id, prompt, "system:recovery_retry") {
                            tracing::debug!(%error, thread = %thread_id, "could not admit the one retry");
                            pause(RecoveryCode::RetryExhausted);
                        }
                    }
                    RetryDecision::Exhausted => pause(RecoveryCode::RetryExhausted),
                    RetryDecision::Unsafe => pause(RecoveryCode::ReplayUnsafe),
                    RetryDecision::NoReduction => {
                        let can_host = self.host_trigger_enabled(&thread)
                            && route.owner == CompactionOwner::HostTriggered
                            && route.manual
                            && !host_used;
                        if can_host {
                            // Hold the rejected prompt for the single retry once the host
                            // compaction succeeds, then trigger the provider's manual compact.
                            self.pending_retries
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .insert(
                                    thread_id.to_owned(),
                                    PendingRetry {
                                        generation: generation.clone(),
                                        prompt: prompt.to_owned(),
                                    },
                                );
                            if !self.request_host_compaction(
                                &thread,
                                &route,
                                &generation,
                                episode.as_deref(),
                            ) {
                                self.pending_retries
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                                    .remove(thread_id);
                                pause(RecoveryCode::RetryExhausted);
                            }
                        } else if route.owner == CompactionOwner::Unsupported
                            && !self.host_trigger_enabled(&thread)
                        {
                            pause(RecoveryCode::UnsupportedRoute);
                        } else {
                            match self.run_overflow_rotation_recovery(&thread, prompt).await {
                                Ok(()) => {
                                    for code in [
                                        RecoveryCode::ReductionSucceeded,
                                        RecoveryCode::RetryAllowed,
                                    ] {
                                        self.note_skip_owner(
                                            &thread,
                                            &route,
                                            &generation,
                                            episode.as_deref(),
                                            code,
                                        );
                                    }
                                    if self
                                        .admit(&thread.id, prompt, "system:overflow_rotation")
                                        .is_err()
                                    {
                                        pause(RecoveryCode::RetryExhausted);
                                    }
                                }
                                Err(RecoveryCode::ReplayUnsafe) => self.note_skip_owner(
                                    &thread,
                                    &route,
                                    &generation,
                                    episode.as_deref(),
                                    RecoveryCode::ReplayUnsafe,
                                ),
                                Err(code) => pause(code),
                            }
                        }
                    }
                }
                return;
            }
        }

        // Safe boundary: a completed solo/lead run; the thread is idle after drain.
        if run
            .as_ref()
            .is_some_and(|run| run.state == RunState::Completed)
            && !channel_bot
        {
            self.boundary_host_trigger(&thread, &route, &generation, episode.as_deref())
                .await;
        }
    }

    async fn boundary_host_trigger(
        self: &Arc<Self>,
        thread: &Thread,
        route: &CompactionRoute,
        generation: &str,
        episode: Option<&str>,
    ) {
        let enabled = self.host_trigger_enabled(thread);
        if !enabled || route.owner != CompactionOwner::HostTriggered || !route.manual {
            return;
        }
        let deduped = |this: &Self| {
            this.note_trigger(
                thread,
                route,
                generation,
                RecoveryCode::HostCompactionDeduped,
                &RecoveryExtras {
                    episode,
                    compaction: Some(1),
                    skip_owner_selected: true,
                    ..Default::default()
                },
            );
        };
        // A queued/active compact at the boundary is deduped rather than stacked.
        let active = self
            .store
            .thread(&thread.id)
            .ok()
            .and_then(|thread| thread.active_run);
        if active.is_some() {
            deduped(self);
            return;
        }
        let stored_usage = self.store.usage(&thread.id).ok().flatten();
        let capacity = effective_capacity(
            self.model_window(thread).await,
            stored_usage.as_ref().and_then(|usage| usage.context_window),
        );
        let occupancy = read_occupancy_from_store(&self.store, &thread.id, stored_usage.as_ref());
        let inputs = HostTriggerInputs {
            capacity,
            occupancy,
        };
        let decision = decide_host_trigger(route, true, false, inputs, false);
        if host_attempt_spent(&self.store, &thread.id, generation) {
            if decision == HostTriggerDecision::Trigger {
                deduped(self);
            }
            return;
        }
        let code = match decision {
            HostTriggerDecision::Trigger => {
                self.request_host_compaction(thread, route, generation, episode);
                return;
            }
            HostTriggerDecision::CapacityUnknown => RecoveryCode::CapacityUnknown,
            HostTriggerDecision::OccupancyUnknown => RecoveryCode::OccupancyUnknown,
            HostTriggerDecision::ThresholdNotMet => RecoveryCode::ThresholdNotMet,
            _ => return,
        };
        self.note_skip_owner(thread, route, generation, episode, code);
    }

    /// Record the one automatic host attempt, then admit the provider's own manual compaction
    /// through the existing `/compact` run path. Returns true when the run was admitted.
    fn request_host_compaction(
        self: &Arc<Self>,
        thread: &Thread,
        route: &CompactionRoute,
        generation: &str,
        episode: Option<&str>,
    ) -> bool {
        let extras = RecoveryExtras {
            episode,
            compaction: Some(1),
            skip_owner_selected: true,
            ..Default::default()
        };
        self.note_trigger(
            thread,
            route,
            generation,
            RecoveryCode::HostCompactionRequested,
            &extras,
        );
        match self.admit(&thread.id, "/compact", "system:host_compaction") {
            Ok(run) => {
                self.host_trigger_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(
                        run.id,
                        HostTriggerRun {
                            thread_id: thread.id.clone(),
                            generation: generation.to_owned(),
                        },
                    );
                true
            }
            Err(error) => {
                tracing::debug!(%error, thread = %thread.id, "could not admit a host-triggered compact run");
                self.note_trigger(
                    thread,
                    route,
                    generation,
                    RecoveryCode::HostCompactionFailed,
                    &extras,
                );
                false
            }
        }
    }

    /// Pause after a rejection: preserve the existing handoff as a closed checkpoint, name the
    /// terminal cause, and never start another run.
    pub(super) fn pause_rejection(
        &self,
        thread: &Thread,
        route: &CompactionRoute,
        generation: &str,
        terminal: RecoveryCode,
        episode: Option<&str>,
    ) {
        let handoff = self.store.recovery_handoff(&thread.id).unwrap_or_default();
        if handoff.trim().is_empty() {
            self.note_skip_owner(
                thread,
                route,
                generation,
                episode,
                RecoveryCode::CheckpointUnavailable,
            );
        } else {
            if let Err(error) = self.store.set_handoff(&thread.id, &handoff) {
                tracing::debug!(%error, thread = %thread.id, "could not preserve the rejection handoff");
            }
            let digest = sha256_hex(handoff.as_bytes());
            self.note_trigger(
                thread,
                route,
                generation,
                RecoveryCode::CheckpointSaved,
                &RecoveryExtras {
                    episode,
                    handoff_digest: Some(&digest),
                    skip_owner_selected: true,
                    ..Default::default()
                },
            );
        }
        self.note_skip_owner(thread, route, generation, episode, terminal);
    }

    async fn run_overflow_rotation_recovery(
        &self,
        thread: &Thread,
        prompt: &str,
    ) -> std::result::Result<(), RecoveryCode> {
        let (s, tid) = (&self.store, &thread.id);
        let ready = s.latest_ready_context_handoff(tid).ok().flatten();
        if ready.is_some_and(|h| h.strategy == ContextHandoffStrategy::OverflowRotation) {
            return Err(RecoveryCode::RetryExhausted);
        }
        if has_active_background_work(s, tid) {
            let _ = s.note_thread_event(tid, "engine.warning", json!({"message": BG_WAIT_MSG}));
            return Err(RecoveryCode::ReplayUnsafe);
        }
        let (win, _, cap) = self
            .resolve_overflow_window(thread, thread.model.as_deref())
            .await;
        let chk = OverflowCheckInput {
            model_window_tokens: win,
            prompt_text: prompt,
            auto_rotate_enabled: true,
            token_cap_override: cap,
            ..Default::default()
        };
        if let OverflowDecision::RejectPromptTooLarge { message, .. } = evaluate_overflow(&chk) {
            let _ = s.note_thread_event(tid, "engine.warning", json!({"message": message}));
            return Err(RecoveryCode::RetryExhausted);
        }
        let (t, b) = fresh_handoff_budget(
            effective_model_window(win, cap),
            estimate_text_tokens(prompt),
        );
        let res = self.commit_overflow_rotation(thread, None, t, b);
        res.map(|_| ()).map_err(|_| RecoveryCode::RetryExhausted)
    }
}

#[cfg(test)]
mod tests {
    use super::super::overflow_rotation::tests::{Rig, make_rig, until_terminal};
    use super::*;
    use crate::agents::driver::{EngineEvent, EngineOutcome, RunSpec};
    use crate::testing::poll_until;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::mpsc::Sender;

    async fn run_case(fail_both: bool) -> (Rig, usize) {
        let calls = Arc::new(AtomicUsize::new(0));
        let c = calls.clone();
        let cb = Arc::new(move |s: RunSpec, ev: Sender<EngineEvent>| {
            let n = c.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = ev.send(EngineEvent::Session(format!("s-{n}"))).await;
                let out = if n == 0 || fail_both {
                    EngineOutcome::Failed("context length exceeded".into())
                } else {
                    assert!(s.resume.is_none());
                    let m = AgUiEvent::TextMessageContent {
                        message_id: "m1".into(),
                        delta: "ok".into(),
                    };
                    let _ = ev.send(m.into()).await;
                    EngineOutcome::Completed
                };
                let _ = ev.send(EngineEvent::Finished(out)).await;
            })
        });
        let r = make_rig("fx", cb).await;
        let st = &r.core.store;
        let p = st.thread(&r.thread).unwrap().project_id;
        let prefs = [(HOST_TRIGGER_SETTING.into(), json!(true))].into();
        r.core.set_preferences(Some(&p), &prefs).unwrap();
        let id = r.core.runs.admit(&r.thread, "hello", "t").unwrap().id;
        assert_eq!(until_terminal(&r.core, &id).await, RunState::Failed);
        let done = poll_until(Duration::from_secs(10), || {
            if fail_both {
                let evs = st.events_after(&r.thread, 0, 1_000).unwrap();
                evs.iter()
                    .any(|e| format!("{:?}", e.event).contains("retry_exhausted"))
                    .then_some(())
            } else {
                let hs = st.list_context_handoffs(&r.thread).unwrap();
                (calls.load(Ordering::SeqCst) == 2 && !hs.is_empty()).then_some(())
            }
        })
        .await;
        assert!(done.is_some());
        (r, calls.load(Ordering::SeqCst))
    }

    #[tokio::test]
    async fn context_rejection_auto_rotates_once_and_stops_on_second_failure() {
        let (r, n1) = run_case(false).await;
        assert_eq!(n1, 2);
        let hs = r.core.store.list_context_handoffs(&r.thread).unwrap();
        assert_eq!(hs[0].strategy, ContextHandoffStrategy::OverflowRotation);
        let th = r.core.store.thread(&r.thread).unwrap();
        let runs = &r.core.runs;
        runs.commit_overflow_rotation(&th, None, 1_000, 2_000)
            .unwrap();
        let second = runs.run_overflow_rotation_recovery(&th, "hello").await;
        assert_eq!(second, Err(RecoveryCode::RetryExhausted));
        assert_eq!(run_case(true).await.1, 2);
    }
}
