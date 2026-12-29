use std::path::Path;
use std::time::Duration;

use orbyn_contracts::{
    FutureStateDivergenceClass, FutureStateDivergencePoint, FutureStateFaultMode,
    FutureStateOperation, FutureStateProfileVersion, FutureStateRehearsalRequest,
    FutureStateRehearsalResponse, FutureStateScenarioKind,
};
use orbyn_crew::futures::simulator::{
    DivergenceClass, DivergencePoint, ProfileVersion, SimOperation, SimScenario, StorageFaultMode,
    SyntheticHistoryGenerator, simulate_and_compare,
};
use tokio::sync::watch;

use super::simulator::{DisposableProfileRehearsalRequest, execute_disposable_rehearsal};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git::git_hardened_capped;

const DEFAULT_MAX_STEPS: u32 = 64;
const HARD_MAX_STEPS: u32 = 256;
const DEFAULT_BUDGET_MS: u64 = 10_000;
const HARD_MAX_BUDGET_MS: u64 = 60_000;
const SYNTHETIC_REV: &str = "synthetic-v1";
const JS_SAFE_SEED_MASK: u64 = (1u64 << 53) - 1;

/// Returns `true` when rehearsal evidence stamped at `evidence_rev` matches `current_rev`.
pub fn is_rehearsal_evidence_current(evidence_rev: &str, current_rev: &str) -> bool {
    let evidence = evidence_rev.trim();
    let current = current_rev.trim();
    !evidence.is_empty() && evidence == current
}

fn is_migration_relevant_path(raw: &str) -> bool {
    let p = raw.trim().replace('\\', "/").to_ascii_lowercase();
    if p.is_empty()
        || p.starts_with("docs/")
        || p.contains("/docs/")
        || p.ends_with(".md")
        || p.ends_with(".mdx")
        || p.ends_with(".txt")
        || p.starts_with("web/")
        || p.contains("/web/src/")
    {
        return false;
    }
    let segments: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    if segments
        .iter()
        .any(|s| *s == "orbyn-store" || *s == "migrations")
        || p.contains("rollback_rehearsal")
    {
        return true;
    }
    p.split(['/', '.', '_', '-']).any(|token| {
        matches!(
            token,
            "migration"
                | "migrations"
                | "schema"
                | "profile"
                | "profiles"
                | "persistence"
                | "persist"
                | "lifecycle"
                | "compatibility"
                | "recovery"
                | "recover"
        )
    })
}

/// Autonomous trigger adapter: detects migration, persistence, lifecycle, compatibility,
/// or recovery path changes and returns a bounded disposable rehearsal specification.
pub fn plan_migration_rehearsal_trigger(
    changed_paths: &[&str],
    source_revision: &str,
) -> Option<FutureStateRehearsalRequest> {
    let mut matched: Vec<String> = changed_paths
        .iter()
        .filter(|p| is_migration_relevant_path(p))
        .map(|p| p.trim().replace('\\', "/").to_ascii_lowercase())
        .collect();
    if matched.is_empty() {
        return None;
    }
    matched.sort_unstable();
    matched.dedup();
    let mut seed: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in source_revision.as_bytes() {
        seed ^= u64::from(*byte);
        seed = seed.wrapping_mul(0x0100_0000_01b3);
    }
    for path in &matched {
        seed ^= 0xff;
        seed = seed.wrapping_mul(0x0100_0000_01b3);
        for byte in path.as_bytes() {
            seed ^= u64::from(*byte);
            seed = seed.wrapping_mul(0x0100_0000_01b3);
        }
    }
    seed &= JS_SAFE_SEED_MASK;
    let trimmed_rev = source_revision.trim();
    Some(FutureStateRehearsalRequest {
        seed,
        scenario_kind: FutureStateScenarioKind::ProfileMigration,
        operations: Vec::new(),
        fault_mode: Some(FutureStateFaultMode::Clean),
        source_revision: (!trimmed_rev.is_empty()).then(|| trimmed_rev.to_owned()),
        target_revision: None,
        max_steps: Some(16),
        budget_ms: Some(DEFAULT_BUDGET_MS),
    })
}

