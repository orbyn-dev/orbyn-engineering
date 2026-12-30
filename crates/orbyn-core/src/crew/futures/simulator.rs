use std::path::{Path, PathBuf};

use orbyn_contracts::{AutopilotMode, PermissionMode, ProfileTier};
use orbyn_crew::futures::simulator::{
    ProfileVersion, SimOperation, SimScenario, SimulationReport, StepOutcome, StorageFaultMode,
    minimize_divergence, simulate_and_compare,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::{NewProject, ProfileSettings, Store};
use crate::util::{canonicalize, new_id};

const CHOICE_KEY: &str = "rehearsal.profile_choice";
const MAX_VER_SQL: &str = "SELECT COALESCE(MAX(version), 0) FROM schema_migrations";
const GET_SQL: &str = "SELECT value FROM settings WHERE key = ?1";
const SET_SQL: &str = "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value";
const NEWER_SQL: &str = "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, 'newer')";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisposableProfileRehearsalRequest {
    pub source_revision: String,
    pub scenario: SimScenario,
    pub fault_mode: StorageFaultMode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DurableStepRecord {
    pub step_index: usize,
    pub outcome: StepOutcome,
    pub durable_choice: Option<String>,
    pub schema_version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisposableProfileRehearsalReport {
    pub source_revision: String,
    pub simulation: SimulationReport,
    pub minimized_scenario: Option<SimScenario>,
    pub durable_steps: Vec<DurableStepRecord>,
    pub final_durable_choice: Option<String>,
    pub final_schema_version: i64,
    pub downgrade_refused_fail_closed: bool,
    pub cancelled: bool,
    pub disposable_db_path: PathBuf,
}

impl DisposableProfileRehearsalReport {
    /// Returns `true` when `current_revision` differs from `source_revision`.
    pub fn is_stale_for_revision(&self, current_revision: &str) -> bool {
        current_revision != self.source_revision
    }
}

fn temp_rehearsal_path() -> PathBuf {
    std::env::temp_dir().join(format!("orbyn-rehearsal-{}", new_id()))
}

fn is_cancelled(cancel: &mut watch::Receiver<bool>) -> bool {
    *cancel.borrow_and_update() || cancel.has_changed().is_err()
}

/// Unique temporary directory for disposable rehearsal databases, removed on drop.
pub struct TempRehearsalDir(PathBuf);

impl TempRehearsalDir {
    pub fn new() -> Result<Self> {
        let p = temp_rehearsal_path();
        let builder = &mut std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&p)?;
        Ok(Self(canonicalize(&p).unwrap_or(p)))
    }
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRehearsalDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct RehearsalDb {
    // Declare `store` before `dir` so SQLite handles close before directory removal.
    store: Option<Store>,
    dir: TempRehearsalDir,
    ver: Option<ProfileVersion>,
    rev: u64,
    ms: (u64, u64),
    off: Option<String>,
    refused: bool,
}

impl RehearsalDb {
    fn new() -> Result<Self> {
        let dir = TempRehearsalDir::new()?;
        Ok(Self {
            store: None,
            dir,
            ver: None,
            rev: 0,
            ms: (0, 0),
            off: None,
            refused: false,
        })
    }
    fn db(&self) -> PathBuf {
        self.dir.path().join("rehearsal.sqlite3")
    }
    fn store(&mut self) -> Result<&Store> {
        if self.store.is_none() {
            self.store = Some(Store::open(&self.db(), "rehearsal")?);
        }
        Ok(self.store.as_ref().expect("store"))
    }
    fn seed(&mut self, ver: ProfileVersion, choice: &str) -> Result<StepOutcome> {
        let p = self.dir.path().to_string_lossy().into_owned();
        let np = NewProject {
            path: &p,
            name: "rehearsal",
            is_git: false,
            managed: false,
            scratch: true,
        };
        let cfg = ProfileSettings {
            name: format!("r-{}", new_id()),
            description: choice.into(),
            engine: None,
            model_tier: ProfileTier::Builder,
            permission_mode: PermissionMode::Supervised,
            autopilot_mode: AutopilotMode::Off,
        };
        let s = self.store()?;
        s.add_project(np)?;
        s.create_execution_profile(&cfg)?;
        (self.ver, self.off) = (Some(ver), None);
        self.write_choice(choice, 1)
    }
    fn write_choice(&mut self, choice: &str, rev: u64) -> Result<StepOutcome> {
        self.store()?.set_setting(CHOICE_KEY, choice)?;
        (self.rev, self.ms.1) = (rev, self.ms.0);
        Ok(StepOutcome::Applied)
    }
    fn bump(&mut self, choice: &str) -> Result<StepOutcome> {
        self.write_choice(choice, self.rev.saturating_add(1))
    }
    fn interrupt_tx(&mut self, pending: &str) -> Result<StepOutcome> {
        self.store = None;
        let mut c = Connection::open(self.db())?;
        let tx = c.transaction()?;
        tx.execute(SET_SQL, params![CHOICE_KEY, pending])?;
        tx.execute("UPDATE profiles SET description = ?1", [pending])?;
        tx.rollback()?;
        drop(c);
        self.store()?;
        Ok(StepOutcome::RolledBackInterrupt)
    }
    fn reopen(&mut self, up: bool, v: ProfileVersion) -> Result<StepOutcome> {
        if !self.ver.expect("v").supports_reader(v) {
            return self.verify_downgrade_refused();
        }
        self.store = None;
        self.store()?;
        if up {
            self.ver = Some(v);
        }
        Ok(StepOutcome::Applied)
    }
    fn probe(c: &Connection) -> Result<(i64, Option<String>)> {
        let v: i64 = c.query_row(MAX_VER_SQL, [], |r| r.get(0))?;
        let ch = c.query_row(GET_SQL, [CHOICE_KEY], |r| r.get(0));
        Ok((v, ch.optional()?))
    }
    fn verify_downgrade_refused(&mut self) -> Result<StepOutcome> {
        self.store = None;
        let db = self.db();
        let c = Connection::open(&db)?;
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        let latest = Self::probe(&c)?.0;
        drop(c);
        let name = format!("downgrade-probe-{}.sqlite3", new_id());
        let probe = self.dir.path().join(name);
        std::fs::copy(&db, &probe)?;
        let newer = latest.saturating_add(1);
        let pc = Connection::open(&probe)?;
        pc.execute(NEWER_SQL, [newer])?;
        let before = Self::probe(&pc)?;
        drop(pc);
        let res = Store::open(&probe, "rehearsal-older");
        if !matches!(res, Err(CoreError::DatabaseTooNew { found, supported }) if found == newer && supported == latest)
        {
            return Err(CoreError::Internal("downgrade not refused".into()));
        }
        let ro = OpenFlags::SQLITE_OPEN_READ_ONLY;
        let after = Self::probe(&Connection::open_with_flags(&probe, ro)?)?;
        let _ = std::fs::remove_file(&probe);
        if before != after {
            return Err(CoreError::Internal("downgrade modified db".into()));
        }
        self.store()?;
        self.refused = true;
        Ok(StepOutcome::RefusedDowngrade)
    }
    fn step(mut self, step_index: usize, op: SimOperation) -> (Self, Result<DurableStepRecord>) {
        let res = self.step_inner(step_index, &op);
        (self, res)
    }
    fn step_inner(&mut self, step_index: usize, op: &SimOperation) -> Result<DurableStepRecord> {
        use {SimOperation::*, StepOutcome::*};
        let outcome = match op {
            AdvanceClock { delta_ms } => {
                self.ms.0 = self.ms.0.saturating_add(*delta_ms);
                Applied
            }
            SeedProfile { version, choice } => self.seed(*version, choice)?,
            _ if self.ver.is_none() => NoOp,
            Upgrade { to_version: v } => self.reopen(true, *v)?,
            Reopen { as_version: v } => self.reopen(false, *v)?,
            SaveChoice { generation, .. } if *generation <= self.rev => RefusedStaleGeneration,
            SaveChoice { choice, generation } => self.write_choice(choice, *generation)?,
            InterruptWrite { pending_choice } => self.interrupt_tx(pending_choice)?,
            DelayedRead { read_at_ms, .. } if *read_at_ms >= self.ms.1 => NoOp,
            DelayedRead { .. } => IgnoredStaleRead,
            ConcurrentWrite { choice_b, .. } => self.bump(choice_b)?,
            OfflineEdit { choice } => (self.off = Some(choice.clone()), QueuedOffline).1,
            Reconnect => match self.off.take() {
                Some(p) => self.bump(&p)?,
                None => NoOp,
            },
            AccumulateHistory { .. } => Applied,
        };
        let s = self.store()?;
        Ok(DurableStepRecord {
            step_index,
            outcome,
            durable_choice: s.setting(CHOICE_KEY)?,
            schema_version: s.reader().query_row(MAX_VER_SQL, [], |r| r.get(0))?,
        })
    }
}

pub(super) async fn execute_disposable_rehearsal(
    req: DisposableProfileRehearsalRequest,
    mut cancel: watch::Receiver<bool>,
) -> Result<DisposableProfileRehearsalReport> {
    let m = req.fault_mode;
    if is_cancelled(&mut cancel) {
        return Ok(DisposableProfileRehearsalReport {
            source_revision: req.source_revision,
            simulation: SimulationReport {
                mode: m,
                control_trace: Vec::new(),
                candidate_trace: Vec::new(),
                first_divergent_write: None,
            },
            minimized_scenario: None,
            durable_steps: Vec::new(),
            final_durable_choice: None,
            final_schema_version: 0,
            downgrade_refused_fail_closed: false,
            cancelled: true,
            disposable_db_path: temp_rehearsal_path().join("rehearsal.sqlite3"),
        });
    }
    let sim_s = req.scenario.clone();
    let (mut sim, mut min) = tokio::task::spawn_blocking(move || {
        (
            simulate_and_compare(&sim_s, m),
            minimize_divergence(&sim_s, m),
        )
    })
    .await
    .map_err(|_| CoreError::Internal("simulation failed".into()))?;
    let mut steps = Vec::new();
    let mut cancelled = is_cancelled(&mut cancel);
    let (path, refused) = if cancelled {
        sim.first_divergent_write = None;
        min = None;
        (temp_rehearsal_path().join("rehearsal.sqlite3"), false)
    } else {
        let mut db = RehearsalDb::new()?;
        for (idx, op) in req.scenario.operations.iter().take(256).enumerate() {
            if is_cancelled(&mut cancel) {
                cancelled = true;
                sim.first_divergent_write = None;
                min = None;
                break;
            }
            let op_c = op.clone();
            let (next, rec) = tokio::task::spawn_blocking(move || db.step(idx, op_c))
                .await
                .map_err(|_| CoreError::Internal("rehearsal failed".into()))?;
            db = next;
            steps.push(rec?);
            tokio::task::yield_now().await;
        }
        (db.db(), db.refused)
    };
    Ok(DisposableProfileRehearsalReport {
        source_revision: req.source_revision,
        simulation: sim,
        minimized_scenario: min,
        final_durable_choice: steps.last().and_then(|x| x.durable_choice.clone()),
        final_schema_version: steps.last().map_or(0, |x| x.schema_version),
        durable_steps: steps,
        downgrade_refused_fail_closed: refused,
        cancelled,
        disposable_db_path: path,
    })
}

impl Core {
    /// Runs a disposable SQLite profile migration rehearsal for a trusted project.
    pub async fn rehearse_disposable_profile_migration(
        &self,
        project_id: &str,
        req: DisposableProfileRehearsalRequest,
        cancel: watch::Receiver<bool>,
    ) -> Result<DisposableProfileRehearsalReport> {
        self.crew_preview_only()?;
        if !self.store.project(project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        execute_disposable_rehearsal(req, cancel).await
    }
}
