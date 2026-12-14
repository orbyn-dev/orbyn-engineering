//! Durable state. Every run, approval and event write is a transaction that
//! checks the current owner and state first; followers are woken only after
//! commit. Calls are short local SQLite operations and never span an await.

mod account_sync;
mod agent_projects;
mod approvals;
#[cfg(test)]
mod attachment_sources_tests;
mod automations;
mod billed_events;
#[cfg(test)]
mod billed_events_tests;
mod catalog;
mod changes;
mod checkpoints;
mod crew;
mod crew_added_lanes;
mod crew_artifact_prunes;
mod crew_autonomy;
mod crew_autonomy_person;
#[cfg(test)]
mod crew_autonomy_tests;
mod crew_autopilot;
mod crew_background;
#[cfg(test)]
mod crew_background_tests;
mod crew_background_watch;
#[cfg(test)]
mod crew_background_watch_tests;
mod crew_backtest;
#[cfg(test)]
mod crew_backtest_tests;
mod crew_bus;
#[cfg(test)]
mod crew_bus_tests;
mod crew_cancel;
mod crew_capacity;
#[cfg(test)]
mod crew_capacity_tests;
pub(crate) mod crew_continuity;
pub(crate) mod crew_decisions;
mod crew_digest_claims;
mod crew_escape_checks;
#[cfg(test)]
mod crew_escape_checks_tests;
mod crew_escape_person;
#[cfg(test)]
mod crew_escape_person_tests;
mod crew_escape_retention;
#[cfg(test)]
mod crew_escape_retention_tests;
mod crew_escape_scan;
#[cfg(test)]
mod crew_escape_scan_tests;
mod crew_escapes;
#[cfg(test)]
mod crew_escapes_tests;
mod crew_eval_samples;
#[cfg(test)]
mod crew_eval_samples_tests;
mod crew_finding_dismissals;
mod crew_flow;
#[cfg(test)]
mod crew_formats_tests;
mod crew_futures;
mod crew_goal;
mod crew_goal_candidate;
mod crew_guard;
mod crew_head_proofs;
#[cfg(test)]
mod crew_lease_tests;
mod crew_leases;
mod crew_lessons;
#[cfg(test)]
mod crew_lessons_tests;
mod crew_merge_corrections;
mod crew_merge_forge;
mod crew_skill_proposals;
#[cfg(test)]
mod crew_skill_proposals_tests;
mod crew_solo_merges;
#[cfg(test)]
mod crew_solo_merges_tests;
pub(crate) use crew_merge_corrections::ForgeCorrection;
#[cfg(test)]
mod code_run_waits_tests;
pub(crate) mod code_runs;
mod crew_manual_checks;
#[cfg(test)]
mod crew_manual_checks_tests;
mod crew_merges;
#[cfg(test)]
mod crew_merges_tests;
mod crew_needs_you;
mod crew_oracle;
#[cfg(test)]
mod crew_oracle_tests;
mod crew_paused_starts;
#[cfg(test)]
mod crew_paused_starts_tests;
mod crew_person_commits;
#[cfg(test)]
mod crew_person_commits_tests;
mod crew_plan_steps;
mod crew_profile;
mod crew_provenance;
#[cfg(test)]
mod crew_provenance_tests;
mod crew_rerun;
mod crew_resume;
mod crew_review;
mod crew_review_controls;
#[cfg(test)]
mod crew_review_migration_tests;
mod crew_review_publications;
mod crew_run_signatures;
mod crew_runs;
mod crew_schema;
mod crew_task_checks;
mod crew_task_ledger;
#[cfg(test)]
mod crew_tests;
mod crew_tier_settings;
mod crew_worker_provider;
mod device_grants;
#[cfg(test)]
mod device_grants_tests;
pub use device_grants::{DeviceGrant, DeviceGrantFacts};
mod gate_history;
mod hub;
mod installs;
mod issue_watches;
mod issues;
pub(crate) mod project_issue_trackers;
pub(crate) mod project_repos;
mod thread_import;
pub(crate) mod thread_repos;
#[cfg(test)]
mod thread_repos_tests;
pub use issue_watches::{IssueWatchRow, IssueWatchUpdate};
pub use issues::TrackerConnection;
pub(crate) use issues::{tracker_of, tracker_text as tracker_name};
mod migrations;
/// The ordered schema list, so an edge test can build a database at a chosen older version from
/// the same list a start applies. Test support only: nothing in a normal build reads it.
#[cfg(any(test, feature = "test-support"))]
pub use migrations::MIGRATIONS;
mod native_sessions;
#[cfg(test)]
mod plan_mode_drop_tests;
mod plan_preview_upgrade;
mod profiles;
#[cfg(test)]
mod pull_guide_repos_tests;
#[cfg(test)]
mod pull_repos_tests;
#[cfg(test)]
mod pull_viewed_repos_tests;
#[cfg(test)]
mod pull_watch_repos_tests;
pub use profiles::{
    CrewApply, EngineSwitch, PROFILE_LIMIT, ProfileRow, ProfileSettings, ThreadApply,
};
mod library;
pub use library::{
    EnvSetFields, EnvSetRow, MAX_ENV_SETS, MAX_PROMPTS, MAX_WORKFLOWS, PromptFields, PromptRow,
    WorkflowFields, WorkflowRow, name_key as library_name_key,
};
mod memory;
pub use memory::{MEMORY_UNDO_SECS, MemoryFilter, NewMemory};
mod project_changes;
mod project_names;
mod questions;
mod queue;
mod redaction;
pub use redaction::StoredRedactionLedgerRow;
mod runs;
pub(crate) mod scoped_settings;
#[cfg(feature = "engine-client")]
pub(crate) use account_sync::is_old_tombstone;
pub use account_sync::{MergeReport, SyncConflict};
mod session_plan;
mod setup;
pub(crate) mod step_watches;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod thread_lifecycle_tests;
mod threads;
mod usage_snapshots;

