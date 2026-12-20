//! Core coordination for durable harness step receipts, canonical request digests,
//! secret redaction, and interrupted-turn reconciliation.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use orbyn_harness::{
    MAX_REDACTED_RESULT_BYTES, ReconciliationAction, StepReceiptIntent, StepReceiptKey,
    StepReceiptRecord, StepReceiptState, bound_redacted_result, reconcile_receipt,
};
use orbyn_redaction::{Redactor, cut_safely};
use orbyn_store::{
    HarnessReceiptKey, HarnessReceiptState, NewHarnessStepIntent, Store, StoredHarnessStepReceipt,
};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::Result;

/// Computes a deterministic SHA-256 hex digest over normalized
/// `(tool_name, canonical JSON arguments, capability_version, target_revision)`.
pub fn canonical_request_digest(
    tool_name: &str,
    arguments: &Value,
    capability_version: u32,
    target_revision: Option<&str>,
) -> String {
    let mut canonical = String::new();
    canonical.push_str("{\"arguments\":");
    write_canonical_json(arguments, &mut canonical);
    canonical.push_str(",\"capability_version\":");
    let _ = write!(&mut canonical, "{capability_version}");
    canonical.push_str(",\"target_revision\":");
    match target_revision {
        Some(rev) => write_json_string(rev, &mut canonical),
        None => canonical.push_str("null"),
    }
    canonical.push_str(",\"tool_name\":");
    write_json_string(tool_name, &mut canonical);
    canonical.push('}');

    let digest = Sha256::digest(canonical.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn write_json_string(text: &str, out: &mut String) {
    if let Ok(encoded) = serde_json::to_string(text) {
        out.push_str(&encoded);
    } else {
        out.push_str("\"\"");
    }
}

fn write_canonical_json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let _ = write!(out, "{n}");
        }
        Value::String(s) => write_json_string(s, out),
        Value::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_canonical_json(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            out.push('{');
            for (idx, (k, v)) in sorted.into_iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_json_string(k, out);
                out.push(':');
                write_canonical_json(v, out);
            }
            out.push('}');
        }
    }
}

fn extra_bearer_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bbearer\s+[A-Za-z0-9._~+/-]{8,}=*").ok())
        .as_ref()
}

fn extra_short_token_regex() -> Option<&'static Regex> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(?:sk-[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9]{8,})\b").ok())
        .as_ref()
}

/// Redacts recognized secrets and credential assignments before durable storage,
/// then bounds the result to [`MAX_REDACTED_RESULT_BYTES`] without splitting UTF-8
/// characters or `[hidden: ...]` markers.
pub fn redact_and_bound_result(raw: &str) -> String {
    let mut scrubbed = Redactor::locked().labelled(raw);
    if let Some(re) = extra_bearer_regex() {
        scrubbed = re
            .replace_all(&scrubbed, "[hidden: Bearer token]")
            .into_owned();
    }
    if let Some(re) = extra_short_token_regex() {
        scrubbed = re.replace_all(&scrubbed, "[hidden: API key]").into_owned();
    }
    if scrubbed.len() <= MAX_REDACTED_RESULT_BYTES {
        return scrubbed;
    }
    // Binary search `char_limit` so multi-byte UTF-8 text truncates cleanly near
    // `MAX_REDACTED_RESULT_BYTES` without splitting markers or secret runs.
    let mut low = 0usize;
    let mut high = scrubbed.chars().count().min(MAX_REDACTED_RESULT_BYTES);
    let mut best = String::new();
    while low <= high {
        let mid = low + (high - low) / 2;
        let candidate = cut_safely(&scrubbed, mid);
        if candidate.len() <= MAX_REDACTED_RESULT_BYTES {
            best = candidate;
            low = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            high = mid - 1;
        }
    }
    if best.is_empty() && !scrubbed.is_empty() {
        let mut fallback = bound_redacted_result(&scrubbed);
        if let Some(open) = fallback
            .rfind("[hidden: ")
            .filter(|&idx| !fallback[idx..].contains(']'))
        {
            fallback.truncate(open);
        }
        return fallback;
    }
    best
}

fn to_store_key(key: &StepReceiptKey) -> HarnessReceiptKey {
    HarnessReceiptKey {
        run_id: key.run_id.clone(),
        step_index: key.step_index,
        call_id: key.call_id.clone(),
    }
}

fn to_store_state(state: StepReceiptState) -> HarnessReceiptState {
    match state {
        StepReceiptState::Intent => HarnessReceiptState::Intent,
        StepReceiptState::Dispatched => HarnessReceiptState::Dispatched,
        StepReceiptState::Completed => HarnessReceiptState::Completed,
        StepReceiptState::Denied => HarnessReceiptState::Denied,
        StepReceiptState::Failed => HarnessReceiptState::Failed,
        StepReceiptState::Unknown => HarnessReceiptState::Unknown,
    }
}

