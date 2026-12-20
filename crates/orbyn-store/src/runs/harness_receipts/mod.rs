//! Durable action intent and step receipt storage for harness turns.

use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{OptionalExtension, Row, Transaction, params};

use crate::Store;
use crate::error::{CoreError, Result};

#[cfg(test)]
mod tests;

/// Maximum UTF-8 byte length stored for `redacted_result`.
pub const MAX_HARNESS_RECEIPT_RESULT_BYTES: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HarnessReceiptKey {
    pub run_id: String,
    pub step_index: u32,
    pub call_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HarnessReceiptState {
    Intent,
    Dispatched,
    Completed,
    Denied,
    Failed,
    Unknown,
}

impl HarnessReceiptState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Intent => "intent",
            Self::Dispatched => "dispatched",
            Self::Completed => "completed",
            Self::Denied => "denied",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        match raw {
            "intent" => Ok(Self::Intent),
            "dispatched" => Ok(Self::Dispatched),
            "completed" => Ok(Self::Completed),
            "denied" => Ok(Self::Denied),
            "failed" => Ok(Self::Failed),
            "unknown" => Ok(Self::Unknown),
            other => Err(CoreError::Invalid(format!(
                "unknown harness step receipt state: {other}"
            ))),
        }
    }

    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Denied | Self::Failed | Self::Unknown
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewHarnessStepIntent {
    pub key: HarnessReceiptKey,
    pub tool_name: String,
    pub request_digest: String,
    pub capability_version: u32,
    pub target_revision: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredHarnessStepReceipt {
    pub key: HarnessReceiptKey,
    pub tool_name: String,
    pub request_digest: String,
    pub capability_version: u32,
    pub target_revision: Option<String>,
    pub state: HarnessReceiptState,
    pub redacted_result: Option<String>,
    pub observed_revision: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

const SELECT_COLUMNS: &str = "run_id, step_index, call_id, tool_name, request_digest, \
    capability_version, target_revision, state, redacted_result, observed_revision, \
    created_at, updated_at";

fn now_unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn bound_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn digest_conflict(key: &HarnessReceiptKey) -> CoreError {
    CoreError::Invalid(format!(
        "harness step receipt conflict for ({}, {}, {}): request digest mismatch",
        key.run_id, key.step_index, key.call_id
    ))
}

fn missing_receipt(key: &HarnessReceiptKey) -> CoreError {
    CoreError::NotFound(format!(
        "harness step receipt ({}, {}, {})",
        key.run_id, key.step_index, key.call_id
    ))
}

fn row_to_receipt(row: &Row<'_>) -> rusqlite::Result<StoredHarnessStepReceipt> {
    let raw_step: i64 = row.get(1)?;
    let raw_cap: i64 = row.get(5)?;
    let raw_state: String = row.get(7)?;
    let step_index = u32::try_from(raw_step).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Integer,
            "step_index out of u32 range".into(),
        )
    })?;
    let capability_version = u32::try_from(raw_cap).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            5,
            rusqlite::types::Type::Integer,
            "capability_version out of u32 range".into(),
        )
    })?;
    let state = HarnessReceiptState::parse(&raw_state).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, err.into())
    })?;
    Ok(StoredHarnessStepReceipt {
        key: HarnessReceiptKey {
            run_id: row.get(0)?,
            step_index,
            call_id: row.get(2)?,
        },
        tool_name: row.get(3)?,
        request_digest: row.get(4)?,
        capability_version,
        target_revision: row.get(6)?,
        state,
        redacted_result: row.get(8)?,
        observed_revision: row.get(9)?,
        created_at: row.get(10)?,
        updated_at: row.get(11)?,
    })
}

fn fetch_in_tx(
    tx: &Transaction<'_>,
    key: &HarnessReceiptKey,
) -> Result<Option<StoredHarnessStepReceipt>> {
    let sql = format!(
        "SELECT {SELECT_COLUMNS} FROM harness_step_receipts \
         WHERE run_id = ?1 AND step_index = ?2 AND call_id = ?3"
    );
    Ok(tx
        .query_row(
            &sql,
            params![key.run_id, i64::from(key.step_index), key.call_id],
            row_to_receipt,
        )
        .optional()?)
}