pub use billed_events::{AccountRead, BilledEvent, BilledTotal, Recorded, parse_billed_events};
pub use changes::{KeptChange, Snapshot};
pub use checkpoints::NativeSessionMove;
pub use crew::{CrewPinnedRef, CrewTask};
pub use crew_added_lanes::AddedLane;
pub use crew_autonomy::{AreaChange, AreaEvent, AreaMode, AreaWrite};
pub use crew_autonomy_person::{PersonWrite, Seen};
pub use crew_autopilot::{AutopilotEvent, EVENT_KINDS};
pub use crew_background::{
    BackgroundReviewRow, BackgroundRow, BackgroundRunRow, NewBackground,
    PER_PROJECT_MAX as BACKGROUND_PER_PROJECT_MAX, RunEnd, Unwound,
};
pub use crew_background_watch::{
    NewWatchChange, WATCHES_PER_PROJECT_MAX, WatchChangeRow, WatchRaisedRow, WatchStateRow,
};
pub use crew_backtest::{
    BacktestLaneRow, BacktestResultRow, BacktestRunRow, BacktestState, LaneState,
    MOST_BUDGET_TOKENS, NewLane, ResultOutcome,
};
pub use crew_bus::{CrewBusEvent, CrewDelivery, FactWrite};
pub use crew_cancel::CancelStart;
pub use crew_capacity::{SampleBatch, SampledTask};
pub use crew_escape_checks::{CheckFinish, CheckProposal, EscapeCheckRecord};
pub use crew_escape_person::{EVENTS_PER_PROJECT_MAX, EscapeDecision};
pub use crew_escape_scan::{EscapesAdded, PossibleEscape};
pub use crew_escapes::{
    ESCAPES_PER_PROJECT_MAX, EVENTS_PER_ESCAPE_MAX, EscapeEventRecord, EscapeRecord,
    EscapeReportData, EscapeReportMerge, EscapeTally,
};
pub use crew_eval_samples::CrewEvalSample;
pub use crew_finding_dismissals::FindingDismissal;
#[cfg(test)]
pub(crate) use crew_flow::last_events_sql;
pub use crew_flow::{
    DELIVERY_WINDOW, LIVE_WORKERS_MAX, LiveWorker, MESSAGE_WINDOW, MemberTimes, SubagentThreadRow,
};
pub use crew_guard::ENTRIES_MAX as GUARD_ENTRIES_MAX;
pub use crew_head_proofs::{HeadProof, ProofOutcome};
pub use crew_lessons::{CrewLesson, EVIDENCE_MAX, LessonEvidence, NewCrewLesson, UNDO_SECS};
pub use crew_manual_checks::{ManualCheck, ManualCheckState, NOTE_MAX as MANUAL_CHECK_NOTE_MAX};
pub use crew_merge_forge::{ForgeMerge, ForgePhase, ForgeResolution, usable_pull_url};
pub use crew_merges::{MergeEntry, MergeRecord, MergeStateMove, OPEN_MERGE_STATES};
pub use crew_needs_you::{NeedsYouDismissal, NeedsYouTask};
pub use crew_oracle::{OracleRunRecord, StoredOracleCheck, StoredOracleSurvivor};
pub use crew_paused_starts::{PAUSED_STARTS_PER_PROJECT, PausedStartRow};
pub use crew_provenance::StoredHunk;
pub use crew_resume::ResumeOutcome;
pub(crate) use crew_resume::{Lane, lane};
pub use crew_review::{CrewFix, CrewReview, FindingRepro, StoredFinding};
pub(crate) use crew_review_controls::{ReviewConsent, ReviewControl};
pub(crate) use crew_review_publications::{Publication, PublicationState};
pub use crew_run_signatures::CrewRunSignature;
pub use crew_runs::CrewRun;
pub use crew_skill_proposals::{
    CrewSkillProposal, NewCrewSkillProposal, PROPOSAL_TEXT_MAX, ReadyLessonGroup,
    proposal_group_key,
};
pub use crew_solo_merges::{NewSoloMerge, SoloMergeRecord};
pub use crew_task_checks::{CrewTaskCheck, MAX_SAVED_CHECKS_PER_TASK, NewCrewTaskCheck};

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use orbyn_contracts::{
    AgUiEvent, AuditEvent, Project, Run, RunState, Thread, ThreadEvent, ThreadFamily,
    ThreadLifecycle, Worktree,
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::{CoreError, Result};
use crate::util::{new_id, now};

pub use approvals::{NewApproval, RememberRule};
pub use hub::EventHub;
pub use queue::{PullGuideWrite, WatchRow, WatchUpdate};
pub use runs::{Admission, CumulativeTokens, Recovery, RunUsageTotal};
pub(crate) use session_plan::receipt::SoloPlanStamp;
pub(crate) use session_plan::session_plan_prerequisites;
pub(crate) use setup::{NewSetup, SetupState};
use threads::thread_family_ids;
pub use threads::{LifecycleRules, LimitStop, TickReport, default_settings};
pub use usage_snapshots::StoredPeerUsageSnapshot;

const ACTIVE_STATES: &str = "('admitted', 'starting', 'running', 'awaiting_approval')";

pub struct Store {
    write: Mutex<Connection>,
    read: Mutex<Connection>,
    epoch: String,
    hub: EventHub,
    project_changes: tokio::sync::watch::Sender<u64>,
    /// Counts runs starting and ending, for what shows whether a run is active.
    run_changes: tokio::sync::watch::Sender<u64>,
    /// Counts local changes that queued an account field, to wake the sync worker.
    account_changes: tokio::sync::watch::Sender<u64>,
    upgrade: Option<orbyn_contracts::DatabaseUpgrade>,
    /// One lock per Crew task being cancelled, so two cancels of a task run one after the other.
    cancels: Mutex<std::collections::HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
}

/// One audit row. Rows are only ever inserted.
#[derive(Clone, Debug)]
pub struct AuditRecord {
    pub actor: String,
    pub action: String,
    pub target: String,
    pub decision: Option<orbyn_contracts::PolicyEffect>,
    pub source: String,
    pub thread_id: Option<String>,
    pub run_id: Option<String>,
    pub detail: Value,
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

/// Events read from the end of a thread when looking for one named event: a run reports its
/// tools near its start, so a recent run is found well inside this, and a lookup never
/// reads a whole thread's history.
const LATEST_EVENT_SCAN: i64 = 5000;

impl Store {
    /// Opens the database and applies migrations. `epoch` identifies this
    /// process as the owner of the runs it admits.
    pub fn open(path: &Path, epoch: impl Into<String>) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut write = connect(path)?;
        refuse_newer(&write)?;
        write.pragma_update(None, "journal_mode", "WAL")?;
        write.pragma_update(None, "synchronous", "NORMAL")?;
        let upgrade = migrate(&mut write)?;
        // A firing still `starting` belongs to a service that stopped mid-start.
        write.execute(
            "UPDATE task_runs SET status = 'interrupted' WHERE status = 'starting'",
            [],
        )?;
        // Synthetic Futures trials own no external processes. Never resume or pass a lost run.
        write.execute(
            "UPDATE crew_futures_experiments
             SET record = json_set(record, '$.status', 'inconclusive', '$.updatedAt', ?1,
                 '$.report', json_object('outcome','inconclusive','reason','Service restarted during replay.'))
             WHERE json_extract(record, '$.status') = 'running'",
            [now()],
        )?;
        let read = connect(path)?;
        Ok(Self {
            write: Mutex::new(write),
            read: Mutex::new(read),
            epoch: epoch.into(),
            hub: EventHub::default(),
            project_changes: tokio::sync::watch::channel(0).0,
            run_changes: tokio::sync::watch::channel(0).0,
            account_changes: tokio::sync::watch::channel(0).0,
            upgrade,
            cancels: Mutex::default(),
        })
    }

    /// Replaces the on-disk SQLite database at `db_path` with a freshly migrated
    /// empty database while keeping this `Store` usable in place.
    pub fn reset_in_place(&self, db_path: &Path) -> Result<()> {
        // Consistent lock order: write then read.
        let mut write = self.writer();
        let mut read = self.reader();
        // Release all OS file handles to the database, WAL and SHM files before
        // unlinking (required on Windows as well as clean on Unix).
        *write = Connection::open_in_memory()?;
        *read = Connection::open_in_memory()?;

        let reopened: Result<(Connection, Connection)> = (|| {
            for suffix in ["", "-wal", "-shm"] {
                let mut os = db_path.as_os_str().to_owned();
                os.push(suffix);
                let target = std::path::PathBuf::from(os);
                match std::fs::remove_file(&target) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }

            if let Some(parent) = db_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut fresh_write = connect(db_path)?;
            refuse_newer(&fresh_write)?;
            fresh_write.pragma_update(None, "journal_mode", "WAL")?;
            fresh_write.pragma_update(None, "synchronous", "NORMAL")?;
            let _ = migrate(&mut fresh_write)?;
            let fresh_read = connect(db_path)?;
            Ok((fresh_write, fresh_read))
        })();

        match reopened {
            Ok((fresh_write, fresh_read)) => {
                *write = fresh_write;
                *read = fresh_read;
            }
            Err(error) => {
                // Best-effort reopen so the live daemon does not stay wedged on unmigrated `:memory:` handles.
                if db_path.exists()
                    && let (Ok(restored_write), Ok(restored_read)) =
                        (connect(db_path), connect(db_path))
                {
                    *write = restored_write;
                    *read = restored_read;
                }
                return Err(error);
            }
        }
        drop(read);
        drop(write);

        self.cancels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        self.project_changes.send_modify(|n| *n += 1);
        self.run_changes.send_modify(|n| *n += 1);
        self.account_changes.send_modify(|n| *n += 1);
        Ok(())
    }

    /// The schema versions this start moved an existing database between, if it did.
    /// A new database is created, not upgraded, so it reports nothing.
    pub fn upgrade(&self) -> Option<orbyn_contracts::DatabaseUpgrade> {
        self.upgrade.clone()
    }

    /// Wakes on any run starting or ending.
    pub fn subscribe_run_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.run_changes.subscribe()
    }

    /// Passes `outcome` on, counting a run start or end when it succeeded.
    fn run_changed<T>(&self, outcome: Result<T>) -> Result<T> {
        if outcome.is_ok() {
            self.run_changes.send_modify(|count| *count += 1);
        }
        outcome
    }

    pub fn epoch(&self) -> &str {
        &self.epoch
    }

    pub fn hub(&self) -> &EventHub {
        &self.hub
    }

    fn writer(&self) -> MutexGuard<'_, Connection> {
        self.write
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn reader(&self) -> MutexGuard<'_, Connection> {
        self.read
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Runs `work` in an immediate transaction, then wakes followers for any
    /// event it appended. A failed transaction wakes nobody.
    fn commit<T>(
        &self,
        work: impl FnOnce(&Transaction<'_>, &mut Appended) -> Result<T>,
    ) -> Result<T> {
        let mut conn = self.writer();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut appended = Appended::default();
        let value = work(&tx, &mut appended)?;
        tx.commit()?;
        drop(conn);
        for (thread_id, seq) in appended.0 {
            self.hub.committed(&thread_id, seq);
        }
        Ok(value)
    }

    /// Registers a folder, untrusted, or returns the row it already has.
    pub fn add_project(&self, new: NewProject<'_>) -> Result<Project> {
        self.commit(|tx, _| {
            let existing = tx
                .query_row(
                    "SELECT * FROM projects WHERE path = ?1",
                    [new.path],
                    project_row,
                )
                .optional()?;
            if let Some(project) = existing {
                if !project.scratch || new.scratch {
                    return Ok(project);
                }
                if let Some(revived) = revive_removed(tx, &project, new.name)? {
                    return Ok(revived);
                }
                return Ok(project);
            }
            let project = Project {
                id: new_id(),
                name: new.name.to_owned(),
                path: new.path.to_owned(),
                // Orbyn made a scratch folder itself, so there is nothing to vouch for.
                trusted: new.scratch,
                is_git: new.is_git,
                created_at: now(),
                managed: new.managed,
                scratch: new.scratch,
                library: false,
                project_icon: None,
                favicon_path: None,
                metadata_revision: "0".into(),
            };
            tx.execute(
                "INSERT INTO projects (id, name, path, trusted, is_git, created_at, managed,
                    scratch)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    project.id,
                    project.name,
                    project.path,
                    project.trusted,
                    project.is_git,
                    project.created_at,
                    project.managed,
                    project.scratch
                ],
            )?;
            Ok(project)
        })
    }

    pub fn list_projects(&self) -> Result<Vec<Project>> {
        let conn = self.reader();
        let mut statement =
            conn.prepare("SELECT * FROM projects WHERE scratch = 0 ORDER BY created_at DESC")?;
        let rows = statement.query_map([], project_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// A project that is registered. A removed one is refused with `project_removed`,
    /// so nothing acts on it; `project_including_removed` reads it anyway.
    pub fn project(&self, id: &str) -> Result<Project> {
        let project = self.project_including_removed(id)?;
        let conn = self.reader();
        ensure_live(&conn, &project)?;
        Ok(project)
    }

    /// The row of a project even after its removal, which keeps its threads.
    pub fn project_including_removed(&self, id: &str) -> Result<Project> {
        self.reader()
            .query_row("SELECT * FROM projects WHERE id = ?1", [id], project_row)
            .optional()?
            .ok_or_else(|| CoreError::NotFound("project".into()))
    }

    /// Return the committed name and revision without a second, racing read.
    pub fn rename_project(&self, id: &str, name: &str) -> Result<Project> {
        self.commit(|tx, _| {
            let project = tx
                .query_row("SELECT * FROM projects WHERE id=?1", [id], project_row)
                .optional()?
                .ok_or_else(|| CoreError::NotFound("project".into()))?;
            ensure_live(tx, &project)?;
            let revision =
                crate::project::project_icon_override::revision(&project.metadata_revision)?
                    .checked_add(1)
                    .ok_or_else(|| {
                        CoreError::Invalid("Project metadata revision is exhausted.".into())
                    })?;
            tx.execute(
                "UPDATE projects SET name=?2, metadata_revision=?3 WHERE id=?1",
                params![id, name, revision],
            )?;
            Ok(tx.query_row("SELECT * FROM projects WHERE id=?1", [id], project_row)?)
        })
    }

    pub fn trust_project(&self, id: &str, actor: &str) -> Result<Project> {
        self.commit(|tx, _| {
            let project = tx
                .query_row("SELECT * FROM projects WHERE id = ?1", [id], project_row)
                .optional()?
                .ok_or_else(|| CoreError::NotFound("project".into()))?;
            ensure_live(tx, &project)?;
            insert_audit(
                tx,
                &AuditRecord {
                    actor: actor.to_owned(),
                    action: "project.trust".into(),
                    target: project.path,
                    decision: None,
                    source: "user".into(),
                    thread_id: None,
                    run_id: None,
                    detail: Value::Null,
                },
            )?;
            if !project.trusted {
                let revision =
                    crate::project::project_icon_override::revision(&project.metadata_revision)?
                        .checked_add(1)
                        .ok_or_else(|| {
                            CoreError::Invalid("Project metadata revision is exhausted.".into())
                        })?;
                tx.execute(
                    "UPDATE projects SET trusted=1, metadata_revision=?2 WHERE id=?1",
                    params![id, revision],
                )?;
            }
            Ok(tx.query_row("SELECT * FROM projects WHERE id = ?1", [id], project_row)?)
        })
    }

    /// Records that the project's folder is now a Git repository. The caller ran Git;
    /// this only changes the row, keeping its metadata revision current for clients.
    pub fn mark_project_git(&self, id: &str) -> Result<Project> {
        self.commit(|tx, _| {
            let project = tx
                .query_row("SELECT * FROM projects WHERE id = ?1", [id], project_row)
                .optional()?
                .ok_or_else(|| CoreError::NotFound("project".into()))?;
            ensure_live(tx, &project)?;
            if project.is_git {
                return Ok(project);
            }
            let revision =
                crate::project::project_icon_override::revision(&project.metadata_revision)?
                    .checked_add(1)
                    .ok_or_else(|| {
                        CoreError::Invalid("Project metadata revision is exhausted.".into())
                    })?;
            tx.execute(
                "UPDATE projects SET is_git=1, metadata_revision=?2 WHERE id=?1",
                params![id, revision],
            )?;
            Ok(tx.query_row("SELECT * FROM projects WHERE id=?1", [id], project_row)?)
        })
    }

    /// Every thread of a project, archived ones included.
    pub fn list_all_threads(&self, project_id: &str) -> Result<Vec<Thread>> {
        let mut threads = self.list_threads(Some(project_id), false)?;
        threads.extend(self.list_threads(Some(project_id), true)?);
        Ok(threads)
    }

    pub fn create_thread(&self, new: NewThread) -> Result<Thread> {
        let id = new_id();
        self.create_registered_thread(&id, new, None)
    }

    pub(crate) fn create_registered_thread(
        &self,
        id: &str,
        new: NewThread,
        setup: Option<&NewSetup>,
    ) -> Result<Thread> {
        self.create_registered_thread_with_mode(
            id,
            new,
            setup,
            orbyn_contracts::PermissionMode::Supervised,
        )
    }

    pub(crate) fn create_registered_thread_with_mode(
        &self,
        id: &str,
        new: NewThread,
        setup: Option<&NewSetup>,
        permission_mode: orbyn_contracts::PermissionMode,
    ) -> Result<Thread> {
        let stamp = now();
        let mode_wire = wire_name(permission_mode)?;
        let worktree = new.worktree.as_ref();
        self.commit(|tx, _| {
            // New threads open at the top of the active list.
            tx.execute(
                "INSERT INTO threads (id, project_id, title, engine, model, cwd,
                    worktree_path, worktree_branch, worktree_base, skill_profile,
                    created_at, updated_at, position, parent_thread_id, relation, scratch, permission_mode)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11,
                    (SELECT COALESCE(MIN(position), 0) - 1 FROM threads), ?12, ?13, ?14, ?15)",
                params![
                    id,
                    new.project_id,
                    new.title,
                    new.engine,
                    new.model,
                    new.cwd,
                    worktree.map(|w| &w.path),
                    worktree.map(|w| &w.branch),
                    worktree.map(|w| &w.base),
                    new.skill_profile,
                    stamp,
                    new.parent_thread_id,
                    new.relation,
                    new.scratch,
                    mode_wire,
                ],
            )?;
            if let Some(setup) = setup {
                setup::insert(tx, id, &self.epoch, setup)?;
            }
            Ok(())
        })?;
        self.thread(id)
    }

    pub fn set_thread_parent_run(&self, thread_id: &str, parent_run_id: &str) -> Result<()> {
        self.commit(|tx, _| {
            tx.execute(
                "UPDATE threads SET parent_run_id = ?2 WHERE id = ?1",
                params![thread_id, parent_run_id],
            )?;
            Ok(())
        })
    }

    /// Points a thread with no runs at another folder. A scratch project nobody
    /// uses any more goes; its folder stays.
    pub fn move_thread(&self, id: &str, target: &Project) -> Result<Thread> {
        self.commit(|tx, _| {
            let removed: Option<String> = tx
                .query_row(
                    "SELECT removed_project_name FROM threads WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            if let Some(name) = removed {
                return Err(CoreError::ProjectRemoved(name));
            }
            let runs: i64 = tx.query_row(
                "SELECT COUNT(*) FROM runs WHERE thread_id = ?1",
                [id],
                |row| row.get(0),
            )?;
            if runs > 0 {
                return Err(CoreError::Invalid(
                    "A thread can change project only before its first message.".into(),
                ));
            }
            session_plan::detach_for_move(tx, id, &target.id)?;
            tx.execute(
                "DELETE FROM step_watches WHERE thread_id = ?1 AND project_id <> ?2",
                params![id, target.id],
            )?;
            let moved = tx.execute(
                "UPDATE threads SET project_id = ?2, cwd = ?3, scratch = ?4,
                    worktree_path = NULL, worktree_branch = NULL, worktree_base = NULL
                 WHERE id = ?1",
                params![id, target.id, target.path, target.scratch],
            )?;
            if moved == 0 {
                return Err(CoreError::NotFound("thread".into()));
            }
            tx.execute("DELETE FROM thread_setup WHERE thread_id = ?1", [id])?;
            prune_scratch(tx)
        })?;
        self.thread(id)
    }

    /// Makes a scratch folder an ordinary project for every thread in it.
    pub fn adopt_scratch(&self, project_id: &str, name: &str) -> Result<Project> {
        self.commit(|tx, _| {
            let project = tx
                .query_row(
                    "SELECT * FROM projects WHERE id=?1",
                    [project_id],
                    project_row,
                )
                .optional()?
                .ok_or_else(|| CoreError::NotFound("project".into()))?;
            let revision =
                crate::project::project_icon_override::revision(&project.metadata_revision)?
                    .checked_add(1)
                    .ok_or_else(|| {
                        CoreError::Invalid("Project metadata revision is exhausted.".into())
                    })?;
            tx.execute(
                "UPDATE projects SET scratch = 0, name = ?2, metadata_revision = ?3 WHERE id = ?1",
                params![project_id, name, revision],
            )?;
            tx.execute(
                "UPDATE threads SET scratch = 0 WHERE project_id = ?1",
                [project_id],
            )?;
            Ok(tx.query_row(
                "SELECT * FROM projects WHERE id=?1",
                [project_id],
                project_row,
            )?)
        })
    }

    pub fn thread(&self, id: &str) -> Result<Thread> {
        let conn = self.reader();
        let thread = conn
            .query_row("SELECT * FROM threads WHERE id = ?1", [id], thread_row)
            .optional()?
            .ok_or_else(|| CoreError::NotFound("thread".into()))?;
        with_run_state(&conn, thread)
    }

    /// The thread's whole family: the topmost thread and everything below it. The
    /// stored edge is `parent_thread_id` (a fork, a side chat and a subagent each set
    /// it, and `relation` names which), so any member asks for the same tree.
    /// Archived, settled and snoozed members stay, because the family is the tree the
    /// store holds and not a view of it.
    pub fn thread_family(&self, id: &str) -> Result<ThreadFamily> {
        let conn = self.reader();
        let mut root = id.to_owned();
        let mut walked = std::collections::BTreeSet::new();
        // Walk to the top. A thread that changed parent in a way that made a loop
        // would otherwise never end here.
        loop {
            if !walked.insert(root.clone()) {
                return Err(CoreError::Invalid(
                    "A thread cannot be its own ancestor.".into(),
                ));
            }
            let parent: Option<Option<String>> = conn
                .query_row(
                    "SELECT parent_thread_id FROM threads WHERE id = ?1",
                    [&root],
                    |row| row.get(0),
                )
                .optional()?;
            match parent {
                None => return Err(CoreError::NotFound("thread".into())),
                Some(Some(parent)) => root = parent,
                Some(None) => break,
            }
        }
        let mut threads = Vec::new();
        for member in thread_family_ids(&conn, &root)? {
            let thread =
                conn.query_row("SELECT * FROM threads WHERE id = ?1", [&member], thread_row)?;
            threads.push(with_run_state(&conn, thread)?);
        }
        Ok(ThreadFamily {
            thread_id: id.to_owned(),
            root_thread_id: root,
            threads,
        })
    }

    /// Live threads, or archived ones, pinned first and then by saved position.
    pub fn list_threads(&self, project_id: Option<&str>, archived: bool) -> Result<Vec<Thread>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT * FROM threads
             WHERE (?1 IS NULL OR project_id = ?1) AND (archived_at IS NOT NULL) = ?2
             ORDER BY pinned_at IS NULL, position, created_at DESC",
        )?;
        let threads = statement
            .query_map(params![project_id, archived], thread_row)?
            .collect::<Result<Vec<_>, _>>()?;
        threads
            .into_iter()
            .map(|thread| with_run_state(&conn, thread))
            .collect()
    }

    /// Threads of one project that linked a pull request number, most recently changed
    /// first. A link names its repository, and the project's own repository is the
    /// project, so another repository's number never matches.
    pub fn threads_linked_to_pull(&self, project_id: &str, number: u64) -> Result<Vec<Thread>> {
        self.threads_linked_to_repo_pull(project_id, project_id, number)
    }

    /// The same for one repository of the project: `repo_id` is the project's own id for its primary repository.
    pub fn threads_linked_to_repo_pull(
        &self,
        project_id: &str,
        repo_id: &str,
        number: u64,
    ) -> Result<Vec<Thread>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT threads.* FROM threads
             JOIN thread_pull_requests ON thread_pull_requests.thread_id = threads.id
             WHERE threads.project_id = ?1 AND thread_pull_requests.repo_id = ?2
               AND thread_pull_requests.number = ?3
             ORDER BY threads.updated_at DESC, threads.created_at DESC",
        )?;
        let threads = statement
            .query_map(params![project_id, repo_id, number as i64], thread_row)?
            .collect::<Result<Vec<_>, _>>()?;
        threads
            .into_iter()
            .map(|thread| with_run_state(&conn, thread))
            .collect()
    }

    /// The live thread in a trusted project that changed last, where a web link from
    /// another app opens.
    pub fn latest_trusted_thread(&self) -> Result<Option<Thread>> {
        let conn = self.reader();
        let thread = conn
            .query_row(
                "SELECT threads.* FROM threads JOIN projects ON projects.id = threads.project_id
                 WHERE threads.archived_at IS NULL AND projects.trusted
                 ORDER BY threads.updated_at DESC, threads.created_at DESC LIMIT 1",
                [],
                thread_row,
            )
            .optional()?;
        thread
            .map(|thread| with_run_state(&conn, thread))
            .transpose()
    }

    /// Deletes a thread with its descendants and their logs. Refused while any
    /// of them has a run, because that owner still has effects in flight. Audit
    /// rows outlive the threads. Returns every deleted id.
    pub fn delete_thread(&self, id: &str, actor: &str) -> Result<Vec<String>> {
        let deleted = self.commit(|tx, _| delete_thread_in(tx, id, actor))?;
        for member in &deleted {
            self.hub.remove(member);
        }
        Ok(deleted)
    }

    /// Events after `after` in `seq` order.
    pub fn events_after(
        &self,
        thread_id: &str,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ThreadEvent>> {
        let conn = self.reader();
        let mut statement = conn.prepare_cached(
            "SELECT thread_id, seq, run_id, ts, event FROM thread_events
             WHERE thread_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3",
        )?;
        let rows = statement.query_map(params![thread_id, after, limit], event_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The newest custom event called `name`, with its time, for one thread or, with
    /// `thread_id` unset, across the most recently active ones. `engine` narrows it to
    /// events whose value names that engine. Each thread is read from its newest event
    /// backwards, so the first match ends the walk, and a lookup across threads is bounded
    /// to the last 50 that moved rather than scanning every event ever stored.
    pub fn latest_custom_event(
        &self,
        thread_id: Option<&str>,
        name: &str,
        engine: Option<&str>,
    ) -> Result<Option<(String, serde_json::Value)>> {
        let conn = self.reader();
        let threads: Vec<String> = match thread_id {
            Some(id) => vec![id.to_owned()],
            None => {
                let mut recent = conn
                    .prepare_cached("SELECT id FROM threads ORDER BY updated_at DESC LIMIT 50")?;
                let ids = recent.query_map([], |row| row.get(0))?;
                ids.collect::<Result<_, _>>()?
            }
        };
        let mut newest: Option<(String, serde_json::Value)> = None;
        for id in threads {
            let row: Option<(String, String)> = conn
                .query_row(
                    "SELECT ts, event FROM (
                         SELECT ts, event, seq FROM thread_events
                         WHERE thread_id = ?1 ORDER BY seq DESC LIMIT ?4)
                     WHERE json_extract(event, '$.name') = ?2
                       AND (?3 IS NULL OR json_extract(event, '$.value.engine') = ?3)
                     ORDER BY seq DESC LIMIT 1",
                    params![id, name, engine, LATEST_EVENT_SCAN],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((ts, text)) = row else {
                continue;
            };
            let Some(value) = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|event| event.get("value").cloned())
            else {
                continue;
            };
            if newest.as_ref().is_none_or(|(at, _)| ts > *at) {
                newest = Some((ts, value));
            }
        }
        Ok(newest)
    }

    pub fn latest_seq(&self, thread_id: &str) -> Result<i64> {
        Ok(self.reader().query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM thread_events WHERE thread_id = ?1",
            [thread_id],
            |row| row.get(0),
        )?)
    }

    pub fn append_audit(&self, record: &AuditRecord) -> Result<i64> {
        self.commit(|tx, _| insert_audit(tx, record))
    }

    pub fn list_audit(&self, thread_id: Option<&str>, limit: u32) -> Result<Vec<AuditEvent>> {
        let conn = self.reader();
        let mut statement = conn.prepare(
            "SELECT id, ts, actor, action, target, decision, source, thread_id, run_id, detail
             FROM audit_events WHERE (?1 IS NULL OR thread_id = ?1)
             ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![thread_id, limit.min(1000)], audit_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

/// Events appended in the current transaction, published after commit.
#[derive(Default)]
struct Appended(Vec<(String, i64)>);

fn connect(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.create_scalar_function(
        "orbyn_escape_writer_version",
        0,
        rusqlite::functions::FunctionFlags::SQLITE_UTF8
            | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC
            | rusqlite::functions::FunctionFlags::SQLITE_INNOCUOUS,
        |_| Ok(crew_escape_retention::WRITER_VERSION),
    )?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(conn)
}

fn refuse_newer(conn: &Connection) -> Result<()> {
    let has_table: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'schema_migrations')",
        [],
        |row| row.get(0),
    )?;
    if !has_table {
        return Ok(());
    }
    let found: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?;
    let supported = migrations::MIGRATIONS
        .last()
        .map_or(0, |(version, _)| *version);
    if found > supported {
        return Err(CoreError::DatabaseTooNew { found, supported });
    }
    Ok(())
}

/// `Store::delete_thread` inside the caller's transaction, so a larger change can delete a thread in the same commit. Keeps the
/// active-run check and the audit row. The caller removes each returned id from the hub after the commit.
pub(crate) fn delete_thread_in(tx: &Transaction<'_>, id: &str, actor: &str) -> Result<Vec<String>> {
    let family = thread_family_ids(tx, id)?;
    for member in &family {
        let active: i64 = tx.query_row(
            &format!(
                "SELECT COUNT(*) FROM runs WHERE thread_id = ?1
                 AND state IN {ACTIVE_STATES}"
            ),
            [member],
            |row| row.get(0),
        )?;
        if active > 0 {
            return Err(CoreError::ThreadBusy);
        }
    }
    insert_audit(
        tx,
        &AuditRecord {
            actor: actor.to_owned(),
            action: "thread.delete".into(),
            target: id.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: Some(id.to_owned()),
            run_id: None,
            detail: serde_json::json!({ "family": family }),
        },
    )?;
    for member in &family {
        device_grants::delete_thread_grants(tx, member)?;
        tx.execute(
            "DELETE FROM settings WHERE key = ?1",
            [format!("crew_thread_mode:{member}")],
        )?;
    }
    let deleted = tx.execute("DELETE FROM threads WHERE id = ?1", [id])?;
    if deleted == 0 {
        return Err(CoreError::NotFound("thread".into()));
    }
    profiles::forget_applications(tx, &family)?;
    prune_scratch(tx)?;
    Ok(family)
}

/// Forgets scratch projects with no thread left. The folders stay on disk.
fn prune_scratch(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(
        "DELETE FROM projects WHERE scratch = 1
         AND id NOT IN (SELECT project_id FROM threads)",
        [],
    )?;
    Ok(())
}

/// Applies every missing migration and reports an upgrade of an existing database:
/// the highest version it held before and after. A database with no recorded
/// version, which this start creates, is not an upgrade.
fn migrate(conn: &mut Connection) -> Result<Option<orbyn_contracts::DatabaseUpgrade>> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        )",
    )?;
    let version = |conn: &Connection| -> Result<i64> {
        Ok(conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?)
    };
    let before = version(conn)?;
    // Never publish a partial replacement of the preview numbering. Every
    // migration outside this collision window keeps its own transaction.
    for group in migrations::MIGRATIONS.chunk_by(|(left, _), (right, _)| {
        plan_preview_upgrade::WINDOW.contains(left) && plan_preview_upgrade::WINDOW.contains(right)
    }) {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (version, sql) in group {
            if version == plan_preview_upgrade::WINDOW.start() {
                plan_preview_upgrade::align(&tx)?;
            }
            let applied: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM schema_migrations WHERE version = ?1)",
                [version],
                |row| row.get(0),
            )?;
            if !applied {
                tx.execute_batch(sql)?;
                tx.execute(
                    "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
                    params![version, now()],
                )?;
            }
        }
        tx.commit()?;
    }
    let after = version(conn)?;
    Ok(
        (before > 0 && after > before).then_some(orbyn_contracts::DatabaseUpgrade {
            from: before,
            to: after,
        }),
    )
}

