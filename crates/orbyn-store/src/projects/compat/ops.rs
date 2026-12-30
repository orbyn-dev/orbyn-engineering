//! Mutating and lifecycle store operations for compatibility matrices (#6090).

use orbyn_contracts::{CompatPairKind, CompatPairOutcome, CompatPairResult};
use rusqlite::params;

use super::{ALL_PAIRS, CompatMatrixUpdate, StoredCompatMatrix, load_matrix_in_tx, pair_shas};
use crate::Store;
use crate::db::wire_name;
use crate::error::Result;

fn invalidation_reasons(
    old: &StoredCompatMatrix,
    update: &CompatMatrixUpdate,
    pair: CompatPairKind,
) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    let svc_cur_changed = old.service_current_sha != update.service_current_sha;
    let svc_cand_changed = old.service_candidate_sha != update.service_candidate_sha;
    let cli_cur_changed = old.client_current_sha != update.client_current_sha;
    let cli_cand_changed = old.client_candidate_sha != update.client_candidate_sha;
    match pair {
        CompatPairKind::CurrentCurrent => {
            if svc_cur_changed {
                reasons.push("service_current revision changed");
            }
            if cli_cur_changed {
                reasons.push("client_current revision changed");
            }
        }
        CompatPairKind::CurrentCandidate => {
            if svc_cur_changed {
                reasons.push("service_current revision changed");
            }
            if cli_cand_changed {
                reasons.push("client_candidate revision changed");
            }
        }
        CompatPairKind::CandidateCurrent => {
            if svc_cand_changed {
                reasons.push("service_candidate revision changed");
            }
            if cli_cur_changed {
                reasons.push("client_current revision changed");
            }
        }
        CompatPairKind::CandidateCandidate => {
            if svc_cand_changed {
                reasons.push("service_candidate revision changed");
            }
            if cli_cand_changed {
                reasons.push("client_candidate revision changed");
            }
        }
    }
    if old.check_fingerprint != update.check_fingerprint {
        reasons.push("check specification changed");
    }
    if old.environment_fingerprint != update.environment_fingerprint {
        reasons.push("environment changed");
    }
    reasons
}

impl Store {
    /// Updates refs/check, increments `generation`, and selectively marks only affected pairs stale.
    pub fn compat_update(
        &self,
        project_id: &str,
        matrix_id: &str,
        update: &CompatMatrixUpdate,
    ) -> Result<Option<StoredCompatMatrix>> {
        let check_json = serde_json::to_string(&update.check)?;
        self.commit(|tx, _| {
            let Some(old) = load_matrix_in_tx(tx, matrix_id)? else {
                return Ok(None);
            };
            if old.project_id != project_id || old.generation != update.expected_generation {
                return Ok(None);
            }
            let next_generation = old.generation.saturating_add(1);
            let gen_i64 = i64::try_from(next_generation).unwrap_or(i64::MAX);
            tx.execute(
                "UPDATE repo_compat_matrices SET
                    service_current_ref = ?2,
                    service_current_sha = ?3,
                    service_candidate_ref = ?4,
                    service_candidate_sha = ?5,
                    client_current_ref = ?6,
                    client_current_sha = ?7,
                    client_candidate_ref = ?8,
                    client_candidate_sha = ?9,
                    check_json = ?10,
                    check_fingerprint = ?11,
                    environment_fingerprint = ?12,
                    generation = ?13,
                    updated_at = ?14
                 WHERE id = ?1",
                params![
                    matrix_id,
                    update.service_current_ref,
                    update.service_current_sha,
                    update.service_candidate_ref,
                    update.service_candidate_sha,
                    update.client_current_ref,
                    update.client_current_sha,
                    update.client_candidate_ref,
                    update.client_candidate_sha,
                    check_json,
                    update.check_fingerprint,
                    update.environment_fingerprint,
                    gen_i64,
                    update.updated_at,
                ],
            )?;
            // A replaced generation can never finish its remaining active cells.
            tx.execute(
                "UPDATE repo_compat_pairs SET outcome = ?2, evidence = ?3, finished_at = ?4
                 WHERE matrix_id = ?1 AND outcome IN (?5, ?6)
                 AND EXISTS (SELECT 1 FROM repo_compat_pairs WHERE matrix_id = ?1 AND outcome = ?5)",
                params![matrix_id, wire_name(CompatPairOutcome::Cancelled)?, "Inputs updated.",
                    update.updated_at, wire_name(CompatPairOutcome::Running)?, wire_name(CompatPairOutcome::Pending)?],
            )?;
            let updated_shas = StoredCompatMatrix {
                service_current_sha: update.service_current_sha.clone(),
                service_candidate_sha: update.service_candidate_sha.clone(),
                client_current_sha: update.client_current_sha.clone(),
                client_candidate_sha: update.client_candidate_sha.clone(),
                ..old.clone()
            };
            let unknown_name = wire_name(CompatPairOutcome::Unknown)?;
            for pair in ALL_PAIRS {
                let reasons = invalidation_reasons(&old, update, pair);
                if reasons.is_empty() {
                    continue;
                }
                let (svc_sha, cli_sha) = pair_shas(&updated_shas, pair);
                tx.execute(
                    "UPDATE repo_compat_pairs SET
                        service_sha = ?3,
                        client_sha = ?4,
                        check_fingerprint = ?5,
                        environment_fingerprint = ?6,
                        outcome = ?7,
                        exit_code = NULL,
                        duration_ms = NULL,
                        evidence = NULL,
                        stale = 1,
                        stale_reason = ?8,
                        finished_at = NULL
                     WHERE matrix_id = ?1 AND pair = ?2",
                    params![
                        matrix_id,
                        wire_name(pair)?,
                        svc_sha,
                        cli_sha,
                        update.check_fingerprint,
                        update.environment_fingerprint,
                        unknown_name,
                        reasons.join("; "),
                    ],
                )?;
            }
            load_matrix_in_tx(tx, matrix_id)
        })
    }

