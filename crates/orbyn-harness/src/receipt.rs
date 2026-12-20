//! Pure step receipt and crash-reconciliation types for first-party harness turns.

use serde::{Deserialize, Serialize};

/// Maximum UTF-8 byte length persisted for a redacted tool result summary.
pub const MAX_REDACTED_RESULT_BYTES: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct StepReceiptKey {
    pub run_id: String,
    pub step_index: u32,
    pub call_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepReceiptState {
    Intent,
    Dispatched,
    Completed,
    Denied,
    Failed,
    Unknown,
}

impl StepReceiptState {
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

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "intent" => Some(Self::Intent),
            "dispatched" => Some(Self::Dispatched),
            "completed" => Some(Self::Completed),
            "denied" => Some(Self::Denied),
            "failed" => Some(Self::Failed),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }

    pub const fn is_verified_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Denied | Self::Failed)
    }

    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Denied | Self::Failed | Self::Unknown
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepReceiptIntent {
    pub key: StepReceiptKey,
    pub tool_name: String,
    pub request_digest: String,
    pub capability_version: u32,
    pub target_revision: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepReceiptRecord {
    pub key: StepReceiptKey,
    pub tool_name: String,
    pub request_digest: String,
    pub capability_version: u32,
    pub target_revision: Option<String>,
    pub state: StepReceiptState,
    pub redacted_result: Option<String>,
    pub observed_revision: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReconciliationAction {
    /// Verified terminal receipt (`Completed | Denied | Failed`): reattach once without re-running.
    ReplayVerified(StepReceiptRecord),
    /// Unconfirmed effect (`Dispatched | Unknown`): hold for person reconciliation, never auto-repeat.
    HoldUnknown(StepReceiptRecord),
    /// Terminated before send (`Intent`): never dispatched; do not replay.
    MarkNotDispatched(StepReceiptRecord),
}

/// Pure reconciliation decision for an interrupted turn's step receipt.
pub fn reconcile_receipt(record: &StepReceiptRecord) -> ReconciliationAction {
    match record.state {
        StepReceiptState::Completed | StepReceiptState::Denied | StepReceiptState::Failed => {
            ReconciliationAction::ReplayVerified(record.clone())
        }
        StepReceiptState::Dispatched | StepReceiptState::Unknown => {
            ReconciliationAction::HoldUnknown(record.clone())
        }
        StepReceiptState::Intent => ReconciliationAction::MarkNotDispatched(record.clone()),
    }
}

/// Truncates `text` to at most [`MAX_REDACTED_RESULT_BYTES`] bytes on a UTF-8 boundary.
pub fn bound_redacted_result(text: &str) -> String {
    if text.len() <= MAX_REDACTED_RESULT_BYTES {
        return text.to_owned();
    }
    let mut end = MAX_REDACTED_RESULT_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(state: StepReceiptState) -> StepReceiptRecord {
        StepReceiptRecord {
            key: StepReceiptKey {
                run_id: "run-1".into(),
                step_index: 0,
                call_id: "call-1".into(),
            },
            tool_name: "write_file".into(),
            request_digest: "a".repeat(64),
            capability_version: 1,
            target_revision: Some("rev-1".into()),
            state,
            redacted_result: Some("ok".into()),
            observed_revision: None,
        }
    }

    #[test]
    fn reconcile_and_state_roundtrip() {
        for state in [
            StepReceiptState::Completed,
            StepReceiptState::Denied,
            StepReceiptState::Failed,
        ] {
            let rec = sample(state);
            assert_eq!(
                reconcile_receipt(&rec),
                ReconciliationAction::ReplayVerified(rec)
            );
            assert_eq!(StepReceiptState::parse(state.as_str()), Some(state));
        }
        for state in [StepReceiptState::Dispatched, StepReceiptState::Unknown] {
            let rec = sample(state);
            assert_eq!(
                reconcile_receipt(&rec),
                ReconciliationAction::HoldUnknown(rec)
            );
            assert_eq!(StepReceiptState::parse(state.as_str()), Some(state));
        }
        let intent = sample(StepReceiptState::Intent);
        assert_eq!(
            reconcile_receipt(&intent),
            ReconciliationAction::MarkNotDispatched(intent)
        );
        assert_eq!(StepReceiptState::parse("bogus"), None);
    }

    #[test]
    fn bound_redacted_result_respects_utf8_and_max_bytes() {
        assert_eq!(
            bound_redacted_result(&"x".repeat(MAX_REDACTED_RESULT_BYTES + 100)).len(),
            MAX_REDACTED_RESULT_BYTES
        );
        let prefix = "a".repeat(MAX_REDACTED_RESULT_BYTES - 1);
        assert_eq!(bound_redacted_result(&format!("{prefix}🚀tail")), prefix);
    }
}