fn with_run_state(conn: &Connection, mut thread: Thread) -> Result<Thread> {
    let latest: Option<Run> = conn
        .query_row(
            "SELECT id, thread_id, state, error, started_at, ended_at FROM runs
             WHERE thread_id = ?1 ORDER BY started_at DESC, id DESC LIMIT 1",
            [&thread.id],
            run_row,
        )
        .optional()?;
    if let Some(run) = latest {
        thread.last_run_state = Some(run.state);
        if !run.state.is_terminal() {
            thread.active_run = Some(run);
        }
    }
    if let Some(lifecycle) = thread.lifecycle.as_mut() {
        lifecycle.watching = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM pull_watches WHERE thread_id = ?1)
                OR EXISTS (SELECT 1 FROM issue_watches WHERE thread_id = ?1)",
            [&thread.id],
            |row| row.get(0),
        )?;
    }
    thread.profile_application = profiles::read_application(conn, "thread", &thread.id)?;
    Ok(thread)
}

fn insert_event(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    thread_id: &str,
    run_id: Option<&str>,
    event: &AgUiEvent,
) -> Result<ThreadEvent> {
    let seq: i64 = tx.query_row(
        "UPDATE threads SET next_seq = next_seq + 1, updated_at = ?2 WHERE id = ?1
         RETURNING next_seq - 1",
        params![thread_id, now()],
        |row| row.get(0),
    )?;
    let record = ThreadEvent {
        seq,
        thread_id: thread_id.to_owned(),
        run_id: run_id.map(str::to_owned),
        ts: now(),
        event: event.clone(),
    };
    tx.execute(
        "INSERT INTO thread_events (thread_id, seq, run_id, ts, event)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            record.thread_id,
            record.seq,
            record.run_id,
            record.ts,
            serde_json::to_string(event)?
        ],
    )?;
    match event {
        AgUiEvent::TextMessageStart { message_id, role } => {
            index_message(tx, &record, message_id, role, "")?;
        }
        AgUiEvent::TextMessageContent { message_id, delta } => {
            index_message(tx, &record, message_id, "assistant", delta)?;
        }
        _ => {}
    }
    appended.0.push((thread_id.to_owned(), seq));
    Ok(record)
}