    /// Marks the target pairs for a run (`running` for first, `pending` for remaining) and returns them.
    pub fn compat_prepare_run(
        &self,
        project_id: &str,
        matrix_id: &str,
        expected_generation: u64,
        updated_at: &str,
    ) -> Result<Option<(StoredCompatMatrix, Vec<CompatPairKind>)>> {
        self.commit(|tx, _| {
            let Some(matrix) = load_matrix_in_tx(tx, matrix_id)? else {
                return Ok(None);
            };
            if matrix.project_id != project_id || matrix.generation != expected_generation {
                return Ok(None);
            }
            let mut to_run: Vec<CompatPairKind> = matrix
                .pairs
                .iter()
                .filter(|p| p.outcome != CompatPairOutcome::Pass || p.stale)
                .map(|p| p.pair)
                .collect();
            if to_run.is_empty() {
                to_run = ALL_PAIRS.to_vec();
            }
            let running_name = wire_name(CompatPairOutcome::Running)?;
            let pending_name = wire_name(CompatPairOutcome::Pending)?;
            for (idx, pair) in to_run.iter().enumerate() {
                let (svc_sha, cli_sha) = pair_shas(&matrix, *pair);
                let outcome = if idx == 0 {
                    &running_name
                } else {
                    &pending_name
                };
                tx.execute(
                    "UPDATE repo_compat_pairs SET
                        service_sha = ?3,
                        client_sha = ?4,
                        check_fingerprint = ?5,
                        environment_fingerprint = ?6,
                        outcome = ?7,
                        exit_code = NULL,
                        duration_ms = NULL,
                        evidence = NULL,
                        stale = 0,
                        stale_reason = NULL,
                        finished_at = NULL
                     WHERE matrix_id = ?1 AND pair = ?2",
                    params![
                        matrix_id,
                        wire_name(*pair)?,
                        svc_sha,
                        cli_sha,
                        matrix.check_fingerprint,
                        matrix.environment_fingerprint,
                        outcome,
                    ],
                )?;
            }
            tx.execute(
                "UPDATE repo_compat_matrices SET updated_at = ?2 WHERE id = ?1",
                params![matrix_id, updated_at],
            )?;
            let prepared = load_matrix_in_tx(tx, matrix_id)?.expect("matrix just loaded");
            Ok(Some((prepared, to_run)))
        })
    }

    /// Marks one pair as `running` iff the matrix's generation and pinned inputs still match.
    #[allow(clippy::too_many_arguments)]
    pub fn compat_mark_pair_running(
        &self,
        matrix_id: &str,
        pair: CompatPairKind,
        expected_generation: u64,
        service_sha: &str,
        client_sha: &str,
        check_fingerprint: &str,
        environment_fingerprint: &str,
        updated_at: &str,
    ) -> Result<bool> {
        self.commit(|tx, _| {
            let Some(matrix) = load_matrix_in_tx(tx, matrix_id)? else {
                return Ok(false);
            };
            let (cur_svc, cur_cli) = pair_shas(&matrix, pair);
            if matrix.generation != expected_generation
                || cur_svc != service_sha
                || cur_cli != client_sha
                || matrix.check_fingerprint != check_fingerprint
                || matrix.environment_fingerprint != environment_fingerprint
            {
                return Ok(false);
            }
            tx.execute(
                "UPDATE repo_compat_pairs SET
                    outcome = ?3,
                    stale = 0,
                    stale_reason = NULL,
                    exit_code = NULL,
                    duration_ms = NULL,
                    evidence = NULL,
                    finished_at = NULL
                 WHERE matrix_id = ?1 AND pair = ?2",
                params![
                    matrix_id,
                    wire_name(pair)?,
                    wire_name(CompatPairOutcome::Running)?,
                ],
            )?;
            tx.execute(
                "UPDATE repo_compat_matrices SET updated_at = ?2 WHERE id = ?1",
                params![matrix_id, updated_at],
            )?;
            Ok(true)
        })
    }

