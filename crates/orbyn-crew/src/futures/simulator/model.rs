use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VirtualClock {
    now_ms: u64,
    pub(super) tick: u64,
}

impl VirtualClock {
    pub const fn now_ms(&self) -> u64 {
        self.now_ms
    }
    pub const fn tick(&self) -> u64 {
        self.tick
    }
    pub fn advance_ms(&mut self, delta_ms: u64) -> u64 {
        self.now_ms = self.now_ms.saturating_add(delta_ms);
        self.tick = self.tick.saturating_add(1);
        self.now_ms
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileVersion {
    pub version: u32,
    pub min_compatible_version: u32,
}

impl ProfileVersion {
    pub const fn new(version: u32, min_compatible_version: u32) -> Self {
        Self {
            version,
            min_compatible_version,
        }
    }
    pub const fn v1() -> Self {
        Self::new(1, 1)
    }
    pub const fn v2() -> Self {
        Self::new(2, 2)
    }
    pub const fn supports_reader(&self, reader: Self) -> bool {
        reader.version >= self.min_compatible_version
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
#[serde(rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum SimOperation {
    SeedProfile {
        version: ProfileVersion,
        choice: String,
    },
    Upgrade {
        to_version: ProfileVersion,
    },
    SaveChoice {
        choice: String,
        generation: u64,
    },
    InterruptWrite {
        pending_choice: String,
    },
    DelayedRead {
        read_at_ms: u64,
        stale_choice: String,
    },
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
    AdvanceClock {
        delta_ms: u64,
    },
    Reopen {
        as_version: ProfileVersion,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SimScenario {
    pub name: String,
    pub seed: u64,
    pub operations: Vec<SimOperation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum StorageFaultMode {
    Clean,
    LostUpdateOnInterrupt,
    StaleReadUndoRollback,
    UnsafeDowngradeOverwrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StepOutcome {
    Applied,
    RolledBackInterrupt,
    IgnoredStaleRead,
    RefusedDowngrade,
    RefusedStaleGeneration,
    QueuedOffline,
    NoOp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepTrace {
    pub step_index: usize,
    pub operation: SimOperation,
    pub clock_ms: u64,
    pub outcome: StepOutcome,
    pub durable_choice: Option<String>,
    pub durable_version: Option<ProfileVersion>,
    pub history_entries: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DivergenceClass {
    LostUpdate,
    StaleReadRollback,
    UnsafeDowngrade,
    GenerationMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DivergencePoint {
    pub step_index: usize,
    pub operation: SimOperation,
    pub class: DivergenceClass,
    pub expected_durable: String,
    pub actual_durable: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulationReport {
    pub mode: StorageFaultMode,
    pub control_trace: Vec<StepTrace>,
    pub candidate_trace: Vec<StepTrace>,
    pub first_divergent_write: Option<DivergencePoint>,
}