/// Keeps the whole text of a message beside the log, for search.
fn index_message(
    tx: &Transaction<'_>,
    record: &ThreadEvent,
    message_id: &str,
    role: &str,
    text: &str,
) -> Result<()> {
    tx.execute(
        "INSERT INTO thread_messages (thread_id, run_key, message_id, seq, role, ts, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (thread_id, run_key, message_id)
         DO UPDATE SET text = text || excluded.text",
        params![
            record.thread_id,
            record.run_id.as_deref().unwrap_or(""),
            message_id,
            record.seq,
            role,
            record.ts,
            text
        ],
    )?;
    Ok(())
}

fn insert_audit(tx: &Transaction<'_>, record: &AuditRecord) -> Result<i64> {
    tx.execute(
        "INSERT INTO audit_events
            (ts, actor, action, target, decision, source, thread_id, run_id, detail)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            now(),
            record.actor,
            record.action,
            record.target,
            record.decision.map(wire_name).transpose()?,
            record.source,
            record.thread_id,
            record.run_id,
            serde_json::to_string(&record.detail)?,
        ],
    )?;
    Ok(tx.last_insert_rowid())
}

/// The serde name of a unit enum, which is also its stored form.
fn wire_name<T: Serialize>(value: T) -> Result<String> {
    match serde_json::to_value(value)? {
        Value::String(name) => Ok(name),
        other => Err(CoreError::Internal(format!("not a unit enum: {other}"))),
    }
}

