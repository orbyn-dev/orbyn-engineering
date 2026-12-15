//! Independent oracle settings and read-only run records at rest (migration 115).
//!
//! Per-project oracle settings default to Off (`enabled: false`, `gate_enabled: false`).
//! Oracle runs store counts, surviving mutant summaries, and tool/engine metadata; never secrets or file text.

use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{AuditRecord, Store, insert_audit};
use crate::error::{CoreError, Result};
use crate::util::primitives::crew_types::{MAX_ROUNDS, ProjectOracleSettings, RunnerKind};

const RUNS_PER_TASK_MAX: u32 = 100;
const RUNS_PER_PROJECT_MAX: u32 = 200;

/// Stored surviving mutant summary (one line change description, never file contents).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredOracleSurvivor {
    pub id: String,
    pub file: String,
    pub line: u32,
    pub change: String,
}

/// Stored check kill summary for one answer key check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredOracleCheck {
    pub id: String,
    pub text: String,
    pub file: String,
    pub killed: u32,
}

/// One persisted independent oracle run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OracleRunRecord {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub commit_sha: String,
    pub runner_kind: RunnerKind,
    /// `passed`, `failed`, `not_installed`, `not_measured`, `stopped`, `running`, `skipped`.
    pub status: String,
    pub tool_name: Option<String>,
    pub tool_version: Option<String>,
    pub author_engine: Option<String>,
    pub author_family: Option<String>,
    pub author_model: Option<String>,
    pub builder_engine: Option<String>,
    pub builder_family: Option<String>,
    pub builder_model: Option<String>,
    pub independence: Option<String>,
    pub made: u32,
    pub killed: u32,
    pub survived: u32,
    pub round: u8,
    pub max_rounds: u8,
    pub summary: String,
    pub setup_hint: Option<String>,
    pub survivors: Vec<StoredOracleSurvivor>,
    pub checks: Vec<StoredOracleCheck>,
    pub created_unix: i64,
    pub finished_unix: Option<i64>,
}

fn runner_kind_of(value: &str) -> Result<RunnerKind> {
    RunnerKind::parse(value).ok_or_else(|| {
        CoreError::Internal(format!("a stored oracle runner_kind is unknown: {value}"))
    })
}

fn parse_json_vec<T: for<'de> Deserialize<'de>>(text: String) -> rusqlite::Result<Vec<T>> {
    serde_json::from_str(&text).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })
}

fn to_u32(val: i64, name: &str) -> rusqlite::Result<u32> {
    u32::try_from(val).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Integer,
            format!("invalid stored {name}: {error}").into(),
        )
    })
}

fn to_u8(val: i64, name: &str) -> rusqlite::Result<u8> {
    u8::try_from(val).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Integer,
            format!("invalid stored {name}: {error}").into(),
        )
    })
}

fn run_row(row: &Row<'_>) -> rusqlite::Result<OracleRunRecord> {
    let kind_raw: String = row.get("runner_kind")?;
    let runner_kind = RunnerKind::parse(&kind_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("unknown runner_kind: {kind_raw}").into(),
        )
    })?;
    Ok(OracleRunRecord {
        id: row.get("id")?,
        project_id: row.get("project_id")?,
        task_id: row.get("task_id")?,
        commit_sha: row.get("commit_sha")?,
        runner_kind,
        status: row.get("status")?,
        tool_name: row.get("tool_name")?,
        tool_version: row.get("tool_version")?,
        author_engine: row.get("author_engine")?,
        author_family: row.get("author_family")?,
        author_model: row.get("author_model")?,
        builder_engine: row.get("builder_engine")?,
        builder_family: row.get("builder_family")?,
        builder_model: row.get("builder_model")?,
        independence: row.get("independence")?,
        made: to_u32(row.get("made")?, "made")?,
        killed: to_u32(row.get("killed")?, "killed")?,
        survived: to_u32(row.get("survived")?, "survived")?,
        round: to_u8(row.get("round")?, "round")?,
        max_rounds: to_u8(row.get("max_rounds")?, "max_rounds")?,
        summary: row.get("summary")?,
        setup_hint: row.get("setup_hint")?,
        survivors: parse_json_vec(row.get("survivors")?)?,
        checks: parse_json_vec(row.get("checks")?)?,
        created_unix: row.get("created_unix")?,
        finished_unix: row.get("finished_unix")?,
    })
}

