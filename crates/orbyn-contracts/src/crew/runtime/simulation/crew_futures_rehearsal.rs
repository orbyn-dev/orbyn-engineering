//! Wire DTOs for bounded disposable future-state SQLite rehearsal runs.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

wire! {
#[derive(Copy, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum FutureStateScenarioKind {
    #[default]
    ProfileMigration,
    Synthetic,
    CustomOperations,
    RealSchemaUpgradeCrash,
    LongLivedAgedState,
    OfflineReconnect,
}
}

wire! {
#[derive(Copy, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum FutureStateBinaryCompatibility {
    #[default]
    StoreFixturesOnlyUnverified,
    VerifiedWithBinaries,
}
}

wire! {
#[derive(Copy, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum FutureStateFaultMode {
    #[default]
    Clean,
    LostUpdateOnInterrupt,
    StaleReadUndoRollback,
    UnsafeDowngradeOverwrite,
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FutureStateProfileVersion {
    pub version: u32,
    pub min_compatible_version: u32,
}
}

wire! {
#[derive(Eq)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum FutureStateOperation {
    SeedProfile {
        version: FutureStateProfileVersion,
        choice: String,
    },
    #[serde(rename_all = "camelCase")]
    Upgrade {
        to_version: FutureStateProfileVersion,
    },
    SaveChoice {
        choice: String,
        #[ts(type = "number")]
        generation: u64,
    },
    #[serde(rename_all = "camelCase")]
    InterruptWrite {
        pending_choice: String,
    },
    #[serde(rename_all = "camelCase")]
    DelayedRead {
        #[ts(type = "number")]
        read_at_ms: u64,
        stale_choice: String,
    },
    #[serde(rename_all = "camelCase")]
    ConcurrentWrite {
        choice_a: String,
        choice_b: String,
    },
    OfflineEdit {
        choice: String,
    },
    Reconnect,
    AccumulateHistory {
        entries: u32,
    },
    #[serde(rename_all = "camelCase")]
    AdvanceClock {
        #[ts(type = "number")]
        delta_ms: u64,
    },
    #[serde(rename_all = "camelCase")]
    Reopen {
        as_version: FutureStateProfileVersion,
    },
}
}

wire! {
#[derive(Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FutureStateDivergenceClass {
    LostUpdate,
    StaleReadRollback,
    UnsafeDowngrade,
    GenerationMismatch,
}
}

wire! {
#[derive(Eq)]
#[serde(rename_all = "camelCase")]
pub struct FutureStateDivergencePoint {
    pub step_index: u32,
    pub operation: FutureStateOperation,
    pub class: FutureStateDivergenceClass,
    pub expected_durable: String,
    pub actual_durable: String,
}
}

wire! {
#[derive(Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FutureStateRehearsalRequest {
    #[serde(default)]
    #[ts(optional, type = "number")]
    pub seed: u64,
    #[serde(default)]
    #[ts(optional, as = "Option<FutureStateScenarioKind>")]
    pub scenario_kind: FutureStateScenarioKind,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<FutureStateOperation>>")]
    pub operations: Vec<FutureStateOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub fault_mode: Option<FutureStateFaultMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub max_steps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub budget_ms: Option<u64>,
}
}

wire! {
#[derive(Eq)]
#[serde(rename_all = "camelCase")]
pub struct FutureStateRehearsalResponse {
    pub revision: String,
    pub valid_for_revision: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub first_divergent_write: Option<FutureStateDivergencePoint>,
    pub downgrade_refused_before_write: bool,
    pub minimized_steps: Vec<FutureStateOperation>,
    pub clean_control_passed: bool,
    pub cancelled: bool,
    #[serde(default)]
    pub schema_from_version: u32,
    #[serde(default)]
    pub schema_to_version: u32,
    #[serde(default)]
    pub binary_compatibility_status: FutureStateBinaryCompatibility,
    #[serde(default)]
    pub crash_recovery_verified: bool,
    #[serde(default)]
    pub aged_record_count: u32,
    #[serde(default)]
    pub offline_divergence_detected: bool,
}
}