fn from_store_state(state: HarnessReceiptState) -> StepReceiptState {
    match state {
        HarnessReceiptState::Intent => StepReceiptState::Intent,
        HarnessReceiptState::Dispatched => StepReceiptState::Dispatched,
        HarnessReceiptState::Completed => StepReceiptState::Completed,
        HarnessReceiptState::Denied => StepReceiptState::Denied,
        HarnessReceiptState::Failed => StepReceiptState::Failed,
        HarnessReceiptState::Unknown => StepReceiptState::Unknown,
    }
}

fn from_store_record(row: StoredHarnessStepReceipt) -> StepReceiptRecord {
    StepReceiptRecord {
        key: StepReceiptKey {
            run_id: row.key.run_id,
            step_index: row.key.step_index,
            call_id: row.key.call_id,
        },
        tool_name: row.tool_name,
        request_digest: row.request_digest,
        capability_version: row.capability_version,
        target_revision: row.target_revision,
        state: from_store_state(row.state),
        redacted_result: row.redacted_result,
        observed_revision: row.observed_revision,
    }
}

/// Coordinates durable step-receipt intent, dispatch, redacted outcome recording,
/// and interrupted-turn reconciliation over [`Store`].
#[derive(Clone)]
pub struct StepReceiptCoordinator {
    store: Arc<Store>,
}

impl StepReceiptCoordinator {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }

    /// Computes the canonical request digest and persists an `intent` row before dispatch.
    pub fn persist_intent(
        &self,
        key: StepReceiptKey,
        tool_name: impl Into<String>,
        arguments: &Value,
        capability_version: u32,
        target_revision: Option<String>,
    ) -> Result<StepReceiptRecord> {
        let tool_name = tool_name.into();
        let request_digest = canonical_request_digest(
            &tool_name,
            arguments,
            capability_version,
            target_revision.as_deref(),
        );
        self.persist_intent_raw(&StepReceiptIntent {
            key,
            tool_name,
            request_digest,
            capability_version,
            target_revision,
        })
    }

    /// Persists a pre-built [`StepReceiptIntent`] before dispatch.
    pub fn persist_intent_raw(&self, intent: &StepReceiptIntent) -> Result<StepReceiptRecord> {
        let stored = self.store.record_harness_intent(&NewHarnessStepIntent {
            key: to_store_key(&intent.key),
            tool_name: intent.tool_name.clone(),
            request_digest: intent.request_digest.clone(),
            capability_version: intent.capability_version,
            target_revision: intent.target_revision.clone(),
        })?;
        Ok(from_store_record(stored))
    }

    /// Transitions a persisted `intent` receipt to `dispatched`, verifying `request_digest`.
    pub fn mark_dispatched(
        &self,
        key: &StepReceiptKey,
        request_digest: &str,
    ) -> Result<StepReceiptRecord> {
        let stored = self
            .store
            .mark_harness_dispatched(&to_store_key(key), request_digest)?;
        Ok(from_store_record(stored))
    }

    /// Scrubs secrets from `raw_result`, bounds it to 4 KiB, and finalizes the receipt.
    pub fn record_outcome(
        &self,
        key: &StepReceiptKey,
        request_digest: &str,
        state: StepReceiptState,
        raw_result: Option<&str>,
        observed_revision: Option<&str>,
    ) -> Result<StepReceiptRecord> {
        let scrubbed = raw_result.map(redact_and_bound_result);
        let stored = self.store.finalize_harness_receipt(
            &to_store_key(key),
            request_digest,
            to_store_state(state),
            scrubbed.as_deref(),
            observed_revision,
        )?;
        Ok(from_store_record(stored))
    }

    /// Lists all step receipts for `run_id` in deterministic `(step_index, call_id)` order.
    pub fn list_receipts(&self, run_id: &str) -> Result<Vec<StepReceiptRecord>> {
        let rows = self.store.list_harness_receipts(run_id)?;
        Ok(rows.into_iter().map(from_store_record).collect())
    }

    /// Reconciles an interrupted run atomically in SQLite (`dispatched -> unknown`)
    /// and returns the deterministic [`ReconciliationAction`] for each step receipt.
    pub fn reconcile_run(&self, run_id: &str) -> Result<Vec<ReconciliationAction>> {
        let rows = self.store.reconcile_interrupted_harness_receipts(run_id)?;
        Ok(rows
            .into_iter()
            .map(from_store_record)
            .map(|record| reconcile_receipt(&record))
            .collect())
    }
}