    /// Records a pair result iff `(generation, service_sha, client_sha, check_fingerprint, environment_fingerprint)`
    /// still match the stored matrix; otherwise discards the late result and returns `false`.
    pub fn compat_record_pair_result(
        &self,
        matrix_id: &str,
        expected_generation: u64,
        result: &CompatPairResult,
        updated_at: &str,
    ) -> Result<bool> {
        self.commit(|tx, _| {
            let Some(matrix) = load_matrix_in_tx(tx, matrix_id)? else {
                return Ok(false);
            };
            let (cur_svc, cur_cli) = pair_shas(&matrix, result.pair);
            if matrix.generation != expected_generation
                || !matrix
                    .pairs
                    .iter()
                    .any(|p| p.pair == result.pair && p.outcome == CompatPairOutcome::Running)
                || cur_svc != result.service_sha
                || cur_cli != result.client_sha
                || matrix.check_fingerprint != result.check_fingerprint
                || matrix.environment_fingerprint != result.environment_fingerprint
            {
                return Ok(false);
            }
            tx.execute(
                "UPDATE repo_compat_pairs SET
                    outcome = ?3,
                    exit_code = ?4,
                    duration_ms = ?5,
                    evidence = ?6,
                    stale = ?7,
                    stale_reason = ?8,
                    finished_at = ?9
                 WHERE matrix_id = ?1 AND pair = ?2",
                params![
                    matrix_id,
                    wire_name(result.pair)?,
                    wire_name(result.outcome)?,
                    result.exit_code,
                    result.duration_ms.and_then(|v| i64::try_from(v).ok()),
                    result.evidence,
                    i64::from(result.stale),
                    result.stale_reason,
                    result.finished_at,
                ],
            )?;
            tx.execute(
                "UPDATE repo_compat_matrices SET updated_at = ?2 WHERE id = ?1",
                params![matrix_id, updated_at],
            )?;
            Ok(true)
        })
    }

    /// Marks any remaining `running` or `pending` pairs for `matrix_id` as `cancelled` at `expected_generation`.
    pub fn compat_cancel_active_pairs(
        &self,
        matrix_id: &str,
        expected_generation: u64,
        evidence: &str,
        finished_at: &str,
    ) -> Result<bool> {
        self.commit(|tx, _| {
            let Some(matrix) = load_matrix_in_tx(tx, matrix_id)? else {
                return Ok(false);
            };
            if matrix.generation != expected_generation {
                return Ok(false);
            }
            let cancelled = wire_name(CompatPairOutcome::Cancelled)?;
            let running = wire_name(CompatPairOutcome::Running)?;
            let pending = wire_name(CompatPairOutcome::Pending)?;
            let changed = tx.execute(
                "UPDATE repo_compat_pairs SET
                    outcome = ?2,
                    evidence = COALESCE(evidence, ?3),
                    finished_at = COALESCE(finished_at, ?4)
                 WHERE matrix_id = ?1 AND outcome IN (?5, ?6)",
                params![
                    matrix_id,
                    cancelled,
                    evidence,
                    finished_at,
                    running,
                    pending,
                ],
            )?;
            if changed > 0 {
                tx.execute(
                    "UPDATE repo_compat_matrices SET updated_at = ?2 WHERE id = ?1",
                    params![matrix_id, finished_at],
                )?;
            }
            Ok(changed > 0)
        })
    }

    pub fn compat_delete(&self, project_id: &str, matrix_id: &str) -> Result<bool> {
        self.commit(|tx, _| {
            let deleted = tx.execute(
                "DELETE FROM repo_compat_matrices WHERE id = ?1 AND project_id = ?2",
                params![matrix_id, project_id],
            )?;
            Ok(deleted > 0)
        })
    }

    /// Startup recovery: any pair still marked `running` was interrupted by restart; never mark `pass`.
    pub fn compat_recover_running(&self, evidence: &str, now: &str) -> Result<usize> {
        let running = wire_name(CompatPairOutcome::Running)?;
        let cancelled = wire_name(CompatPairOutcome::Cancelled)?;
        self.commit(|tx, _| {
            let count = tx.execute(
                "UPDATE repo_compat_pairs SET
                    outcome = ?1,
                    evidence = ?2,
                    finished_at = ?3
                 WHERE outcome = ?4",
                params![cancelled, evidence, now, running],
            )?;
            Ok(count)
        })
    }
}
