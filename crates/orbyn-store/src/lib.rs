//! Durable state. Every run, approval and event write is a transaction that
//! checks the current owner and state first; followers are woken only after
//! commit. Calls are short local SQLite operations and never span an await.

macro_rules! store_sql {
    ($path:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/sql/", $path))
    };
}
use store_sql;

use orbyn_util::error;
#[cfg(test)]
use orbyn_util::testing;
use orbyn_util::util;

use std::sync::Mutex;

use orbyn_contracts::Worktree;
use rusqlite::Connection;

use crate::util::{new_id, now};

mod account;
mod audit;
mod billing;
pub mod code_runs;
pub(crate) mod crew;
pub mod crew_always_on;
mod crew_continuity;
pub mod crew_maintenance;
pub mod crew_reality;
pub mod crew_routines;
mod crew_workspaces;
mod db;
pub use db::events_raw::RawThreadEvent;
pub use db::{
    MAX_TOOL_CALL_RETENTION_DAYS, MIN_TOOL_CALL_RETENTION_DAYS, ReadGuard, ToolCallHygieneReport,
};
mod devices;
mod governance;
mod hub;
pub(crate) mod migrations;
mod plan_preview_upgrade;
mod plugins;
mod projects;
mod pulls;
mod runs;
pub mod scoped_settings;
mod session_plan;
pub mod step_watches;
#[cfg(test)]
mod tests;
mod threads;

// Crate-internal aliases preserving sibling/submodule `crate::<mod>` and `super::<item>` paths.
pub(crate) use account::sync as account_sync;
pub(crate) use audit::{audit_row, insert_audit};
#[cfg(test)]
pub(crate) use db::migrate;
pub(crate) use db::{
    Appended, event_row, insert_event, parse_json, parse_wire, run_row, wire_name,
};
pub(crate) use devices::grants as device_grants;
pub(crate) use error::{CoreError, Result};
pub(crate) use governance::{approvals, questions};
pub(crate) use projects::core::{ensure_live, project_row, tombstone_project};
pub(crate) use projects::{profiles, setup};
pub(crate) use threads::core::{thread_row, with_run_state};

use crew::{crew_escape_retention, crew_goal, crew_merge_forge, crew_plan_steps, crew_schema};

// Public re-exports preserving the exact `orbyn_store` crate API.
pub use account::sync::{MergeReport, SyncConflict, is_old_tombstone};
pub use audit::AuditRecord;
pub use billing::billed_events::{
    AccountRead, BilledEvent, BilledTotal, Recorded, parse_billed_events,
};
#[cfg(any(test, feature = "test-support"))]
pub use crew::last_events_sql;
pub use crew::*;
pub use devices::grants::{DeviceGrant, DeviceGrantFacts};
pub use devices::usage_snapshots::StoredPeerUsageSnapshot;
pub use governance::approvals::{NewApproval, RememberRule};
pub use governance::redaction::StoredRedactionLedgerRow;
pub use governance::vault::{VaultItemRecord, VaultRedactionNeedle};
pub use hub::EventHub;
/// The ordered schema list, so an edge test can build a database at a chosen older version from
/// the same list a start applies. Test support only: nothing in a normal build reads it.
#[cfg(any(test, feature = "test-support"))]
pub use migrations::MIGRATIONS;
pub use plugins::StoredPluginState;
pub use projects::compat as repo_compat;
pub use projects::issue_trackers as project_issue_trackers;
pub use projects::library::{
    EnvSetFields, EnvSetRow, MAX_ENV_SETS, MAX_PROMPTS, MAX_WORKFLOWS, PromptFields, PromptRow,
    WorkflowFields, WorkflowRow, name_key as library_name_key,
};
pub use projects::memory::{MEMORY_UNDO_SECS, MemoryFilter, NewMemory, RULE_PROPOSAL_SAVED_BY};
pub use projects::profiles::{
    CrewApply, EngineSwitch, PROFILE_LIMIT, ProfileRow, ProfileSettings, ThreadApply,
};
pub use projects::repos as project_repos;
pub use projects::rule_proposals::RuleConflictDbUpdate;
pub use projects::setup::{NewSetup, SetupState};
pub use pulls::issue_watches::{IssueWatchRow, IssueWatchUpdate};
pub use pulls::issues::{TrackerConnection, tracker_of, tracker_text as tracker_name};
pub use pulls::queue::{PullGuideWrite, WatchRow, WatchUpdate};
pub use runs::{
    Admission, ChannelMode, CumulativeTokens, HarnessReceiptKey, HarnessReceiptState,
    MAX_HARNESS_RECEIPT_RESULT_BYTES, MAX_USAGE_REQUEST_ROWS, NewHarnessStepIntent,
    NewUsageRequest, Recovery, RunUsageContext, RunUsageTotal, SendAttempt,
    StoredHarnessStepReceipt, StoredUsageRequest, USAGE_REQUEST_RETENTION_DAYS, UsageLedgerWrite,
    UsageRequestsIter, UsageSnapshotWrite, WriterRecoveryInput,
};
pub use session_plan::receipt::SoloPlanStamp;
pub use session_plan::session_plan_prerequisites;
pub use threads::changes::{KeptChange, Snapshot};
pub use threads::checkpoints::budget::{
    DEFAULT_HANDOFF_TOKEN_CAP, FALLBACK_MODEL_WINDOW_TOKENS, FILE_ATTACHMENT_TOKENS, HandoffBudget,
    HandoffBudgetInput, HandoffBudgetOutcome, IMAGE_ATTACHMENT_TOKENS, MAX_HANDOFF_BYTES,
    MAX_HANDOFF_TOKEN_CAP, MIN_HANDOFF_TOKEN_CAP, MIN_WORK_RESERVE_TOKENS, estimate_tokens,
    handoff_budget, resolve_handoff_token_cap,
};
pub use threads::checkpoints::selector::{
    COMMAND_OUTPUT_TAIL_CHARS, MAX_OMITTED_ITEM_IDS, SelectedHistory, extract_historical_items,
    select_history,
};
pub use threads::checkpoints::{
    DEFAULT_MAX_CHARS_PER_ITEM, NativeSessionMove, ThreadItemPage, ThreadSummaryOmissions,
    format_omitted_recovery_hint,
};
pub use threads::core::delete_thread_in;
pub use threads::lifecycle::{LifecycleRules, LimitStop, TickReport, default_settings};
pub use threads::repos as thread_repos;
pub use threads::search;
pub use threads::{CHIEF_NUDGE_TAG_PREFIX, is_internal_chief_nudge_text};

