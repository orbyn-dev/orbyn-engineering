//! Durable storage for cross-repository compatibility matrices and pair outcomes (#6090).

mod ops;

use orbyn_contracts::{CompatCheckSpec, CompatPairKind, CompatPairResult};
use rusqlite::{OptionalExtension, Transaction, params};

use crate::Store;
use crate::db::{parse_json, parse_wire, wire_name};
use crate::error::Result;

/// Canonical display order for the 4 cells of a compatibility matrix.
pub const ALL_PAIRS: [CompatPairKind; 4] = [
    CompatPairKind::CurrentCurrent,
    CompatPairKind::CurrentCandidate,
    CompatPairKind::CandidateCurrent,
    CompatPairKind::CandidateCandidate,
];

/// Persisted compatibility matrix row paired with its 4 cell rows.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredCompatMatrix {
    pub id: String,
    pub project_id: String,
    pub service_repo_id: String,
    pub service_repo_name: String,
    pub client_repo_id: String,
    pub client_repo_name: String,
    pub service_current_ref: String,
    pub service_current_sha: String,
    pub service_candidate_ref: String,
    pub service_candidate_sha: String,
    pub client_current_ref: String,
    pub client_current_sha: String,
    pub client_candidate_ref: String,
    pub client_candidate_sha: String,
    pub check: CompatCheckSpec,
    pub check_fingerprint: String,
    pub environment_fingerprint: String,
    pub generation: u64,
    pub pairs: Vec<CompatPairResult>,
    pub created_at: String,
    pub updated_at: String,
}

/// Resolved update payload applied atomically to a stored compatibility matrix.
#[derive(Clone, Debug, PartialEq)]
pub struct CompatMatrixUpdate {
    pub expected_generation: u64,
    pub service_current_ref: String,
    pub service_current_sha: String,
    pub service_candidate_ref: String,
    pub service_candidate_sha: String,
    pub client_current_ref: String,
    pub client_current_sha: String,
    pub client_candidate_ref: String,
    pub client_candidate_sha: String,
    pub check: CompatCheckSpec,
    pub check_fingerprint: String,
    pub environment_fingerprint: String,
    pub updated_at: String,
}

/// Returns `(service_sha, client_sha)` expected for `pair` on `matrix`.
pub fn pair_shas(matrix: &StoredCompatMatrix, pair: CompatPairKind) -> (&str, &str) {
    match pair {
        CompatPairKind::CurrentCurrent => (&matrix.service_current_sha, &matrix.client_current_sha),
        CompatPairKind::CurrentCandidate => {
            (&matrix.service_current_sha, &matrix.client_candidate_sha)
        }
        CompatPairKind::CandidateCurrent => {
            (&matrix.service_candidate_sha, &matrix.client_current_sha)
        }
        CompatPairKind::CandidateCandidate => {
            (&matrix.service_candidate_sha, &matrix.client_candidate_sha)
        }
    }
}

const MATRIX_COLUMNS: &str = "id, project_id, service_repo_id, service_repo_name, client_repo_id,
    client_repo_name, service_current_ref, service_current_sha, service_candidate_ref,
    service_candidate_sha, client_current_ref, client_current_sha, client_candidate_ref,
    client_candidate_sha, check_json, check_fingerprint, environment_fingerprint, generation,
    created_at, updated_at";

const PAIR_COLUMNS: &str = "pair, service_sha, client_sha, check_fingerprint,
    environment_fingerprint, outcome, exit_code, duration_ms, evidence, stale, stale_reason,
    finished_at";

fn pair_order(pair: CompatPairKind) -> usize {
    match pair {
        CompatPairKind::CurrentCurrent => 0,
        CompatPairKind::CurrentCandidate => 1,
        CompatPairKind::CandidateCurrent => 2,
        CompatPairKind::CandidateCandidate => 3,
    }
}

fn read_matrix_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredCompatMatrix> {
    let generation: i64 = row.get(17)?;
    Ok(StoredCompatMatrix {
        id: row.get(0)?,
        project_id: row.get(1)?,
        service_repo_id: row.get(2)?,
        service_repo_name: row.get(3)?,
        client_repo_id: row.get(4)?,
        client_repo_name: row.get(5)?,
        service_current_ref: row.get(6)?,
        service_current_sha: row.get(7)?,
        service_candidate_ref: row.get(8)?,
        service_candidate_sha: row.get(9)?,
        client_current_ref: row.get(10)?,
        client_current_sha: row.get(11)?,
        client_candidate_ref: row.get(12)?,
        client_candidate_sha: row.get(13)?,
        check: parse_json(14, &row.get::<_, String>(14)?)?,
        check_fingerprint: row.get(15)?,
        environment_fingerprint: row.get(16)?,
        generation: u64::try_from(generation).unwrap_or(0),
        pairs: Vec::new(),
        created_at: row.get(18)?,
        updated_at: row.get(19)?,
    })
}