fn parse_wire<T: DeserializeOwned>(index: usize, text: String) -> rusqlite::Result<T> {
    serde_json::from_value(Value::String(text)).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn parse_json<T: DeserializeOwned>(index: usize, text: &str) -> rusqlite::Result<T> {
    serde_json::from_str(text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn project_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    let stored_icon: Option<String> = row.get("project_icon")?;
    let project_icon = stored_icon
        .as_deref()
        .map(crate::project::project_icon_override::read_stored)
        .transpose()
        .map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?
        .flatten();
    Ok(Project {
        id: row.get("id")?,
        name: row.get("name")?,
        path: row.get("path")?,
        trusted: row.get("trusted")?,
        is_git: row.get("is_git")?,
        created_at: row.get("created_at")?,
        managed: row.get("managed")?,
        scratch: row.get("scratch")?,
        library: false,
        project_icon,
        favicon_path: row.get("favicon_path")?,
        metadata_revision: row.get::<_, i64>("metadata_revision")?.to_string(),
    })
}

fn thread_row(row: &Row<'_>) -> rusqlite::Result<Thread> {
    let path: Option<String> = row.get("worktree_path")?;
    let branch: Option<String> = row.get("worktree_branch")?;
    let base: Option<String> = row.get("worktree_base")?;
    let worktree = match (path, branch, base) {
        (Some(path), Some(branch), Some(base)) => Some(Worktree { path, branch, base }),
        _ => None,
    };
    Ok(Thread {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        title: row.get("title")?,
        engine: row.get("engine")?,
        model: row.get("model")?,
        effort: row.get("effort")?,
        options: parse_json(0, &row.get::<_, String>("options")?)?,
        goal: row
            .get::<_, Option<String>>("goal")?
            .and_then(|text| serde_json::from_str(&text).ok()),
        scratch: row.get("scratch")?,
        project_removed: row
            .get::<_, Option<String>>("removed_project_name")?
            .is_some(),
        removed_project_name: row.get("removed_project_name")?,
        source: row.get("source")?,
        imported_at: row.get("imported_at")?,
        profile_application: None,
        cwd: row.get("cwd")?,
        worktree,
        skill_profile: row.get("skill_profile")?,
        active_run: None,
        last_run_state: None,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        lifecycle: Some(ThreadLifecycle {
            pinned_at: row.get("pinned_at")?,
            archived_at: row.get("archived_at")?,
            settled_at: row.get("settled_at")?,
            snoozed_until: row.get("snoozed_until")?,
            unread: row.get("unread")?,
            auto_settle: row.get("auto_settle")?,
            position: row.get("position")?,
            parent_thread_id: row.get("parent_thread_id")?,
            relation: row.get("relation")?,
            permission_mode: parse_wire(0, row.get("permission_mode")?)?,
            woke_at: row.get("woke_at")?,
            limit: limit_row(row)?,
            visited_at: row.get("visited_at")?,
            watching: false,
        }),
    })
}

/// Hides a project and archives its threads under its name. The caller audits.
fn tombstone_project(
    tx: &Transaction<'_>,
    appended: &mut Appended,
    project: &Project,
) -> Result<Vec<String>> {
    // Checked here, in the transaction, so a run cannot start between a caller's
    // look and this write.
    let busy: bool = tx.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM runs JOIN threads ON threads.id = runs.thread_id
             WHERE threads.project_id = ?1 AND runs.state IN {ACTIVE_STATES})"
        ),
        [&project.id],
        |row| row.get(0),
    )?;
    if busy {
        return Err(CoreError::ThreadBusy);
    }
    let stamp = now();
    let ids = project_thread_ids(tx, &project.id)?;
    for table in [
        "pull_guides",
        "project_image_history",
        "project_preferences",
        "pull_files_viewed",
    ] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE project_id = ?1"),
            [&project.id],
        )?;
    }
    for thread in &ids {
        tx.execute("DELETE FROM pull_watches WHERE thread_id = ?1", [thread])?;
        tx.execute("DELETE FROM step_watches WHERE thread_id = ?1", [thread])?;
        tx.execute("DELETE FROM issue_watches WHERE thread_id = ?1", [thread])?;
        device_grants::delete_thread_grants(tx, thread)?;
        threads::clear_limit(tx, thread)?;
        tx.execute(
            "UPDATE threads SET removed_project_name = ?2, pinned_at = NULL,
                archived_at = COALESCE(archived_at, ?3) WHERE id = ?1",
            params![thread, project.name, stamp],
        )?;
        threads::notify(tx, appended, thread, "archive")?;
    }
    pause_project_tasks(tx, &project.id)?;
    tx.execute(
        "UPDATE projects SET removed_at = ?2, scratch = 1, trusted = 0 WHERE id = ?1",
        params![project.id, stamp],
    )?;
    Ok(ids)
}

