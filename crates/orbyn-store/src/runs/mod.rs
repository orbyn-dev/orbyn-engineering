//! Run lifecycle writes. Every transition is a compare-and-set on the previous
//! state and the owner epoch, so a late event or a stale process cannot move a run.

mod admission;
pub use admission::attempt::{ChannelMode, SendAttempt};
mod close;
mod harness_receipts;
mod items;
mod lifecycle;
mod recovery;
mod session;
#[cfg(test)]
mod tests;
mod usage;
pub(crate) mod usage_ledger;
#[cfg(test)]
mod usage_ledger_tests;
pub(crate) mod usage_query;
pub(crate) mod usage_retention;
mod usage_totals;
#[cfg(test)]
mod usage_totals_tests;
mod writer_recovery;

pub use crate::db::events_batch::{UsageLedgerWrite, UsageSnapshotWrite};
pub use harness_receipts::{
    HarnessReceiptKey, HarnessReceiptState, MAX_HARNESS_RECEIPT_RESULT_BYTES, NewHarnessStepIntent,
    StoredHarnessStepReceipt,
};
pub use lifecycle::Admission;
pub(super) use lifecycle::{admit_in, admit_in_for_engine, guard_active, set_state};
pub use recovery::Recovery;
pub use usage::CumulativeTokens;
pub use usage_ledger::{NewUsageRequest, RunUsageContext, StoredUsageRequest};
pub use usage_query::UsageRequestsIter;
pub use usage_retention::{MAX_USAGE_REQUEST_ROWS, USAGE_REQUEST_RETENTION_DAYS};
pub use usage_totals::RunUsageTotal;
pub use writer_recovery::WriterRecoveryInput;

pub(crate) const RUN_COLUMNS: &str =
    "id, thread_id, state, error, started_at, ended_at, chief_comms_mode, chief_silent_handoff";