fn read_pair_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CompatPairResult> {
    let duration: Option<i64> = row.get(7)?;
    let stale: i64 = row.get(9)?;
    Ok(CompatPairResult {
        pair: parse_wire(0, row.get(0)?)?,
        service_sha: row.get(1)?,
        client_sha: row.get(2)?,
        check_fingerprint: row.get(3)?,
        environment_fingerprint: row.get(4)?,
        outcome: parse_wire(5, row.get(5)?)?,
        exit_code: row.get(6)?,
        duration_ms: duration.and_then(|v| u64::try_from(v).ok()),
        evidence: row.get(8)?,
        stale: stale != 0,
        stale_reason: row.get(10)?,
        finished_at: row.get(11)?,
    })
}

fn load_pairs(conn: &rusqlite::Connection, matrix_id: &str) -> Result<Vec<CompatPairResult>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PAIR_COLUMNS} FROM repo_compat_pairs WHERE matrix_id = ?1"
    ))?;
    let rows = stmt.query_map([matrix_id], read_pair_row)?;
    let mut pairs: Vec<CompatPairResult> = rows.collect::<std::result::Result<_, _>>()?;
    pairs.sort_by_key(|p| pair_order(p.pair));
    Ok(pairs)
}

pub(super) fn load_matrix_in_tx(
    tx: &Transaction<'_>,
    matrix_id: &str,
) -> Result<Option<StoredCompatMatrix>> {
    let Some(mut matrix) = tx
        .query_row(
            &format!("SELECT {MATRIX_COLUMNS} FROM repo_compat_matrices WHERE id = ?1"),
            [matrix_id],
            read_matrix_row,
        )
        .optional()?
    else {
        return Ok(None);
    };
    matrix.pairs = load_pairs(tx, matrix_id)?;
    Ok(Some(matrix))
}

impl Store {
    pub fn compat_list(&self, project_id: &str) -> Result<Vec<StoredCompatMatrix>> {
        let conn = self.reader();
        let mut stmt = conn.prepare(&format!(
            "SELECT {MATRIX_COLUMNS} FROM repo_compat_matrices
             WHERE project_id = ?1 ORDER BY created_at DESC, id DESC"
        ))?;
        let rows = stmt.query_map([project_id], read_matrix_row)?;
        let mut matrices: Vec<StoredCompatMatrix> = rows.collect::<std::result::Result<_, _>>()?;
        for matrix in &mut matrices {
            matrix.pairs = load_pairs(&conn, &matrix.id)?;
        }
        Ok(matrices)
    }

    pub fn compat_get(
        &self,
        project_id: &str,
        matrix_id: &str,
    ) -> Result<Option<StoredCompatMatrix>> {
        let conn = self.reader();
        let Some(mut matrix) = conn
            .query_row(
                &format!(
                    "SELECT {MATRIX_COLUMNS} FROM repo_compat_matrices
                     WHERE project_id = ?1 AND id = ?2"
                ),
                params![project_id, matrix_id],
                read_matrix_row,
            )
            .optional()?
        else {
            return Ok(None);
        };
        matrix.pairs = load_pairs(&conn, &matrix.id)?;
        Ok(Some(matrix))
    }

    pub fn compat_insert(&self, matrix: &StoredCompatMatrix) -> Result<()> {
        let check_json = serde_json::to_string(&matrix.check)?;
        let generation = i64::try_from(matrix.generation).unwrap_or(i64::MAX);
        self.commit(|tx, _| {
            tx.execute(
                "INSERT INTO repo_compat_matrices (
                    id, project_id, service_repo_id, service_repo_name, client_repo_id,
                    client_repo_name, service_current_ref, service_current_sha,
                    service_candidate_ref, service_candidate_sha, client_current_ref,
                    client_current_sha, client_candidate_ref, client_candidate_sha,
                    check_json, check_fingerprint, environment_fingerprint, generation,
                    created_at, updated_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                    ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20
                )",
                params![
                    matrix.id,
                    matrix.project_id,
                    matrix.service_repo_id,
                    matrix.service_repo_name,
                    matrix.client_repo_id,
                    matrix.client_repo_name,
                    matrix.service_current_ref,
                    matrix.service_current_sha,
                    matrix.service_candidate_ref,
                    matrix.service_candidate_sha,
                    matrix.client_current_ref,
                    matrix.client_current_sha,
                    matrix.client_candidate_ref,
                    matrix.client_candidate_sha,
                    check_json,
                    matrix.check_fingerprint,
                    matrix.environment_fingerprint,
                    generation,
                    matrix.created_at,
                    matrix.updated_at,
                ],
            )?;
            for pair in &matrix.pairs {
                tx.execute(
                    "INSERT INTO repo_compat_pairs (
                        matrix_id, pair, service_sha, client_sha, check_fingerprint,
                        environment_fingerprint, outcome, exit_code, duration_ms, evidence,
                        stale, stale_reason, finished_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        matrix.id,
                        wire_name(pair.pair)?,
                        pair.service_sha,
                        pair.client_sha,
                        pair.check_fingerprint,
                        pair.environment_fingerprint,
                        wire_name(pair.outcome)?,
                        pair.exit_code,
                        pair.duration_ms.and_then(|v| i64::try_from(v).ok()),
                        pair.evidence,
                        i64::from(pair.stale),
                        pair.stale_reason,
                        pair.finished_at,
                    ],
                )?;
            }
            Ok(())
        })
    }
}