impl Store {
    /// A project's independent oracle settings. Defaults to Off (`enabled: false`) when never saved.
    pub fn crew_oracle_settings(&self, project_id: &str) -> Result<ProjectOracleSettings> {
        let stored = self
            .reader()
            .query_row(
                "SELECT enabled, runner_kind, engine_id, tool_command, gate_enabled, rounds
                 FROM crew_oracle_settings WHERE project_id = ?1",
                [project_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                    ))
                },
            )
            .optional()?;
        let Some((enabled, runner_kind, engine_id, tool_command, gate_enabled, rounds)) = stored
        else {
            return Ok(ProjectOracleSettings::default());
        };
        let rounds = u8::try_from(rounds)
            .ok()
            .filter(|r| *r <= MAX_ROUNDS)
            .ok_or_else(|| CoreError::Internal("a stored oracle rounds count is invalid".into()))?;
        Ok(ProjectOracleSettings {
            enabled: enabled == 1,
            runner_kind: runner_kind_of(&runner_kind)?,
            engine_id,
            tool_command,
            gate_enabled: gate_enabled == 1,
            rounds,
        })
    }

    /// Whether a person ever saved oracle settings for this project.
    pub fn crew_oracle_settings_saved(&self, project_id: &str) -> Result<bool> {
        Ok(self.reader().query_row(
            "SELECT EXISTS (SELECT 1 FROM crew_oracle_settings WHERE project_id = ?1)",
            [project_id],
            |row| row.get(0),
        )?)
    }

    /// Saves a project's independent oracle settings in one transaction with an audit row first.
    pub fn set_crew_oracle_settings(
        &self,
        project_id: &str,
        settings: &ProjectOracleSettings,
        now: i64,
    ) -> Result<()> {
        if settings.rounds > MAX_ROUNDS {
            return Err(CoreError::Invalid(format!(
                "oracle rounds must be at most {MAX_ROUNDS}"
            )));
        }
        self.commit(|tx, _| {
            let known: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM projects WHERE id = ?1)",
                [project_id],
                |row| row.get(0),
            )?;
            if !known {
                return Err(CoreError::NotFound(format!("project {project_id}")));
            }
            insert_audit(
                tx,
                &AuditRecord {
                    actor: "user".into(),
                    action: "crew.oracle.settings".into(),
                    target: project_id.into(),
                    decision: None,
                    source: "user".into(),
                    thread_id: None,
                    run_id: None,
                    detail: json!({
                        "enabled": settings.enabled,
                        "runner_kind": settings.runner_kind.as_str(),
                        "engine_id": settings.engine_id,
                        "tool_command": settings.tool_command,
                        "gate_enabled": settings.gate_enabled,
                        "rounds": settings.rounds,
                    }),
                },
            )?;
            tx.execute(
                "INSERT INTO crew_oracle_settings
                    (project_id, enabled, runner_kind, engine_id, tool_command, gate_enabled, rounds, updated_unix)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(project_id) DO UPDATE SET
                    enabled = excluded.enabled,
                    runner_kind = excluded.runner_kind,
                    engine_id = excluded.engine_id,
                    tool_command = excluded.tool_command,
                    gate_enabled = excluded.gate_enabled,
                    rounds = excluded.rounds,
                    updated_unix = excluded.updated_unix",
                params![
                    project_id,
                    i64::from(settings.enabled),
                    settings.runner_kind.as_str(),
                    settings.engine_id,
                    settings.tool_command,
                    i64::from(settings.gate_enabled),
                    i64::from(settings.rounds),
                    now,
                ],
            )?;
            Ok(())
        })
    }

    /// Persists one read-only independent oracle run record alongside its `crew.oracle.run` audit row.
    pub fn record_crew_oracle_run(&self, run: &OracleRunRecord) -> Result<()> {
        let survivors = serde_json::to_string(&run.survivors)?;
        let checks = serde_json::to_string(&run.checks)?;
        self.commit(|tx, _| {
            insert_audit(
                tx,
                &AuditRecord {
                    actor: "core".into(),
                    action: "crew.oracle.run".into(),
                    target: run.task_id.clone(),
                    decision: None,
                    source: "oracle".into(),
                    thread_id: None,
                    run_id: Some(run.id.clone()),
                    detail: json!({
                        "project": run.project_id,
                        "commit": run.commit_sha,
                        "runner_kind": run.runner_kind.as_str(),
                        "status": run.status,
                        "made": run.made,
                        "killed": run.killed,
                        "survived": run.survived,
                    }),
                },
            )?;
            tx.execute(
                "INSERT INTO crew_oracle_runs (
                    id, project_id, task_id, commit_sha, runner_kind, status,
                    tool_name, tool_version,
                    author_engine, author_family, author_model,
                    builder_engine, builder_family, builder_model,
                    independence, made, killed, survived, round, max_rounds,
                    summary, setup_hint, survivors, checks, created_unix, finished_unix
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6,
                    ?7, ?8,
                    ?9, ?10, ?11,
                    ?12, ?13, ?14,
                    ?15, ?16, ?17, ?18, ?19, ?20,
                    ?21, ?22, ?23, ?24, ?25, ?26
                )",
                params![
                    run.id,
                    run.project_id,
                    run.task_id,
                    run.commit_sha,
                    run.runner_kind.as_str(),
                    run.status,
                    run.tool_name,
                    run.tool_version,
                    run.author_engine,
                    run.author_family,
                    run.author_model,
                    run.builder_engine,
                    run.builder_family,
                    run.builder_model,
                    run.independence,
                    run.made,
                    run.killed,
                    run.survived,
                    i64::from(run.round),
                    i64::from(run.max_rounds),
                    run.summary,
                    run.setup_hint,
                    survivors,
                    checks,
                    run.created_unix,
                    run.finished_unix,
                ],
            )?;
            Ok(())
        })
    }

    /// All recorded oracle runs for a task, newest first (bounded).
    pub fn crew_oracle_runs_for_task(&self, task_id: &str) -> Result<Vec<OracleRunRecord>> {
        let conn = self.reader();
        let mut stmt = conn.prepare(
            "SELECT * FROM crew_oracle_runs WHERE task_id = ?1 ORDER BY created_unix DESC, rowid DESC LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![task_id, RUNS_PER_TASK_MAX], run_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The newest oracle run for a specific task and commit SHA.
    pub fn crew_oracle_run_for_commit(
        &self,
        task_id: &str,
        commit_sha: &str,
    ) -> Result<Option<OracleRunRecord>> {
        Ok(self
            .reader()
            .query_row(
                "SELECT * FROM crew_oracle_runs WHERE task_id = ?1 AND commit_sha = ?2
                 ORDER BY created_unix DESC, rowid DESC LIMIT 1",
                params![task_id, commit_sha],
                run_row,
            )
            .optional()?)
    }

    /// Oracle runs for a project since `since_unix`, newest first (bounded).
    pub fn crew_oracle_runs_for_project(
        &self,
        project_id: &str,
        since_unix: i64,
        limit: u32,
    ) -> Result<Vec<OracleRunRecord>> {
        let limit = limit.clamp(1, RUNS_PER_PROJECT_MAX);
        let conn = self.reader();
        let mut stmt = conn.prepare(
            "SELECT * FROM crew_oracle_runs
             WHERE project_id = ?1 AND created_unix >= ?2
             ORDER BY created_unix DESC, rowid DESC LIMIT ?3",
        )?;
        let rows = stmt
            .query_map(params![project_id, since_unix, limit], run_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}