fn list_in_tx(tx: &Transaction<'_>, run_id: &str) -> Result<Vec<StoredHarnessStepReceipt>> {
    let sql = format!(
        "SELECT {SELECT_COLUMNS} FROM harness_step_receipts \
         WHERE run_id = ?1 ORDER BY step_index ASC, call_id ASC"
    );
    let mut stmt = tx.prepare(&sql)?;
    let rows = stmt
        .query_map([run_id], row_to_receipt)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Atomically moves any `dispatched` harness step receipts for `run_id` to `unknown`
/// inside an existing transaction, leaving `completed`/`denied`/`failed`/`intent` intact.
pub(super) fn reconcile_interrupted_in_tx(
    tx: &Transaction<'_>,
    run_id: &str,
) -> Result<Vec<StoredHarnessStepReceipt>> {
    let ts = now_unix_millis();
    tx.execute(
        "UPDATE harness_step_receipts SET state = 'unknown', updated_at = ?2 \
         WHERE run_id = ?1 AND state = 'dispatched'",
        params![run_id, ts],
    )?;
    list_in_tx(tx, run_id)
}

impl Store {
    /// Persists an `intent` row BEFORE dispatch. Idempotent for matching digest;
    /// fails closed with a conflict error when `request_digest` differs.
    pub fn record_harness_intent(
        &self,
        intent: &NewHarnessStepIntent,
    ) -> Result<StoredHarnessStepReceipt> {
        if intent.key.run_id.trim().is_empty()
            || intent.key.call_id.trim().is_empty()
            || intent.tool_name.trim().is_empty()
            || intent.request_digest.trim().is_empty()
        {
            return Err(CoreError::Invalid(
                "harness step intent requires non-empty run_id, call_id, tool_name, and request_digest".into(),
            ));
        }
        self.commit(|tx, _| {
            if let Some(existing) = fetch_in_tx(tx, &intent.key)? {
                return if existing.request_digest == intent.request_digest
                    && existing.tool_name == intent.tool_name
                    && existing.capability_version == intent.capability_version
                    && existing.target_revision == intent.target_revision
                {
                    Ok(existing)
                } else {
                    Err(digest_conflict(&intent.key))
                };
            }
            let ts = now_unix_millis();
            tx.execute(
                "INSERT INTO harness_step_receipts \
                 (run_id, step_index, call_id, tool_name, request_digest, capability_version, \
                  target_revision, state, redacted_result, observed_revision, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'intent', NULL, NULL, ?8, ?8)",
                params![
                    intent.key.run_id,
                    i64::from(intent.key.step_index),
                    intent.key.call_id,
                    intent.tool_name,
                    intent.request_digest,
                    i64::from(intent.capability_version),
                    intent.target_revision,
                    ts,
                ],
            )?;
            Ok(StoredHarnessStepReceipt {
                key: intent.key.clone(),
                tool_name: intent.tool_name.clone(),
                request_digest: intent.request_digest.clone(),
                capability_version: intent.capability_version,
                target_revision: intent.target_revision.clone(),
                state: HarnessReceiptState::Intent,
                redacted_result: None,
                observed_revision: None,
                created_at: ts,
                updated_at: ts,
            })
        })
    }

    /// Transitions an `intent` step receipt to `dispatched`, verifying `request_digest`.
    pub fn mark_harness_dispatched(
        &self,
        key: &HarnessReceiptKey,
        request_digest: &str,
    ) -> Result<StoredHarnessStepReceipt> {
        self.commit(|tx, _| {
            let mut existing = fetch_in_tx(tx, key)?.ok_or_else(|| missing_receipt(key))?;
            if existing.request_digest != request_digest {
                return Err(digest_conflict(key));
            }
            if existing.state == HarnessReceiptState::Dispatched {
                return Ok(existing);
            }
            if existing.state != HarnessReceiptState::Intent {
                return Err(CoreError::Invalid(format!(
                    "cannot dispatch harness step receipt in state {}",
                    existing.state.as_str()
                )));
            }
            let ts = now_unix_millis();
            let changed = tx.execute(
                "UPDATE harness_step_receipts SET state = 'dispatched', updated_at = ?4 \
                 WHERE run_id = ?1 AND step_index = ?2 AND call_id = ?3 \
                   AND state = 'intent' AND request_digest = ?5",
                params![
                    key.run_id,
                    i64::from(key.step_index),
                    key.call_id,
                    ts,
                    request_digest
                ],
            )?;
            if changed == 0 {
                return Err(CoreError::Invalid(
                    "harness step receipt changed concurrently before dispatch".into(),
                ));
            }
            existing.state = HarnessReceiptState::Dispatched;
            existing.updated_at = ts;
            Ok(existing)
        })
    }

    /// Finalizes `intent | dispatched -> completed | denied | failed | unknown`,
    /// truncating `redacted_result` to [`MAX_HARNESS_RECEIPT_RESULT_BYTES`].
    pub fn finalize_harness_receipt(
        &self,
        key: &HarnessReceiptKey,
        request_digest: &str,
        state: HarnessReceiptState,
        redacted_result: Option<&str>,
        observed_revision: Option<&str>,
    ) -> Result<StoredHarnessStepReceipt> {
        if !state.is_terminal() {
            return Err(CoreError::Invalid(format!(
                "finalize_harness_receipt requires a terminal state, got {}",
                state.as_str()
            )));
        }
        let bounded =
            redacted_result.map(|text| bound_utf8_bytes(text, MAX_HARNESS_RECEIPT_RESULT_BYTES));
        self.commit(|tx, _| {
            let mut existing = fetch_in_tx(tx, key)?.ok_or_else(|| missing_receipt(key))?;
            if existing.request_digest != request_digest {
                return Err(digest_conflict(key));
            }
            if existing.state.is_terminal() {
                if existing.state == state
                    && existing.redacted_result == bounded
                    && existing.observed_revision.as_deref() == observed_revision
                {
                    return Ok(existing);
                }
                return Err(CoreError::Invalid(format!(
                    "cannot re-finalize harness step receipt from {} to {}",
                    existing.state.as_str(),
                    state.as_str()
                )));
            }
            let requires_dispatched = matches!(
                state,
                HarnessReceiptState::Completed | HarnessReceiptState::Unknown
            );
            if requires_dispatched && existing.state != HarnessReceiptState::Dispatched {
                return Err(CoreError::Invalid(format!(
                    "cannot finalize harness step receipt as {} from state {}",
                    state.as_str(),
                    existing.state.as_str()
                )));
            }
            let ts = now_unix_millis();
            let update_sql = if requires_dispatched {
                "UPDATE harness_step_receipts \
                 SET state = ?4, redacted_result = ?5, observed_revision = ?6, updated_at = ?7 \
                 WHERE run_id = ?1 AND step_index = ?2 AND call_id = ?3 \
                   AND state = 'dispatched' AND request_digest = ?8"
            } else {
                "UPDATE harness_step_receipts \
                 SET state = ?4, redacted_result = ?5, observed_revision = ?6, updated_at = ?7 \
                 WHERE run_id = ?1 AND step_index = ?2 AND call_id = ?3 \
                   AND state IN ('intent', 'dispatched') AND request_digest = ?8"
            };
            let changed = tx.execute(
                update_sql,
                params![
                    key.run_id,
                    i64::from(key.step_index),
                    key.call_id,
                    state.as_str(),
                    bounded,
                    observed_revision,
                    ts,
                    request_digest,
                ],
            )?;
            if changed == 0 {
                return Err(CoreError::Invalid(
                    "harness step receipt changed concurrently before finalize".into(),
                ));
            }
            existing.state = state;
            existing.redacted_result = bounded;
            existing.observed_revision = observed_revision.map(str::to_owned);
            existing.updated_at = ts;
            Ok(existing)
        })
    }

    pub fn get_harness_receipt(
        &self,
        key: &HarnessReceiptKey,
    ) -> Result<Option<StoredHarnessStepReceipt>> {
        let reader = self.reader();
        let sql = format!(
            "SELECT {SELECT_COLUMNS} FROM harness_step_receipts \
             WHERE run_id = ?1 AND step_index = ?2 AND call_id = ?3"
        );
        Ok(reader
            .query_row(
                &sql,
                params![key.run_id, i64::from(key.step_index), key.call_id],
                row_to_receipt,
            )
            .optional()?)
    }

    pub fn list_harness_receipts(&self, run_id: &str) -> Result<Vec<StoredHarnessStepReceipt>> {
        let reader = self.reader();
        let sql = format!(
            "SELECT {SELECT_COLUMNS} FROM harness_step_receipts \
             WHERE run_id = ?1 ORDER BY step_index ASC, call_id ASC"
        );
        let mut stmt = reader.prepare(&sql)?;
        let rows = stmt
            .query_map([run_id], row_to_receipt)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Atomically moves `dispatched -> unknown` for `run_id`, leaving verified terminal
    /// and `intent` rows intact, and returns the reconciled list.
    pub fn reconcile_interrupted_harness_receipts(
        &self,
        run_id: &str,
    ) -> Result<Vec<StoredHarnessStepReceipt>> {
        self.commit(|tx, _| reconcile_interrupted_in_tx(tx, run_id))
    }
}
