use std::path::PathBuf;

use orbyn_contracts as wire;

use super::super::gate::{Check, Gate, GateStop};
use super::super::settings::{ProjectOracleSettings, RunnerKind, wants_key};
use super::super::tools::{NOT_INSTALLED_MESSAGE, NoGate};
use super::{is_doc_only_path, run_wire};
use crate::app::Core;
use crate::crew::autopilot::Mode;
use crate::crew::valid_id;
use crate::error::{CoreError, Result};
use crate::store::{OracleRunRecord, StoredOracleCheck, StoredOracleSurvivor};
use crate::util::{new_id, unix_now};

impl Core {
    /// Triggers a read-only oracle run after author checks pass, if enabled for a trusted project.
    pub async fn crew_run_oracle_after_pass(&self, task_id: &str) {
        if !self.config.crew_preview {
            return;
        }
        let Ok(Some(project_id)) = self.project_of_task(task_id) else {
            return;
        };
        let Ok(project) = self.store.project(&project_id) else {
            return;
        };
        if !project.trusted {
            return;
        }
        let Ok(settings) = self.store.crew_oracle_settings(&project_id) else {
            return;
        };
        if !settings.enabled {
            return;
        }
        if let Ok(results) = self.store.crew_results(task_id)
            && let Some(commit) = results
                .into_iter()
                .rfind(|r| r.state == wire::ResultState::Passed)
                .and_then(|r| r.commit)
            && self
                .store
                .crew_oracle_run_for_commit(task_id, commit.as_str())
                .ok()
                .flatten()
                .is_some()
        {
            return;
        }
        if let Err(error) = self.crew_run_oracle_for_task(task_id).await {
            tracing::warn!(task = %task_id, %error, "independent oracle run failed");
        }
    }