/// Pauses every scheduled task of a project that is being removed, so none fires.
fn pause_project_tasks(tx: &Transaction<'_>, project_id: &str) -> Result<()> {
    let mut statement = tx.prepare("SELECT id, task FROM scheduled_tasks")?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(statement);
    for (id, text) in rows {
        let mut task: orbyn_contracts::ScheduledTask = serde_json::from_str(&text)?;
        if task.project_id != project_id {
            continue;
        }
        task.enabled = false;
        task.next_run_at = None;
        "paused: the project was removed".clone_into(&mut task.last_status);
        tx.execute(
            "UPDATE scheduled_tasks SET task = ?2, next_run_at = NULL WHERE id = ?1",
            params![id, serde_json::to_string(&task)?],
        )?;
    }
    Ok(())
}

/// Refuses a removed project. Works on a connection or a transaction.
fn ensure_live(conn: &Connection, project: &Project) -> Result<()> {
    let removed: Option<String> = conn.query_row(
        "SELECT removed_at FROM projects WHERE id = ?1",
        [&project.id],
        |row| row.get(0),
    )?;
    if removed.is_some() {
        return Err(CoreError::ProjectRemoved(project.name.clone()));
    }
    Ok(())
}

fn project_thread_ids(tx: &Transaction<'_>, project_id: &str) -> Result<Vec<String>> {
    let mut statement = tx.prepare("SELECT id FROM threads WHERE project_id = ?1")?;
    let ids = statement
        .query_map([project_id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(ids)
}

/// A removed project's row, shown again because its folder was added back. It comes
/// back untrusted, and its threads stay archived with their project known again.
fn revive_removed(tx: &Transaction<'_>, row: &Project, name: &str) -> Result<Option<Project>> {
    let removed: Option<String> = tx.query_row(
        "SELECT removed_at FROM projects WHERE id = ?1",
        [&row.id],
        |r| r.get(0),
    )?;
    if removed.is_none() {
        return Ok(None);
    }
    tx.execute(
        "UPDATE projects SET removed_at = NULL, scratch = 0, trusted = 0, name = ?2
         WHERE id = ?1",
        params![row.id, name],
    )?;
    tx.execute(
        "UPDATE threads SET removed_project_name = NULL WHERE project_id = ?1",
        [&row.id],
    )?;
    Ok(Some(tx.query_row(
        "SELECT * FROM projects WHERE id = ?1",
        [&row.id],
        project_row,
    )?))
}

fn limit_row(row: &Row<'_>) -> rusqlite::Result<Option<orbyn_contracts::ThreadLimit>> {
    let Some(message) = row.get::<_, Option<String>>("limit_message")? else {
        return Ok(None);
    };
    Ok(Some(orbyn_contracts::ThreadLimit {
        message,
        stopped_at: row
            .get::<_, Option<String>>("limit_stopped_at")?
            .unwrap_or_default(),
        resets_at: row.get("limit_resets_at")?,
        resume_at: row.get("limit_resume_at")?,
    }))
}

pub(super) fn run_row(row: &Row<'_>) -> rusqlite::Result<Run> {
    let state: RunState = parse_wire(2, row.get("state")?)?;
    Ok(Run {
        id: row.get("id")?,
        thread_id: row.get("thread_id")?,
        state,
        error: row.get("error")?,
        started_at: row.get("started_at")?,
        ended_at: row.get("ended_at")?,
    })
}

fn event_row(row: &Row<'_>) -> rusqlite::Result<ThreadEvent> {
    let text: String = row.get("event")?;
    Ok(ThreadEvent {
        seq: row.get("seq")?,
        thread_id: row.get("thread_id")?,
        run_id: row.get("run_id")?,
        ts: row.get("ts")?,
        event: parse_json(4, &text)?,
    })
}

fn audit_row(row: &Row<'_>) -> rusqlite::Result<AuditEvent> {
    let decision: Option<String> = row.get("decision")?;
    let detail: String = row.get("detail")?;
    Ok(AuditEvent {
        id: row.get("id")?,
        ts: row.get("ts")?,
        actor: row.get("actor")?,
        action: row.get("action")?,
        target: row.get("target")?,
        decision: decision.map(|text| parse_wire(5, text)).transpose()?,
        source: row.get("source")?,
        thread_id: row.get("thread_id")?,
        run_id: row.get("run_id")?,
        detail: parse_json(9, &detail)?,
    })
}
