use super::model::{DivergenceClass::*, SimOperation::*, StepOutcome::*, StorageFaultMode::*, *};

#[derive(Debug, Default)]
struct SimState {
    clock: VirtualClock,
    version: Option<ProfileVersion>,
    initial_choice: String,
    committed_choice: Option<String>,
    generation: u64,
    last_write_ms: u64,
    offline_pending: Option<String>,
    history_entries: u32,
}

impl SimState {
    fn commit(&mut self, choice: String, generation: u64) -> StepOutcome {
        self.committed_choice = Some(choice);
        self.generation = generation;
        self.last_write_ms = self.clock.now_ms();
        Applied
    }

    fn bump(&self) -> u64 {
        self.generation.saturating_add(1)
    }

    fn step(&mut self, op: &SimOperation, mode: StorageFaultMode) -> StepOutcome {
        if let AdvanceClock { delta_ms } = op {
            self.clock.advance_ms(*delta_ms);
            return Applied;
        }
        self.clock.tick = self.clock.tick.saturating_add(1);
        if let SeedProfile { version, choice } = op {
            self.version = Some(*version);
            self.initial_choice = choice.clone();
            self.offline_pending = None;
            self.history_entries = 1;
            return self.commit(choice.clone(), 1);
        }
        let Some(cur) = self.version else { return NoOp };
        match op {
            Upgrade { to_version: v } | Reopen { as_version: v } => {
                if !cur.supports_reader(*v) {
                    if mode != UnsafeDowngradeOverwrite {
                        return RefusedDowngrade;
                    }
                    self.version = Some(*v);
                    return self.commit(self.initial_choice.clone(), self.bump());
                }
                if matches!(op, Upgrade { .. }) {
                    self.version = Some(*v);
                }
                Applied
            }
            SaveChoice { generation, .. } if *generation <= self.generation => {
                RefusedStaleGeneration
            }
            SaveChoice { choice, generation } => self.commit(choice.clone(), *generation),
            InterruptWrite { pending_choice } if mode == LostUpdateOnInterrupt => {
                let lost = if self.committed_choice.as_deref() != Some(&self.initial_choice) {
                    self.initial_choice.clone()
                } else {
                    format!("partial:{pending_choice}")
                };
                self.commit(lost, self.generation)
            }
            InterruptWrite { .. } => RolledBackInterrupt,
            DelayedRead {
                read_at_ms,
                stale_choice,
            } => {
                if *read_at_ms >= self.last_write_ms {
                    return NoOp;
                }
                if mode != StaleReadUndoRollback {
                    return IgnoredStaleRead;
                }
                self.committed_choice = Some(stale_choice.clone());
                self.generation = self.bump();
                Applied
            }
            ConcurrentWrite { choice_a, choice_b } => {
                let c = [choice_b, choice_a][(mode == LostUpdateOnInterrupt) as usize];
                self.commit(c.clone(), self.bump())
            }
            OfflineEdit { choice } => {
                self.offline_pending = Some(choice.clone());
                QueuedOffline
            }
            Reconnect => match self.offline_pending.take() {
                Some(p) => self.commit(p, self.bump()),
                None => NoOp,
            },
            AccumulateHistory { entries } => {
                self.history_entries = self.history_entries.saturating_add(*entries).min(256);
                Applied
            }
            SeedProfile { .. } | AdvanceClock { .. } => unreachable!(),
        }
    }
}

fn run_trace(ops: &[SimOperation], mode: StorageFaultMode) -> Vec<StepTrace> {
    let mut s = SimState::default();
    ops.iter()
        .take(256)
        .enumerate()
        .map(|(step_index, op)| {
            let outcome = s.step(op, mode);
            StepTrace {
                step_index,
                operation: op.clone(),
                outcome,
                clock_ms: s.clock.now_ms(),
                durable_choice: s.committed_choice.clone(),
                durable_version: s.version,
                history_entries: s.history_entries,
            }
        })
        .collect()
}

/// Runs candidate and clean control traces from identical initial state.
pub fn simulate_and_compare(scenario: &SimScenario, mode: StorageFaultMode) -> SimulationReport {
    let control_trace = run_trace(&scenario.operations, Clean);
    let candidate_trace = run_trace(&scenario.operations, mode);
    let mut first_divergent_write = None;
    for (c, a) in control_trace.iter().zip(&candidate_trace) {
        if c.durable_choice != a.durable_choice || c.durable_version != a.durable_version {
            let class = match c.operation {
                DelayedRead { .. } => StaleReadRollback,
                Upgrade { .. } | Reopen { .. } => UnsafeDowngrade,
                SaveChoice { .. } => GenerationMismatch,
                _ => LostUpdate,
            };
            first_divergent_write = Some(DivergencePoint {
                step_index: c.step_index,
                operation: c.operation.clone(),
                class,
                expected_durable: c.durable_choice.clone().unwrap_or_default(),
                actual_durable: a.durable_choice.clone().unwrap_or_default(),
            });
            break;
        }
    }
    SimulationReport {
        mode,
        control_trace,
        candidate_trace,
        first_divergent_write,
    }
}

/// Deterministically shrinks a failing sequence to a 1-minimal subsequence with the same class.
pub fn minimize_divergence(scenario: &SimScenario, mode: StorageFaultMode) -> Option<SimScenario> {
    let d0 = simulate_and_compare(scenario, mode).first_divergent_write?;
    let mut min = scenario.clone();
    min.operations.truncate(d0.step_index + 1);
    while let Some(i) = (0..min.operations.len()).find(|&i| {
        let mut p = min.clone();
        p.operations.remove(i);
        simulate_and_compare(&p, mode)
            .first_divergent_write
            .is_some_and(|d| d.class == d0.class)
    }) {
        min.operations.remove(i);
    }
    Some(min)
}