    /// Runs the configured independent oracle read-only on a passed task's candidate commit and persists the run.
    pub async fn crew_run_oracle_for_task(&self, task_id: &str) -> Result<wire::OracleRun> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        let task = self
            .store
            .crew_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("crew task {task_id}")))?;
        if task.state != "passed" {
            return Err(CoreError::Invalid(
                "independent oracle runs only after author checks pass".into(),
            ));
        }
        let project_id = self
            .project_of_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("crew run {task_id}")))?;
        let project = self.store.project(&project_id)?;
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let settings = self.store.crew_oracle_settings(&project_id)?;
        if !settings.enabled {
            return Err(CoreError::Invalid(
                "independent oracle is Off for this project".into(),
            ));
        }
        let passed_result = self
            .store
            .crew_results(task_id)?
            .into_iter()
            .rfind(|r| r.state == wire::ResultState::Passed);
        let commit_sha = passed_result
            .as_ref()
            .and_then(|r| r.commit.as_ref())
            .map(|c| c.as_str().to_owned())
            .ok_or_else(|| {
                CoreError::Invalid("the passed task names no commit for the oracle".into())
            })?;
        let brief = self.store.crew_brief(task_id)?;
        let key = self.store.crew_answer_key(task_id)?;
        let changes_code = brief
            .as_ref()
            .is_none_or(|b| b.files.iter().any(|f| !is_doc_only_path(f.path.as_str())));
        let has_check = key.as_ref().is_some_and(|k| !k.checks.is_empty());
        let now = unix_now();
        let options = self.engine_options().await;
        let route_decisions = self.store.crew_route_decisions(task_id)?;
        let builder_engine = route_decisions.last().map(|d| d.engine.as_str().to_owned());
        let builder_model = route_decisions.last().map(|d| d.model.as_str().to_owned());
        let builder_family = builder_engine.as_deref().map(|id| {
            options
                .iter()
                .find(|e| e.id == id)
                .map_or_else(|| id.to_owned(), |e| e.family.clone())
        });

        if !wants_key(changes_code, has_check) {
            let record = OracleRunRecord {
                id: new_id(),
                project_id,
                task_id: task_id.to_owned(),
                commit_sha,
                runner_kind: settings.runner_kind,
                status: "skipped".to_owned(),
                tool_name: None,
                tool_version: None,
                author_engine: None,
                author_family: None,
                author_model: None,
                builder_engine,
                builder_family,
                builder_model,
                independence: None,
                made: 0,
                killed: 0,
                survived: 0,
                round: 0,
                max_rounds: settings.rounds,
                summary: "Skipped: task does not change code or has no checks.".to_owned(),
                setup_hint: None,
                survivors: Vec::new(),
                checks: Vec::new(),
                created_unix: now,
                finished_unix: Some(now),
            };
            self.store.record_crew_oracle_run(&record)?;
            return Ok(run_wire(record, settings.enabled && settings.gate_enabled));
        }

        let checks: Vec<Check> = key
            .as_ref()
            .map(|k| {
                k.checks
                    .iter()
                    .map(|c| Check {
                        id: c.id.as_str().to_owned(),
                        text: c.proves.as_str().to_owned(),
                        file: String::new(),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let root = PathBuf::from(&project.path);
        let mut record = match settings.runner_kind {
            RunnerKind::MutationRunner => {
                self.run_mutation_oracle(
                    &settings,
                    &project_id,
                    task_id,
                    &commit_sha,
                    &root,
                    &checks,
                    builder_engine,
                    builder_family,
                    builder_model,
                    now,
                )
                .await?
            }
            RunnerKind::SecondEngine => {
                self.run_second_engine_oracle(
                    &settings,
                    &project_id,
                    task_id,
                    &commit_sha,
                    &checks,
                    &options,
                    builder_engine,
                    builder_family,
                    builder_model,
                    now,
                )
                .await?
            }
        };
        record.finished_unix = Some(unix_now());
        self.store.record_crew_oracle_run(&record)?;
        Ok(run_wire(record, settings.enabled && settings.gate_enabled))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_from_gate_result(
        &self,
        settings: &ProjectOracleSettings,
        project_id: &str,
        task_id: &str,
        commit_sha: &str,
        tool_name: Option<String>,
        tool_version: Option<String>,
        author_engine: Option<String>,
        author_family: Option<String>,
        author_model: Option<String>,
        builder_engine: Option<String>,
        builder_family: Option<String>,
        builder_model: Option<String>,
        independence: Option<String>,
        checks: &[Check],
        outcome: std::result::Result<Gate, GateStop>,
        now: i64,
    ) -> OracleRunRecord {
        match outcome {
            Ok(gate) => {
                let made = gate.made();
                let killed = gate.killed();
                let survived = gate.survived();
                if made == 0 {
                    return OracleRunRecord {
                        id: new_id(),
                        project_id: project_id.to_owned(),
                        task_id: task_id.to_owned(),
                        commit_sha: commit_sha.to_owned(),
                        runner_kind: settings.runner_kind,
                        status: "not_measured".to_owned(),
                        tool_name,
                        tool_version,
                        author_engine,
                        author_family,
                        author_model,
                        builder_engine,
                        builder_family,
                        builder_model,
                        independence,
                        made: 0,
                        killed: 0,
                        survived: 0,
                        round: 0,
                        max_rounds: settings.rounds,
                        summary: "Not measured: no mutants were generated.".to_owned(),
                        setup_hint: None,
                        survivors: Vec::new(),
                        checks: Vec::new(),
                        created_unix: now,
                        finished_unix: None,
                    };
                }
                let status = if killed == 0 { "failed" } else { "passed" };
                let survivors: Vec<StoredOracleSurvivor> = gate
                    .survivors()
                    .into_iter()
                    .map(|run| StoredOracleSurvivor {
                        id: run.mutant.id.clone(),
                        file: run.mutant.file.clone(),
                        line: run.mutant.line,
                        change: run.mutant.change.clone(),
                    })
                    .collect();
                let check_kills: Vec<StoredOracleCheck> = gate
                    .kills_by_check(checks)
                    .into_iter()
                    .zip(checks)
                    .map(|((_, count), c)| StoredOracleCheck {
                        id: c.id.clone(),
                        text: c.text.clone(),
                        file: c.file.clone(),
                        killed: count,
                    })
                    .collect();
                let summary = if status == "failed" {
                    format!("All {made} mutants survived.")
                } else if survived > 0 {
                    format!("{killed} of {made} mutants killed; {survived} survived.")
                } else {
                    format!("All {made} mutants killed.")
                };
                OracleRunRecord {
                    id: new_id(),
                    project_id: project_id.to_owned(),
                    task_id: task_id.to_owned(),
                    commit_sha: commit_sha.to_owned(),
                    runner_kind: settings.runner_kind,
                    status: status.to_owned(),
                    tool_name,
                    tool_version,
                    author_engine,
                    author_family,
                    author_model,
                    builder_engine,
                    builder_family,
                    builder_model,
                    independence,
                    made,
                    killed,
                    survived,
                    round: 1,
                    max_rounds: settings.rounds,
                    summary,
                    setup_hint: None,
                    survivors,
                    checks: check_kills,
                    created_unix: now,
                    finished_unix: None,
                }
            }
            Err(GateStop::NotMeasured(NoGate::NotInstalled)) => OracleRunRecord {
                id: new_id(),
                project_id: project_id.to_owned(),
                task_id: task_id.to_owned(),
                commit_sha: commit_sha.to_owned(),
                runner_kind: settings.runner_kind,
                status: "not_installed".to_owned(),
                tool_name,
                tool_version: None,
                author_engine,
                author_family,
                author_model,
                builder_engine,
                builder_family,
                builder_model,
                independence,
                made: 0,
                killed: 0,
                survived: 0,
                round: 0,
                max_rounds: settings.rounds,
                summary: NOT_INSTALLED_MESSAGE.to_owned(),
                setup_hint: None,
                survivors: Vec::new(),
                checks: Vec::new(),
                created_unix: now,
                finished_unix: None,
            },
            Err(GateStop::NotMeasured(_)) => OracleRunRecord {
                id: new_id(),
                project_id: project_id.to_owned(),
                task_id: task_id.to_owned(),
                commit_sha: commit_sha.to_owned(),
                runner_kind: settings.runner_kind,
                status: "not_measured".to_owned(),
                tool_name,
                tool_version,
                author_engine,
                author_family,
                author_model,
                builder_engine,
                builder_family,
                builder_model,
                independence,
                made: 0,
                killed: 0,
                survived: 0,
                round: 0,
                max_rounds: settings.rounds,
                summary: "Not measured: no mutants were generated.".to_owned(),
                setup_hint: None,
                survivors: Vec::new(),
                checks: Vec::new(),
                created_unix: now,
                finished_unix: None,
            },
            Err(GateStop::Stopped { ran, made, reason }) => OracleRunRecord {
                id: new_id(),
                project_id: project_id.to_owned(),
                task_id: task_id.to_owned(),
                commit_sha: commit_sha.to_owned(),
                runner_kind: settings.runner_kind,
                status: "stopped".to_owned(),
                tool_name,
                tool_version,
                author_engine,
                author_family,
                author_model,
                builder_engine,
                builder_family,
                builder_model,
                independence,
                made,
                killed: 0,
                survived: 0,
                round: 1,
                max_rounds: settings.rounds,
                summary: format!("{ran} of {made} mutants ran before stopping: {reason}"),
                setup_hint: None,
                survivors: Vec::new(),
                checks: Vec::new(),
                created_unix: now,
                finished_unix: None,
            },
        }
    }

    /// Merge gate check for the independent oracle.
    ///
    /// Blocks merge ONLY when:
    /// - the project opted into the independent oracle (`enabled == true`) AND `gate_enabled == true`, AND
    /// - the effective mode of the touched areas is `Mode::Full` or `Mode::On` (never `Mode::Off`), AND
    /// - the current candidate has no oracle run yet, is still running, failed, stopped, or has surviving mutants.
    ///
    /// Missing/uninstalled tools (`not_installed`, `not_measured`, `skipped`) never block as an alarming error.
    pub(crate) fn oracle_merge_blocker(
        &self,
        task_id: &str,
        areas: &[String],
        candidate: &str,
        now: i64,
    ) -> Result<Option<String>> {
        if !self.config.crew_preview {
            return Ok(None);
        }
        let Some(project_id) = self.project_of_task(task_id)? else {
            return Ok(None);
        };
        let settings = self.store.crew_oracle_settings(&project_id)?;
        if !settings.enabled || !settings.gate_enabled {
            return Ok(None);
        }
        let effect = self.merge_effect(task_id, areas, now)?;
        if !matches!(effect.mode, Mode::Full | Mode::On) {
            return Ok(None);
        }
        let Some(run) = self.store.crew_oracle_run_for_commit(task_id, candidate)? else {
            return Ok(Some(
                "independent oracle has not run on the current candidate yet".to_owned(),
            ));
        };
        match run.status.as_str() {
            "skipped" | "not_installed" | "not_measured" => Ok(None),
            "running" => Ok(Some("independent oracle is still running".to_owned())),
            "passed" if run.survived == 0 => Ok(None),
            "passed" => Ok(Some(format!(
                "independent oracle found {} surviving mutant(s)",
                run.survived
            ))),
            "failed" => Ok(Some(format!("independent oracle failed: {}", run.summary))),
            "stopped" => Ok(Some(format!(
                "independent oracle stopped before finishing: {}",
                run.summary
            ))),
            _ => Ok(Some("independent oracle did not pass".to_owned())),
        }
    }
}