fn to_sim_ver(v: FutureStateProfileVersion) -> ProfileVersion {
    ProfileVersion::new(v.version, v.min_compatible_version)
}

fn to_wire_ver(v: ProfileVersion) -> FutureStateProfileVersion {
    FutureStateProfileVersion {
        version: v.version,
        min_compatible_version: v.min_compatible_version,
    }
}

fn to_sim_op(op: &FutureStateOperation) -> SimOperation {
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

fn to_wire_op(op: &SimOperation) -> FutureStateOperation {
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

fn to_sim_fault_mode(mode: Option<FutureStateFaultMode>) -> StorageFaultMode {
    match mode.unwrap_or_default() {
        FutureStateFaultMode::Clean => StorageFaultMode::Clean,
        FutureStateFaultMode::LostUpdateOnInterrupt => StorageFaultMode::LostUpdateOnInterrupt,
        FutureStateFaultMode::StaleReadUndoRollback => StorageFaultMode::StaleReadUndoRollback,
        FutureStateFaultMode::UnsafeDowngradeOverwrite => {
            StorageFaultMode::UnsafeDowngradeOverwrite
        }
    }
}

fn to_wire_divergence(point: &DivergencePoint) -> FutureStateDivergencePoint {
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

fn build_scenario(req: &FutureStateRehearsalRequest) -> Result<SimScenario> {
    if req.max_steps == Some(0) {
        return Err(CoreError::Invalid("maxSteps must be at least 1.".into()));
    }
    if req.budget_ms == Some(0) {
        return Err(CoreError::Invalid("budgetMs must be at least 1.".into()));
    }
    if req.operations.len() > HARD_MAX_STEPS as usize {
        return Err(CoreError::Invalid(format!(
            "operations must not exceed {HARD_MAX_STEPS} steps."
        )));
    }
    if !req.operations.is_empty() && req.scenario_kind != FutureStateScenarioKind::CustomOperations
    {
        return Err(CoreError::Invalid(
            "Only CustomOperations accepts explicit operations.".into(),
        ));
    }
    let limit = req
        .max_steps
        .unwrap_or(DEFAULT_MAX_STEPS)
        .clamp(1, HARD_MAX_STEPS) as usize;
    match req.scenario_kind {
        FutureStateScenarioKind::CustomOperations => {
            if req.operations.is_empty() {
                return Err(CoreError::Invalid(
                    "CustomOperations requires at least one operation.".into(),
                ));
            }
            let ops: Vec<SimOperation> = req.operations.iter().take(limit).map(to_sim_op).collect();
            Ok(SimScenario {
                name: format!("custom-{}", req.seed),
                seed: req.seed,
                operations: ops,
            })
        }
        FutureStateScenarioKind::Synthetic => {
            Ok(SyntheticHistoryGenerator::new(req.seed, limit).generate())
        }
        FutureStateScenarioKind::ProfileMigration => {
            use SimOperation::*;
            let mut operations = vec![
                SeedProfile {
                    version: ProfileVersion::v1(),
                    choice: format!("seed-{}", req.seed % 1000),
                },
                Upgrade {
                    to_version: ProfileVersion::v2(),
                },
                SaveChoice {
                    choice: "migrated".into(),
                    generation: 2,
                },
                InterruptWrite {
                    pending_choice: "interrupted".into(),
                },
                Reopen {
                    as_version: ProfileVersion::v1(),
                },
                Reopen {
                    as_version: ProfileVersion::v2(),
                },
            ];
            operations.truncate(limit);
            Ok(SimScenario {
                name: format!("profile-migration-{}", req.seed),
                seed: req.seed,
                operations,
            })
        }
    }
}

async fn resolve_project_revision(
    is_git: bool,
    project_path: &str,
    req: &FutureStateRehearsalRequest,
) -> Result<(String, bool)> {
    if !is_git {
        let supplied = req
            .target_revision
            .as_deref()
            .or(req.source_revision.as_deref());
        return match supplied {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Ok((SYNTHETIC_REV.to_owned(), false))
                } else {
                    Ok((trimmed.to_owned(), true))
                }
            }
            None => Ok((SYNTHETIC_REV.to_owned(), true)),
        };
    }
    let head = git_hardened_capped(
        Path::new(project_path),
        &["rev-parse", "--verify", "HEAD^{commit}"],
        128,
    )
    .await?;
    let current = String::from_utf8_lossy(&head).trim().to_owned();
    let expected = req
        .target_revision
        .as_deref()
        .or(req.source_revision.as_deref());
    let valid = expected.is_none_or(|exp| is_rehearsal_evidence_current(exp, &current));
    Ok((current, valid))
}

fn cancelled_response(revision: String) -> FutureStateRehearsalResponse {
    FutureStateRehearsalResponse {
        revision,
        valid_for_revision: false,
        first_divergent_write: None,
        downgrade_refused_before_write: false,
        minimized_steps: Vec::new(),
        clean_control_passed: false,
        cancelled: true,
    }
}

impl Core {
    /// Runs a bounded disposable SQLite future-state rehearsal gated by Crew Preview and a
    /// trusted project (`CoreError::FolderUntrusted`), never touching live user profiles.
    pub async fn crew_futures_run_rehearsal(
        &self,
        project_id: &str,
        req: FutureStateRehearsalRequest,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<FutureStateRehearsalResponse> {
        self.crew_preview_only()?;
        let project = self.store.project(project_id)?;
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let scenario = build_scenario(&req)?;
        let fault_mode = to_sim_fault_mode(req.fault_mode);
        let budget_ms = req
            .budget_ms
            .unwrap_or(DEFAULT_BUDGET_MS)
            .clamp(1, HARD_MAX_BUDGET_MS);

        if *cancel.borrow_and_update() || cancel.has_changed().is_err() {
            let fallback_rev = req
                .target_revision
                .as_deref()
                .or(req.source_revision.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(SYNTHETIC_REV)
                .to_owned();
            return Ok(cancelled_response(fallback_rev));
        }

        let (revision, rev_valid) =
            resolve_project_revision(project.is_git, &project.path, &req).await?;
        let clean_scenario = scenario.clone();
        let disposable_req = DisposableProfileRehearsalRequest {
            source_revision: revision.clone(),
            scenario,
            fault_mode,
        };
        let timed = tokio::time::timeout(Duration::from_millis(budget_ms), async move {
            let clean_control_ok = tokio::task::spawn_blocking(move || {
                simulate_and_compare(&clean_scenario, StorageFaultMode::Clean)
                    .first_divergent_write
                    .is_none()
            })
            .await
            .map_err(|_| CoreError::Internal("clean control simulation failed".into()))?;
            let report = execute_disposable_rehearsal(disposable_req, cancel).await?;
            Ok::<_, CoreError>((clean_control_ok, report))
        })
        .await;

        match timed {
            Err(_) => Ok(cancelled_response(revision)),
            Ok(result) => {
                let (clean_control_ok, report) = result?;
                if report.cancelled {
                    return Ok(cancelled_response(revision));
                }
                let first_divergent_write = report
                    .simulation
                    .first_divergent_write
                    .as_ref()
                    .map(to_wire_divergence);
                let minimized_steps = report
                    .minimized_scenario
                    .as_ref()
                    .map(|s| s.operations.iter().map(to_wire_op).collect())
                    .unwrap_or_default();
                Ok(FutureStateRehearsalResponse {
                    revision,
                    valid_for_revision: rev_valid,
                    first_divergent_write,
                    downgrade_refused_before_write: report.downgrade_refused_fail_closed,
                    minimized_steps,
                    clean_control_passed: clean_control_ok,
                    cancelled: false,
                })
            }
        }
    }
}
