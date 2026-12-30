use orbyn_contracts::{
    FutureStateDivergenceClass, FutureStateDivergencePoint, FutureStateFaultMode,
    FutureStateOperation, FutureStateProfileVersion,
};
use orbyn_crew::futures::simulator::{
    DivergenceClass, DivergencePoint, ProfileVersion, SimOperation, StorageFaultMode,
};

fn to_sim_ver(v: FutureStateProfileVersion) -> ProfileVersion {
    ProfileVersion::new(v.version, v.min_compatible_version)
}

fn to_wire_ver(v: ProfileVersion) -> FutureStateProfileVersion {
    FutureStateProfileVersion {
        version: v.version,
        min_compatible_version: v.min_compatible_version,
    }
}

pub(super) fn to_sim_op(op: &FutureStateOperation) -> SimOperation {
    match op {
        FutureStateOperation::SeedProfile { version, choice } => SimOperation::SeedProfile {
            version: to_sim_ver(*version),
            choice: choice.clone(),
        },
        FutureStateOperation::Upgrade { to_version } => SimOperation::Upgrade {
            to_version: to_sim_ver(*to_version),
        },
        FutureStateOperation::SaveChoice { choice, generation } => SimOperation::SaveChoice {
            choice: choice.clone(),
            generation: *generation,
        },
        FutureStateOperation::InterruptWrite { pending_choice } => SimOperation::InterruptWrite {
            pending_choice: pending_choice.clone(),
        },
        FutureStateOperation::DelayedRead {
            read_at_ms,
            stale_choice,
        } => SimOperation::DelayedRead {
            read_at_ms: *read_at_ms,
            stale_choice: stale_choice.clone(),
        },
        FutureStateOperation::ConcurrentWrite { choice_a, choice_b } => {
            SimOperation::ConcurrentWrite {
                choice_a: choice_a.clone(),
                choice_b: choice_b.clone(),
            }
        }
        FutureStateOperation::OfflineEdit { choice } => SimOperation::OfflineEdit {
            choice: choice.clone(),
        },
        FutureStateOperation::Reconnect => SimOperation::Reconnect,
        FutureStateOperation::AccumulateHistory { entries } => {
            SimOperation::AccumulateHistory { entries: *entries }
        }
        FutureStateOperation::AdvanceClock { delta_ms } => SimOperation::AdvanceClock {
            delta_ms: *delta_ms,
        },
        FutureStateOperation::Reopen { as_version } => SimOperation::Reopen {
            as_version: to_sim_ver(*as_version),
        },
    }
}

pub(super) fn to_wire_op(op: &SimOperation) -> FutureStateOperation {
    match op {
        SimOperation::SeedProfile { version, choice } => FutureStateOperation::SeedProfile {
            version: to_wire_ver(*version),
            choice: choice.clone(),
        },
        SimOperation::Upgrade { to_version } => FutureStateOperation::Upgrade {
            to_version: to_wire_ver(*to_version),
        },
        SimOperation::SaveChoice { choice, generation } => FutureStateOperation::SaveChoice {
            choice: choice.clone(),
            generation: *generation,
        },
        SimOperation::InterruptWrite { pending_choice } => FutureStateOperation::InterruptWrite {
            pending_choice: pending_choice.clone(),
        },
        SimOperation::DelayedRead {
            read_at_ms,
            stale_choice,
        } => FutureStateOperation::DelayedRead {
            read_at_ms: *read_at_ms,
            stale_choice: stale_choice.clone(),
        },
        SimOperation::ConcurrentWrite { choice_a, choice_b } => {
            FutureStateOperation::ConcurrentWrite {
                choice_a: choice_a.clone(),
                choice_b: choice_b.clone(),
            }
        }
        SimOperation::OfflineEdit { choice } => FutureStateOperation::OfflineEdit {
            choice: choice.clone(),
        },
        SimOperation::Reconnect => FutureStateOperation::Reconnect,
        SimOperation::AccumulateHistory { entries } => {
            FutureStateOperation::AccumulateHistory { entries: *entries }
        }
        SimOperation::AdvanceClock { delta_ms } => FutureStateOperation::AdvanceClock {
            delta_ms: *delta_ms,
        },
        SimOperation::Reopen { as_version } => FutureStateOperation::Reopen {
            as_version: to_wire_ver(*as_version),
        },
    }
}

pub(super) fn to_sim_fault_mode(mode: Option<FutureStateFaultMode>) -> StorageFaultMode {
    match mode.unwrap_or_default() {
        FutureStateFaultMode::Clean => StorageFaultMode::Clean,
        FutureStateFaultMode::LostUpdateOnInterrupt => StorageFaultMode::LostUpdateOnInterrupt,
        FutureStateFaultMode::StaleReadUndoRollback => StorageFaultMode::StaleReadUndoRollback,
        FutureStateFaultMode::UnsafeDowngradeOverwrite => {
            StorageFaultMode::UnsafeDowngradeOverwrite
        }
    }
}

pub(super) fn to_wire_divergence(point: &DivergencePoint) -> FutureStateDivergencePoint {
    let class = match point.class {
        DivergenceClass::LostUpdate => FutureStateDivergenceClass::LostUpdate,
        DivergenceClass::StaleReadRollback => FutureStateDivergenceClass::StaleReadRollback,
        DivergenceClass::UnsafeDowngrade => FutureStateDivergenceClass::UnsafeDowngrade,
        DivergenceClass::GenerationMismatch => FutureStateDivergenceClass::GenerationMismatch,
    };
    FutureStateDivergencePoint {
        step_index: u32::try_from(point.step_index).unwrap_or(u32::MAX),
        operation: to_wire_op(&point.operation),
        class,
        expected_durable: point.expected_durable.clone(),
        actual_durable: point.actual_durable.clone(),
    }
}
