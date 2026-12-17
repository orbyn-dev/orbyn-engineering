use std::sync::atomic::Ordering;

use super::projection::{digest, trigger_parts};
use super::*;
use crate::app::Core;

impl Core {
    /// Builds the observation for a protected edge and commits it after the enqueue call. The
    /// target thread is read only to attribute the record to its project; no plan reads happen.
    /// A missing target thread returns a disabled pending (no candidate) intentionally: the existing
    /// enqueue fails/refuses on its own and the observation does not invent an unavailable candidate.
    pub(in crate::crew) fn observe_wake_before(
        &self,
        target_thread_id: &str,
        edge: WakeEdge,
    ) -> PendingWakeObservation {
        let observation = &self.crew.wake_observation;
        if !observation.enabled.load(Ordering::Relaxed) {
            return PendingWakeObservation::disabled();
        }
        let Ok(thread) = self.store.thread(target_thread_id) else {
            return PendingWakeObservation::disabled();
        };
        let project_id = thread.project_id.clone();
        let role = if self.is_channel_bot_thread(target_thread_id) {
            TargetRole::TaskLead
        } else {
            TargetRole::Lead
        };
        let outcomes = edge.outcome_counts();
        if edge.is_protected() {
            return PendingWakeObservation::new(PendingInner {
                key: (project_id, target_thread_id.to_owned()),
                role,
                edge: edge.code(),
                class: WakeObservationClass::Protected,
                condition: Some(WakeCondition::EdgeProtected),
                changed: Vec::new(),
                work_active: false,
                outcomes,
                fingerprint: None,
            });
        }
        let goal = match self.store.crew_goal(target_thread_id) {
            Ok(goal) => goal,
            Err(_) => {
                return unavailable_pending(
                    (project_id, target_thread_id.to_owned()),
                    role,
                    edge.code(),
                    outcomes,
                    WakeCondition::StateUnreadable,
                );
            }
        };
        let Some(parts) = trigger_parts(&edge, goal.as_ref()) else {
            return unavailable_pending(
                (project_id, target_thread_id.to_owned()),
                role,
                edge.code(),
                outcomes,
                WakeCondition::TriggerMissing,
            );
        };
        let trigger = digest(&parts);
        let Some(gathered) =
            self.gather_plan_state(&thread, target_thread_id, role, goal.as_ref(), &trigger)
        else {
            return unavailable_pending(
                (project_id, target_thread_id.to_owned()),
                role,
                edge.code(),
                outcomes,
                WakeCondition::StateUnreadable,
            );
        };
        let mut fingerprint = gathered.fingerprint;
        let key = (project_id, target_thread_id.to_owned());
        let (class, condition, changed) = {
            let state = observation.lock_state();
            let epoch = state.guidance.get(target_thread_id).copied().unwrap_or(0);
            fingerprint.set(
                WakeObservedField::Guidance,
                digest(&[format!("guidance:{epoch}"), role.code().to_owned()]),
            );
            match state.baselines.get(&key) {
                None => (
                    WakeObservationClass::BaselineUnknown,
                    Some(WakeCondition::BaselineMissing),
                    Vec::new(),
                ),
                Some(baseline) => {
                    let changed: Vec<WakeObservedField> = WakeObservedField::ALL
                        .iter()
                        .copied()
                        .filter(|field| baseline.fingerprint.get(*field) != fingerprint.get(*field))
                        .collect();
                    if changed.is_empty() {
                        if gathered.work_active {
                            (WakeObservationClass::RedundantCandidate, None, changed)
                        } else {
                            (
                                WakeObservationClass::UnchangedIdle,
                                Some(WakeCondition::WorkIdle),
                                changed,
                            )
                        }
                    } else {
                        (WakeObservationClass::Changed, None, changed)
                    }
                }
            }
        };
        PendingWakeObservation::new(PendingInner {
            key,
            role,
            edge: edge.code(),
            class,
            condition,
            changed,
            work_active: gathered.work_active,
            outcomes,
            fingerprint: Some(fingerprint),
        })
    }
    /// Commits the observation after the existing enqueue call. Never changes control flow:
    /// baseline advances only after a successful automatic enqueue; protected edges clear it.
    pub(in crate::crew) fn commit_wake_observation(
        &self,
        pending: PendingWakeObservation,
        enqueued: bool,
    ) {
        let Some(inner) = pending.inner else {
            return;
        };
        let observation = &self.crew.wake_observation;
        let record = {
            let mut state = observation.lock_state();
            state.seq = state.seq.saturating_add(1);
            let seq = state.seq;
            let recorded = RecordedWakeObservation {
                schema: OBSERVATION_SCHEMA,
                seq,
                edge: inner.edge,
                class: inner.class.code(),
                changed: inner.changed.iter().map(|field| field.code()).collect(),
                condition: inner.condition.map(WakeCondition::code),
                target_role: inner.role.code(),
                work_active: inner.work_active,
                enqueued,
                outcomes: inner.outcomes,
            };
            if !state.counters.contains_key(&inner.key.0)
                && state.counters.len() >= MAX_PROJECT_COUNTERS
                && let Some(oldest) = state
                    .counters
                    .iter()
                    .min_by(|left, right| {
                        left.1
                            .last_seq
                            .cmp(&right.1.last_seq)
                            .then_with(|| left.0.cmp(right.0))
                    })
                    .map(|(project, _)| project.clone())
            {
                state.counters.remove(&oldest);
            }
            let counters = state.counters.entry(inner.key.0.clone()).or_default();
            counters.last_seq = seq;
            if inner.class == WakeObservationClass::Protected {
                counters.protected_candidates = counters.protected_candidates.saturating_add(1);
                if enqueued {
                    counters.protected_enqueued = counters.protected_enqueued.saturating_add(1);
                }
            } else {
                counters.automatic_candidates = counters.automatic_candidates.saturating_add(1);
                if enqueued {
                    counters.automatic_enqueued = counters.automatic_enqueued.saturating_add(1);
                } else {
                    counters.enqueue_failed = counters.enqueue_failed.saturating_add(1);
                }
                match inner.class {
                    WakeObservationClass::Changed => {
                        counters.changed_candidates = counters.changed_candidates.saturating_add(1);
                    }
                    WakeObservationClass::RedundantCandidate => {
                        counters.redundant_candidates =
                            counters.redundant_candidates.saturating_add(1);
                    }
                    WakeObservationClass::UnchangedIdle => {
                        counters.unchanged_idle_candidates =
                            counters.unchanged_idle_candidates.saturating_add(1);
                    }
                    WakeObservationClass::BaselineUnknown => {
                        counters.baseline_unknown_candidates =
                            counters.baseline_unknown_candidates.saturating_add(1);
                    }
                    WakeObservationClass::Unavailable => {
                        counters.unavailable_candidates =
                            counters.unavailable_candidates.saturating_add(1);
                    }
                    WakeObservationClass::Protected => {}
                }
            }
            if inner.class == WakeObservationClass::Protected {
                state.baselines.remove(&inner.key);
            } else if enqueued && let Some(fingerprint) = inner.fingerprint.clone() {
                if !state.baselines.contains_key(&inner.key)
                    && state.baselines.len() >= MAX_TARGET_BASELINES
                    && let Some(oldest) = state
                        .baselines
                        .iter()
                        .min_by(|left, right| {
                            left.1
                                .last_seq
                                .cmp(&right.1.last_seq)
                                .then_with(|| left.0.cmp(right.0))
                        })
                        .map(|(key, _)| key.clone())
                {
                    state.baselines.remove(&oldest);
                }
                state.baselines.insert(
                    inner.key.clone(),
                    BaselineEntry {
                        fingerprint,
                        last_seq: seq,
                    },
                );
            }
            state.records.push_back(ObservationEntry {
                project_id: inner.key.0.clone(),
                recorded: recorded.clone(),
            });
            while state.records.len() > MAX_OBSERVATION_RECORDS {
                state.records.pop_front();
            }
            recorded
        };
        tracing::info!(
            target: "crew::wake_observe",
            schema = record.schema,
            seq = record.seq,
            edge = record.edge,
            class = record.class,
            changed = %record.changed.join(","),
            condition = record.condition.unwrap_or(""),
            target_role = record.target_role,
            work_active = record.work_active,
            enqueued = record.enqueued,
            done = record.outcomes.done,
            failed = record.outcomes.failed,
            stopped = record.outcomes.stopped,
            other = record.outcomes.other,
            total = record.outcomes.total,
            "chief wake observation"
        );
    }
    /// Bumps the in-memory human-guidance epoch for a thread. Called only from
    /// `note_crew_human_message`; never persists and never changes wake state. Eviction at
    /// MAX_GUIDANCE_TARGETS prefers a target without a baseline and may conservatively reset an
    /// epoch, which can only cause a later `changed`, never a false redundancy.
    pub(in crate::crew) fn note_wake_guidance(&self, thread_id: &str) {
        let observation = &self.crew.wake_observation;
        let mut state = observation.lock_state();
        if !state.guidance.contains_key(thread_id) && state.guidance.len() >= MAX_GUIDANCE_TARGETS {
            let removable = state
                .guidance
                .keys()
                .find(|key| !state.baselines.keys().any(|(_, thread)| thread == *key))
                .cloned();
            if let Some(key) = removable {
                state.guidance.remove(&key);
            } else if let Some(key) = state.guidance.keys().next().cloned() {
                state.guidance.remove(&key);
            }
        }
        let epoch = state.guidance.entry(thread_id.to_owned()).or_insert(0);
        *epoch = epoch.saturating_add(1);
    }
    /// Invalidates in-memory baselines for a stopped/cleared thread and its nested helper children.
    /// Called from the existing wake-clear and stop-all/archive paths.
    pub(in crate::crew) fn invalidate_wake_baselines(&self, thread_id: &str, children: &[String]) {
        let observation = &self.crew.wake_observation;
        let mut state = observation.lock_state();
        state.baselines.retain(|(_, thread), _| {
            thread != thread_id && !children.iter().any(|child| child == thread)
        });
    }
    /// Test-only switch so the same fixture can run with observation enabled and disabled.
    #[cfg(any(test, feature = "test-support"))]
    #[allow(dead_code)]
    pub(crate) fn set_wake_observation_enabled(&self, enabled: bool) {
        self.crew
            .wake_observation
            .enabled
            .store(enabled, Ordering::Relaxed);
    }
    /// Test-only project-scoped snapshot: counters, recorded views and baseline count only.
    #[cfg(any(test, feature = "test-support"))]
    #[allow(dead_code)]
    pub(crate) fn wake_observation_snapshot(&self, project_id: &str) -> WakeObservationSnapshot {
        let state = self.crew.wake_observation.lock_state();
        WakeObservationSnapshot {
            counters: state.counters.get(project_id).cloned().unwrap_or_default(),
            records: state
                .records
                .iter()
                .filter(|entry| entry.project_id == project_id)
                .map(|entry| entry.recorded.clone())
                .collect(),
            baselines: state
                .baselines
                .keys()
                .filter(|(project, _)| project == project_id)
                .count(),
        }
    }
    /// Test-only global baseline count across all projects (not project-scoped); the snapshot above is
    /// project-scoped. Used by cap/eviction assertions.
    #[cfg(any(test, feature = "test-support"))]
    #[allow(dead_code)]
    pub(crate) fn wake_observation_baseline_count(&self) -> usize {
        self.crew.wake_observation.lock_state().baselines.len()
    }
}
