use std::path::Path;
use std::time::Duration;

use orbyn_contracts::{
    FutureStateBinaryCompatibility, FutureStateFaultMode, FutureStateRehearsalRequest,
    FutureStateRehearsalResponse, FutureStateScenarioKind,
};
use orbyn_crew::futures::simulator::{
    ProfileVersion, SimOperation, SimScenario, StorageFaultMode, SyntheticHistoryGenerator,
    minimize_divergence, simulate_and_compare,
};
use tokio::sync::watch;

use super::real_rehearsal::{
    RealRehearsalEvidence, execute_long_lived_aged_state, execute_offline_reconnect,
    execute_real_schema_upgrade_crash,
};
use super::rehearsal_wire::{to_sim_fault_mode, to_sim_op, to_wire_divergence, to_wire_op};
use super::simulator::{DisposableProfileRehearsalRequest, execute_disposable_rehearsal};
use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::git::git_hardened_capped;
use crate::store::latest_schema_version;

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

fn capped_scenario(
    name: String,
    seed: u64,
    mut operations: Vec<SimOperation>,
    limit: usize,
) -> SimScenario {
    operations.truncate(limit);
    SimScenario {
        name,
        seed,
        operations,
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
    use SimOperation::*;
    match req.scenario_kind {
        FutureStateScenarioKind::CustomOperations => {
            if req.operations.is_empty() {
                return Err(CoreError::Invalid(
                    "CustomOperations requires at least one operation.".into(),
                ));
            }
            let ops = req.operations.iter().take(limit).map(to_sim_op).collect();
            Ok(capped_scenario(
                format!("custom-{}", req.seed),
                req.seed,
                ops,
                limit,
            ))
        }
        FutureStateScenarioKind::Synthetic => {
            Ok(SyntheticHistoryGenerator::new(req.seed, limit).generate())
        }
        FutureStateScenarioKind::ProfileMigration
        | FutureStateScenarioKind::RealSchemaUpgradeCrash => Ok(capped_scenario(
            format!("profile-migration-{}", req.seed),
            req.seed,
            vec![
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
            ],
            limit,
        )),
        FutureStateScenarioKind::LongLivedAgedState => Ok(capped_scenario(
            format!("long-lived-aged-{}", req.seed),
            req.seed,
            vec![
                SeedProfile {
                    version: ProfileVersion::v1(),
                    choice: format!("aged-seed-{}", req.seed % 1000),
                },
                AdvanceClock {
                    delta_ms: 30 * 24 * 60 * 60 * 1_000,
                },
                AccumulateHistory { entries: 128 },
                AdvanceClock {
                    delta_ms: 60 * 24 * 60 * 60 * 1_000,
                },
                AccumulateHistory { entries: 128 },
                Upgrade {
                    to_version: ProfileVersion::v2(),
                },
                SaveChoice {
                    choice: "aged-migrated".into(),
                    generation: 2,
                },
                Reopen {
                    as_version: ProfileVersion::v1(),
                },
            ],
            limit,
        )),
        FutureStateScenarioKind::OfflineReconnect => Ok(capped_scenario(
            format!("offline-reconnect-{}", req.seed),
            req.seed,
            vec![
                SeedProfile {
                    version: ProfileVersion::v2(),
                    choice: format!("online-{}", req.seed % 1000),
                },
                SaveChoice {
                    choice: "online-baseline".into(),
                    generation: 2,
                },
                OfflineEdit {
                    choice: "offline-local-edit".into(),
                },
                AdvanceClock {
                    delta_ms: 86_400_000,
                },
                ConcurrentWrite {
                    choice_a: "remote-stale-conflict".into(),
                    choice_b: "remote-newer-conflict".into(),
                },
                Reconnect,
                Reopen {
                    as_version: ProfileVersion::v1(),
                },
            ],
            limit,
        )),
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
        schema_from_version: 0,
        schema_to_version: 0,
        binary_compatibility_status: FutureStateBinaryCompatibility::StoreFixturesOnlyUnverified,
        crash_recovery_verified: false,
        aged_record_count: 0,
        offline_divergence_detected: false,
    }
}

fn effective_fault_mode(
    kind: FutureStateScenarioKind,
    requested: Option<FutureStateFaultMode>,
) -> StorageFaultMode {
    match (kind, requested) {
        (FutureStateScenarioKind::OfflineReconnect, None) => {
            StorageFaultMode::LostUpdateOnInterrupt
        }
        (_, mode) => to_sim_fault_mode(mode),
    }
}

async fn run_real_scenario_with_sim(
    kind: FutureStateScenarioKind,
    seed: u64,
    scenario: SimScenario,
    fault_mode: StorageFaultMode,
    mut cancel: watch::Receiver<bool>,
) -> Result<(
    Option<orbyn_crew::futures::simulator::DivergencePoint>,
    Option<SimScenario>,
    Option<RealRehearsalEvidence>,
)> {
    let sim_s = scenario.clone();
    let (div, min) = tokio::task::spawn_blocking(move || {
        (
            simulate_and_compare(&sim_s, fault_mode).first_divergent_write,
            minimize_divergence(&sim_s, fault_mode),
        )
    })
    .await
    .map_err(|_| CoreError::Internal("simulation failed".into()))?;
    let ev = match kind {
        FutureStateScenarioKind::RealSchemaUpgradeCrash => tokio::task::spawn_blocking(move || {
            execute_real_schema_upgrade_crash(seed, &mut cancel)
        })
        .await
        .map_err(|_| CoreError::Internal("real schema upgrade crash failed".into()))??,
        FutureStateScenarioKind::LongLivedAgedState => {
            tokio::task::spawn_blocking(move || execute_long_lived_aged_state(seed, &mut cancel))
                .await
                .map_err(|_| {
                    CoreError::Internal("long-lived aged state rehearsal failed".into())
                })??
        }
        FutureStateScenarioKind::OfflineReconnect => {
            tokio::task::spawn_blocking(move || execute_offline_reconnect(seed, &mut cancel))
                .await
                .map_err(|_| CoreError::Internal("offline reconnect rehearsal failed".into()))??
        }
        FutureStateScenarioKind::ProfileMigration
        | FutureStateScenarioKind::Synthetic
        | FutureStateScenarioKind::CustomOperations => return Ok((div, min, None)),
    };
    Ok((div, min, Some(ev)))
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
        let fault_mode = effective_fault_mode(req.scenario_kind, req.fault_mode);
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
        let source_revision = revision.clone();
        let clean_scenario = scenario.clone();
        let kind = req.scenario_kind;
        let seed = req.seed;
        let is_real_kind = matches!(
            kind,
            FutureStateScenarioKind::RealSchemaUpgradeCrash
                | FutureStateScenarioKind::LongLivedAgedState
                | FutureStateScenarioKind::OfflineReconnect
        );
        let timed = tokio::time::timeout(Duration::from_millis(budget_ms), async move {
            let clean_control_ok = tokio::task::spawn_blocking(move || {
                simulate_and_compare(&clean_scenario, StorageFaultMode::Clean)
                    .first_divergent_write
                    .is_none()
            })
            .await
            .map_err(|_| CoreError::Internal("clean control simulation failed".into()))?;
            if is_real_kind {
                let (div, min, real_ev) =
                    run_real_scenario_with_sim(kind, seed, scenario, fault_mode, cancel).await?;
                let real_cancelled = real_ev.as_ref().is_some_and(|ev| ev.cancelled);
                return Ok::<_, CoreError>((
                    clean_control_ok,
                    div,
                    min,
                    false,
                    real_ev,
                    real_cancelled,
                ));
            }
            let disposable_req = DisposableProfileRehearsalRequest {
                source_revision,
                scenario,
                fault_mode,
            };
            let report = execute_disposable_rehearsal(disposable_req, cancel).await?;
            Ok::<_, CoreError>((
                clean_control_ok,
                report.simulation.first_divergent_write,
                report.minimized_scenario,
                report.downgrade_refused_fail_closed,
                None,
                report.cancelled,
            ))
        })
        .await;

        match timed {
            Err(_) => Ok(cancelled_response(revision)),
            Ok(result) => {
                let (clean_control_ok, div, min, sim_refused, real_evidence, cancelled) = result?;
                if cancelled {
                    return Ok(cancelled_response(revision));
                }
                let first_divergent_write = div.as_ref().map(to_wire_divergence);
                let minimized_steps = min
                    .as_ref()
                    .map(|s| s.operations.iter().map(to_wire_op).collect())
                    .unwrap_or_default();
                let latest = u32::try_from(latest_schema_version()).unwrap_or(0);
                let (
                    schema_from_version,
                    schema_to_version,
                    binary_compatibility_status,
                    crash_recovery_verified,
                    aged_record_count,
                    offline_divergence_detected,
                    downgrade_refused_before_write,
                ) = match real_evidence {
                    Some(ev) => (
                        ev.schema_from_version,
                        ev.schema_to_version,
                        ev.binary_compatibility_status,
                        ev.crash_recovery_verified,
                        ev.aged_record_count,
                        ev.offline_divergence_detected && first_divergent_write.is_some(),
                        ev.downgrade_refused_before_write,
                    ),
                    None => (
                        latest,
                        latest,
                        FutureStateBinaryCompatibility::StoreFixturesOnlyUnverified,
                        false,
                        0,
                        false,
                        sim_refused,
                    ),
                };
                Ok(FutureStateRehearsalResponse {
                    revision,
                    valid_for_revision: rev_valid,
                    first_divergent_write,
                    downgrade_refused_before_write,
                    minimized_steps,
                    clean_control_passed: clean_control_ok,
                    cancelled: false,
                    schema_from_version,
                    schema_to_version,
                    binary_compatibility_status,
                    crash_recovery_verified,
                    aged_record_count,
                    offline_divergence_detected,
                })
            }
        }
    }
}