pub(crate) const ACTIVE_STATES: &str = "('admitted', 'starting', 'running', 'awaiting_approval')";

/// Events read from the end of a thread when looking for one named event: a run reports its
/// tools near its start, so a recent run is found well inside this, and a lookup never
/// reads a whole thread's history.
pub(crate) const LATEST_EVENT_SCAN: i64 = 5000;

pub struct Store {
    pub(crate) write: Mutex<Connection>,
    pub(crate) read: db::read_pool::ReadPool,
    pub(crate) epoch: String,
    pub(crate) hub: EventHub,
    pub(crate) project_changes: tokio::sync::watch::Sender<u64>,
    /// Counts runs starting and ending, for what shows whether a run is active.
    pub(crate) run_changes: tokio::sync::watch::Sender<u64>,
    /// Counts local changes that queued an account field, to wake the sync worker.
    pub(crate) account_changes: tokio::sync::watch::Sender<u64>,
    pub(crate) upgrade: Option<orbyn_contracts::DatabaseUpgrade>,
    /// Name of a corrupt database moved aside when this start created a fresh one.
    pub(crate) quarantined: Option<String>,
    /// One lock per Crew task being cancelled, so two cancels of a task run one after the other.
    pub(crate) cancels:
        Mutex<std::collections::HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
    /// In-memory-only cache of active decrypted Vault secret needles for automatic redaction.
    pub(crate) vault_needles: governance::vault::VaultRedactionCache,
    pub(crate) revisions: db::revisions::WriteRevisions,
    pub(crate) usage_prune_count: std::sync::atomic::AtomicU64,
}

pub struct NewThread {
    pub project_id: String,
    pub title: String,
    pub engine: String,
    pub model: Option<String>,
    pub cwd: String,
    pub worktree: Option<Worktree>,
    pub skill_profile: Option<String>,
    pub parent_thread_id: Option<String>,
    pub relation: Option<String>,
    pub scratch: bool,
}

/// A folder to register.
pub struct NewProject<'a> {
    pub path: &'a str,
    pub name: &'a str,
    pub is_git: bool,
    pub managed: bool,
    pub scratch: bool,
}

/// Highest SQLite schema migration version compiled into this build.
pub fn latest_schema_version() -> i64 {
    migrations::MIGRATIONS.last().map_or(0, |(v, _)| *v)
}

/// Creates a brand-new disposable SQLite database at `path` with migrations replayed only
/// through `through_version` (inclusive), returning the highest applied version.
/// Refuses to overwrite an existing database file, symlink, or sidecar so live stores are never modified.
pub fn create_rehearsal_baseline(path: &std::path::Path, through_version: i64) -> Result<i64> {
    if through_version < 1 {
        return Err(CoreError::Invalid(
            "rehearsal baseline requires through_version >= 1".into(),
        ));
    }
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(CoreError::Invalid(
            "rehearsal baseline refuses to overwrite an existing database or symlink".into(),
        ));
    }
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut os = path.as_os_str().to_owned();
        os.push(suffix);
        if std::fs::symlink_metadata(std::path::PathBuf::from(os)).is_ok() {
            return Err(CoreError::Invalid(
                "rehearsal baseline refuses when SQLite sidecars already exist".into(),
            ));
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let claimed = opts.open(path)?;
    drop(claimed);
    let mut conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let tx = conn.transaction()?;
    tx.execute_batch(
        "CREATE TABLE schema_migrations(version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL, checksum TEXT)",
    )?;
    let mut applied = 0i64;
    for (version, sql) in migrations::MIGRATIONS
        .iter()
        .filter(|(version, _)| *version <= through_version)
    {
        tx.execute_batch(sql)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at, checksum) VALUES (?1, 'rehearsal-baseline', ?2)",
            rusqlite::params![version, db::migration_checksum::checksum(sql)],
        )?;
        applied = *version;
    }
    tx.commit()?;
    db::pragmas::set_user_version(&conn, applied)?;
    Ok(applied)
}
