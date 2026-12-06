//! Independent oracle service API, read-only runner, and merge-gate integration (#2745).
//!
//! Default is `Off` per project. When opted in, the oracle runs read-only after author checks pass,
//! supporting either a distinct second engine or a mutation/property test runner.
//! Missing tools or engines report neutral `"Oracle tool not installed"` with a setup hint.
//! Merge blocking applies ONLY when the area's effective mode is `Full` or `On` with oracle gating enabled.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use orbyn_contracts as wire;

#[cfg(any(test, feature = "test-support"))]
use super::gate::MutationGate;
use super::gate::{Check, Gate, GateStop};
use super::key::{Engine, Independence, asks_person, independence};
use super::settings::{MAX_ROUNDS, ProjectOracleSettings, ROUNDS, RunnerKind, wants_key};
use super::tools::{
    Language, NOT_INSTALLED_MESSAGE, binary_for, detect_languages, find_binary, language_name,
    parse_tool_command, probe_binary_version, setup_hint_for, tool_for,
};
use crate::agents::provider_facts::ProviderFacts;
use crate::app::Core;
use crate::crew::autopilot::Mode;
use crate::crew::autopilot::merge::Scratch;
use crate::crew::guard::refuse_secret;
use crate::crew::valid_id;
use crate::error::{CoreError, Result};
use crate::store::{OracleRunRecord, StoredOracleCheck, StoredOracleSurvivor};
use crate::util::{new_id, unix_now};

const DAY_SECS: i64 = 86_400;
const DEFAULT_REPORT_DAYS: u32 = 60;
const ORACLE_CHECK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const ORACLE_OUTPUT_CAP: usize = 512 * 1024;

/// Test hook allowing unit and route tests to substitute tool probes and gate execution.
pub trait OracleRunnerHook: Send + Sync {
    /// Optional override for probing whether a tool/command is installed: `Some(version)` or `None`.
    fn probe_tool(&self, _program: &str, _project_root: &Path) -> Option<Option<String>> {
        None
    }

    /// Runs the scripted/test oracle gate for a task.
    fn run(
        &self,
        settings: &ProjectOracleSettings,
        task_id: &str,
        commit: &str,
        checks: &[Check],
    ) -> std::result::Result<Gate, GateStop>;
}

/// Optional test hook stored on `Core`.
#[derive(Default)]
pub(crate) struct Slot {
    inner: Mutex<Option<Arc<dyn OracleRunnerHook>>>,
}

impl Slot {
    fn get(&self) -> Option<Arc<dyn OracleRunnerHook>> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    fn set(&self, hook: Option<Arc<dyn OracleRunnerHook>>) {
        *self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = hook;
    }
}

/// A [`MutationGate`] backed oracle hook for tests.
#[cfg(any(test, feature = "test-support"))]
pub struct GateHook<G: MutationGate + Send + Sync> {
    pub language: Language,
    pub gate: G,
    pub installed_version: Option<String>,
}

#[cfg(any(test, feature = "test-support"))]
impl<G: MutationGate + Send + Sync> OracleRunnerHook for GateHook<G> {
    fn probe_tool(&self, _program: &str, _project_root: &Path) -> Option<Option<String>> {
        Some(self.installed_version.clone())
    }

    fn run(
        &self,
        _settings: &ProjectOracleSettings,
        _task_id: &str,
        _commit: &str,
        checks: &[Check],
    ) -> std::result::Result<Gate, GateStop> {
        self.gate.run(self.language, checks)
    }
}

fn runner_kind_wire(kind: RunnerKind) -> wire::OracleRunnerKind {
    match kind {
        RunnerKind::SecondEngine => wire::OracleRunnerKind::SecondEngine,
        RunnerKind::MutationRunner => wire::OracleRunnerKind::MutationRunner,
    }
}

fn runner_kind_core(kind: wire::OracleRunnerKind) -> RunnerKind {
    match kind {
        wire::OracleRunnerKind::SecondEngine => RunnerKind::SecondEngine,
        wire::OracleRunnerKind::MutationRunner => RunnerKind::MutationRunner,
    }
}

fn status_wire(status: &str) -> wire::OracleRunStatus {
    match status {
        "passed" => wire::OracleRunStatus::Passed,
        "failed" => wire::OracleRunStatus::Failed,
        "not_installed" => wire::OracleRunStatus::NotInstalled,
        "not_measured" => wire::OracleRunStatus::NotMeasured,
        "stopped" => wire::OracleRunStatus::Stopped,
        "running" => wire::OracleRunStatus::Running,
        _ => wire::OracleRunStatus::Skipped,
    }
}

fn independence_wire(value: Option<&str>) -> Option<wire::OracleIndependence> {
    match value? {
        "another_vendor" => Some(wire::OracleIndependence::AnotherVendor),
        "same_vendor" => Some(wire::OracleIndependence::SameVendor),
        "same_engine" => Some(wire::OracleIndependence::SameEngine),
        "no_second_engine" => Some(wire::OracleIndependence::NoSecondEngine),
        _ => None,
    }
}

fn independence_name(value: Independence) -> &'static str {
    match value {
        Independence::AnotherVendor => "another_vendor",
        Independence::SameVendor => "same_vendor",
        Independence::SameEngine => "same_engine",
        Independence::NoSecondEngine => "no_second_engine",
    }
}

fn is_doc_only_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md")
        || lower.ends_with(".mdx")
        || lower.ends_with(".txt")
        || lower.ends_with(".rst")
        || lower.starts_with("docs/")
}

fn run_blocks_merge(run: &OracleRunRecord, oracle_gating_active: bool) -> bool {
    if !oracle_gating_active {
        return false;
    }
    match run.status.as_str() {
        "failed" | "stopped" | "running" => true,
        "passed" => run.survived > 0,
        _ => false,
    }
}

async fn run_direct_oracle_command(
    resolved: &Path,
    args: &[String],
    worktree: &Path,
) -> std::result::Result<(bool, String), String> {
    let mut cmd = tokio::process::Command::new(resolved);
    cmd.args(args)
        .current_dir(worktree)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::host::child_env::for_tool(cmd.as_std_mut());
    let child = crate::host::process::ManagedChild::spawn(cmd)
        .map_err(|why| format!("Oracle command could not start: {}", why.public_message()))?;
    let done = match tokio::time::timeout(
        ORACLE_CHECK_TIMEOUT,
        child.output_capped(ORACLE_OUTPUT_CAP, ORACLE_OUTPUT_CAP),
    )
    .await
    {
        Ok(Ok(done)) => done,
        Ok(Err(crate::host::process::CappedOutputError::TooLarge)) => {
            return Err("The oracle command printed too much output and was stopped.".to_owned());
        }
        Ok(Err(crate::host::process::CappedOutputError::Io(why))) => {
            return Err(format!("Oracle command failed: {why}"));
        }
        Err(_) => {
            return Err("The oracle command ran out of time and was stopped.".to_owned());
        }
    };
    if done.status.success() {
        return Ok((true, "Property/oracle runner passed.".to_owned()));
    }
    let stderr = String::from_utf8_lossy(&done.stderr);
    let stdout = String::from_utf8_lossy(&done.stdout);
    let raw = if !stderr.trim().is_empty() {
        stderr.trim()
    } else {
        stdout.trim()
    };
    let tail: String = raw
        .chars()
        .rev()
        .take(500)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let msg = if tail.is_empty() {
        done.status.code().map_or_else(
            || "Oracle runner stopped by signal.".to_owned(),
            |code| format!("Oracle runner exited with status {code}."),
        )
    } else {
        tail
    };
    Ok((false, msg))
}

fn run_wire(run: OracleRunRecord, oracle_gating_active: bool) -> wire::OracleRun {
    let blocks_merge = run_blocks_merge(&run, oracle_gating_active);
    let status = status_wire(&run.status);
    let independence = independence_wire(run.independence.as_deref());
    wire::OracleRun {
        id: run.id,
        project: run.project_id,
        task_id: run.task_id,
        commit: run.commit_sha,
        runner_kind: runner_kind_wire(run.runner_kind),
        status,
        tool_name: run.tool_name,
        tool_version: run.tool_version,
        author_engine: run.author_engine,
        author_family: run.author_family,
        author_model: run.author_model,
        builder_engine: run.builder_engine,
        builder_family: run.builder_family,
        builder_model: run.builder_model,
        independence,
        made: run.made,
        killed: run.killed,
        survived: run.survived,
        round: run.round,
        max_rounds: run.max_rounds,
        summary: run.summary,
        setup_hint: run.setup_hint,
        survivors: run
            .survivors
            .into_iter()
            .map(|s| wire::OracleMutantSurvivor {
                id: s.id,
                file: s.file,
                line: s.line,
                change: s.change,
            })
            .collect(),
        checks: run
            .checks
            .into_iter()
            .map(|c| wire::OracleCheckKill {
                id: c.id,
                text: c.text,
                file: c.file,
                killed: c.killed,
            })
            .collect(),
        blocks_merge,
        created_unix: run.created_unix,
        finished_unix: run.finished_unix,
    }
}

impl Core {
    /// Installs or clears a test hook for independent oracle probing and execution.
    #[cfg(any(test, feature = "test-support"))]
    pub fn crew_oracle_use(&self, hook: Option<Arc<dyn OracleRunnerHook>>) {
        self.crew_oracle.set(hook);
    }

    async fn probe_oracle_program(
        &self,
        program: &str,
        project_root: &Path,
        trusted: bool,
    ) -> Option<String> {
        if let Some(hook) = self.crew_oracle.get()
            && let Some(override_result) = hook.probe_tool(program, project_root)
        {
            return override_result;
        }
        if !trusted {
            return None;
        }
        probe_binary_version(program, Some(project_root)).await
    }

    async fn engine_options(&self) -> Vec<wire::OracleEngineOption> {
        let Ok(statuses) = self.engines.statuses(false).await else {
            return Vec::new();
        };
        statuses
            .into_iter()
            .map(|status| {
                let available = ProviderFacts::of(&status).unavailable().is_none();
                wire::OracleEngineOption {
                    id: status.id.clone(),
                    name: status.name,
                    family: status.instance_of.unwrap_or(status.id),
                    signed_in: available,
                    installed: status.installed,
                }
            })
            .collect()
    }

    /// `GET /api/crew/oracle?project=`: reads per-project settings and probes installed tools/engines read-only.
    pub async fn crew_oracle_state(&self, project_id: &str) -> Result<wire::OracleState> {
        self.crew_preview_only()?;
        valid_id(project_id)?;
        let project = self.store.project(project_id)?;
        let settings = self.store.crew_oracle_settings(project_id)?;
        let settings_saved = self.store.crew_oracle_settings_saved(project_id)?;
        let root = PathBuf::from(&project.path);
        let languages = detect_languages(&root);
        let mut tools = Vec::new();
        for lang in &languages {
            let Some(tool_name) = tool_for(*lang) else {
                tools.push(wire::OracleToolStatus {
                    language: language_name(*lang).to_owned(),
                    tool_name: "None Crew supports yet".to_owned(),
                    status: wire::OracleToolAvailability::Unsupported,
                    version: None,
                    message: "Not measured".to_owned(),
                    setup_hint: settings
                        .tool_command
                        .is_none()
                        .then(|| "Configure a custom property/mutation runner command.".to_owned()),
                });
                continue;
            };
            let binary = binary_for(*lang).unwrap_or(tool_name);
            let version = self
                .probe_oracle_program(binary, &root, project.trusted)
                .await;
            let hint = if project.trusted {
                setup_hint_for(*lang).map(str::to_owned)
            } else {
                Some(
                    "Trust this project folder before probing or running local oracle tools."
                        .to_owned(),
                )
            };
            match version {
                Some(ver) => tools.push(wire::OracleToolStatus {
                    language: language_name(*lang).to_owned(),
                    tool_name: tool_name.to_owned(),
                    status: wire::OracleToolAvailability::Installed,
                    version: Some(ver),
                    message: "Installed".to_owned(),
                    setup_hint: None,
                }),
                None => tools.push(wire::OracleToolStatus {
                    language: language_name(*lang).to_owned(),
                    tool_name: tool_name.to_owned(),
                    status: wire::OracleToolAvailability::NotInstalled,
                    version: None,
                    message: NOT_INSTALLED_MESSAGE.to_owned(),
                    setup_hint: hint,
                }),
            }
        }
        if let Some(cmd) = &settings.tool_command
            && let Ok((program, _)) = parse_tool_command(cmd)
        {
            let version = self
                .probe_oracle_program(&program, &root, project.trusted)
                .await;
            match version {
                Some(ver) => tools.push(wire::OracleToolStatus {
                    language: "Configured runner".to_owned(),
                    tool_name: program,
                    status: wire::OracleToolAvailability::Installed,
                    version: Some(ver),
                    message: "Installed".to_owned(),
                    setup_hint: None,
                }),
                None => tools.push(wire::OracleToolStatus {
                    language: "Configured runner".to_owned(),
                    tool_name: program.clone(),
                    status: wire::OracleToolAvailability::NotInstalled,
                    version: None,
                    message: NOT_INSTALLED_MESSAGE.to_owned(),
                    setup_hint: Some(if project.trusted {
                        format!("Install `{program}` or update the configured oracle command.")
                    } else {
                        "Trust this project folder before probing or running local oracle tools."
                            .to_owned()
                    }),
                }),
            }
        }
        let available_engines = self.engine_options().await;
        let (status_label, setup_hint) = if !settings.enabled {
            ("Off".to_owned(), None)
        } else {
            match settings.runner_kind {
                RunnerKind::MutationRunner => {
                    let custom_ready = if settings.tool_command.is_some() {
                        tools
                            .iter()
                            .find(|t| t.language == "Configured runner")
                            .map(|t| (t.status, t.setup_hint.clone()))
                    } else {
                        tools
                            .iter()
                            .find(|t| t.status == wire::OracleToolAvailability::Installed)
                            .map(|t| (t.status, t.setup_hint.clone()))
                            .or_else(|| {
                                tools
                                    .iter()
                                    .find(|t| {
                                        t.status == wire::OracleToolAvailability::NotInstalled
                                    })
                                    .map(|t| (t.status, t.setup_hint.clone()))
                            })
                            .or_else(|| {
                                tools
                                    .iter()
                                    .find(|t| t.status == wire::OracleToolAvailability::Unsupported)
                                    .map(|t| (t.status, t.setup_hint.clone()))
                            })
                    };
                    match custom_ready {
                        Some((wire::OracleToolAvailability::NotInstalled, hint)) => {
                            (NOT_INSTALLED_MESSAGE.to_owned(), hint)
                        }
                        Some((wire::OracleToolAvailability::Unsupported, hint)) => {
                            ("Not measured".to_owned(), hint)
                        }
                        _ if settings.gate_enabled => ("On · Gating".to_owned(), None),
                        _ => ("On · Report only".to_owned(), None),
                    }
                }
                RunnerKind::SecondEngine => {
                    let engine_ready = match settings.engine_id.as_deref() {
                        Some(id) => available_engines
                            .iter()
                            .any(|e| e.id == id && e.signed_in && e.installed),
                        None => available_engines.iter().any(|e| e.signed_in && e.installed),
                    };
                    if !engine_ready {
                        (
                            NOT_INSTALLED_MESSAGE.to_owned(),
                            Some(
                                settings.engine_id.as_ref().map_or_else(
                                    || "Sign in to a second engine to run the independent oracle.".to_owned(),
                                    |id| format!("Install and sign in to engine `{id}` to run the independent oracle."),
                                ),
                            ),
                        )
                    } else if settings.gate_enabled {
                        ("On · Gating".to_owned(), None)
                    } else {
                        ("On · Report only".to_owned(), None)
                    }
                }
            }
        };
        Ok(wire::OracleState {
            project: project_id.to_owned(),
            enabled: settings.enabled,
            runner_kind: runner_kind_wire(settings.runner_kind),
            engine_id: settings.engine_id,
            tool_command: settings.tool_command,
            gate_enabled: settings.gate_enabled,
            rounds: settings.rounds,
            settings_saved,
            status_label,
            setup_hint,
            tools,
            available_engines,
        })
    }

    /// `POST /api/crew/oracle/settings`: person-only write of per-project oracle settings.
    pub async fn crew_set_oracle_settings(
        &self,
        input: &wire::OracleSettingsInput,
    ) -> Result<wire::OracleState> {
        self.crew_preview_only()?;
        valid_id(&input.project)?;
        let engine_id = input
            .engine_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|id| {
                valid_id(id)?;
                refuse_secret(&serde_json::Value::String(id.to_owned()))
                    .map_err(|e| CoreError::Invalid(e.message))?;
                Ok::<_, CoreError>(id.to_owned())
            })
            .transpose()?;
        let tool_command = input
            .tool_command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|cmd| {
                parse_tool_command(cmd).map_err(CoreError::Invalid)?;
                refuse_secret(&serde_json::Value::String(cmd.to_owned()))
                    .map_err(|e| CoreError::Invalid(e.message))?;
                Ok::<_, CoreError>(cmd.to_owned())
            })
            .transpose()?;
        let rounds = input.rounds.unwrap_or(ROUNDS);
        if rounds > MAX_ROUNDS {
            return Err(CoreError::Invalid(format!(
                "oracle rounds must be at most {MAX_ROUNDS}"
            )));
        }
        let settings = ProjectOracleSettings {
            enabled: input.enabled,
            runner_kind: runner_kind_core(input.runner_kind),
            engine_id,
            tool_command,
            gate_enabled: input.gate_enabled,
            rounds,
        };
        self.store
            .set_crew_oracle_settings(&input.project, &settings, unix_now())?;
        self.crew_oracle_state(&input.project).await
    }

    /// `GET /api/crew/oracle/report?project=&days=`: project-wide oracle report and recent runs.
    pub fn crew_oracle_report(
        &self,
        project_id: &str,
        days: Option<u32>,
    ) -> Result<wire::OracleReportResponse> {
        self.crew_preview_only()?;
        valid_id(project_id)?;
        self.store.project(project_id)?;
        let window_days = days.unwrap_or(DEFAULT_REPORT_DAYS);
        if !matches!(window_days, 30 | 60 | 90) {
            return Err(CoreError::Invalid("days must be 30, 60, or 90".into()));
        }
        let settings = self.store.crew_oracle_settings(project_id)?;
        let since = unix_now() - i64::from(window_days) * DAY_SECS;
        let records = self
            .store
            .crew_oracle_runs_for_project(project_id, since, 100)?;
        let mut total_runs = 0u32;
        let mut independent_runs = 0u32;
        let mut passed = 0u32;
        let mut failed = 0u32;
        let mut not_installed = 0u32;
        let mut not_measured = 0u32;
        let mut stopped = 0u32;
        let mut authors: BTreeMap<(String, Option<String>, Option<String>), u32> = BTreeMap::new();
        let mut languages: BTreeMap<(String, String), (u32, u32, u32, u32)> = BTreeMap::new();
        let mut recent = Vec::with_capacity(records.len());
        for record in records {
            total_runs += 1;
            if matches!(
                record.independence.as_deref(),
                Some("another_vendor" | "same_vendor")
            ) {
                independent_runs += 1;
            }
            match record.status.as_str() {
                "passed" => passed += 1,
                "failed" => failed += 1,
                "not_installed" => not_installed += 1,
                "not_measured" => not_measured += 1,
                "stopped" => stopped += 1,
                _ => {}
            }
            if let Some(engine) = &record.author_engine {
                let key = (
                    engine.clone(),
                    record.author_model.clone(),
                    record.author_family.clone(),
                );
                *authors.entry(key).or_default() += 1;
            }
            if let Some(tool) = &record.tool_name {
                let lang = match tool.as_str() {
                    "cargo-mutants" => "Rust",
                    "Stryker" => "TypeScript",
                    "mutmut" => "Python",
                    _ => "Configured",
                }
                .to_owned();
                let entry = languages.entry((lang, tool.clone())).or_default();
                if matches!(record.status.as_str(), "passed" | "failed") {
                    entry.0 += 1;
                    entry.1 = entry.1.saturating_add(record.made);
                    entry.2 = entry.2.saturating_add(record.killed);
                } else if matches!(record.status.as_str(), "not_installed" | "not_measured") {
                    entry.3 += 1;
                }
            }
            recent.push(run_wire(record, settings.enabled && settings.gate_enabled));
        }
        let by_author = authors
            .into_iter()
            .map(
                |((engine, model, family), runs)| wire::OracleAuthorSummary {
                    engine,
                    model,
                    family,
                    runs,
                },
            )
            .collect();
        let by_language = languages
            .into_iter()
            .map(
                |((language, tool_name), (gates, made, killed, nm))| wire::OracleLanguageSummary {
                    language,
                    tool_name,
                    gates,
                    made,
                    killed,
                    not_measured: nm,
                },
            )
            .collect();
        Ok(wire::OracleReportResponse {
            project: project_id.to_owned(),
            window_days,
            enabled: settings.enabled,
            gate_enabled: settings.gate_enabled,
            total_runs,
            independent_runs,
            passed,
            failed,
            not_installed,
            not_measured,
            stopped,
            by_author,
            by_language,
            recent,
        })
    }

    /// `GET /api/crew/oracle/tasks/{id}`: oracle runs for one task.
    pub fn crew_oracle_task_report(&self, task_id: &str) -> Result<wire::OracleTaskReport> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        let project_id = self
            .project_of_task(task_id)?
            .ok_or_else(|| CoreError::NotFound(format!("crew task {task_id}")))?;
        let settings = self.store.crew_oracle_settings(&project_id)?;
        let records = self.store.crew_oracle_runs_for_task(task_id)?;
        let runs: Vec<wire::OracleRun> = records
            .into_iter()
            .map(|r| run_wire(r, settings.enabled && settings.gate_enabled))
            .collect();
        let latest = runs.first().cloned();
        Ok(wire::OracleTaskReport {
            project: project_id,
            task_id: task_id.to_owned(),
            enabled: settings.enabled,
            gate_enabled: settings.gate_enabled,
            latest,
            runs,
        })
    }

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
    async fn run_mutation_oracle(
        &self,
        settings: &ProjectOracleSettings,
        project_id: &str,
        task_id: &str,
        commit_sha: &str,
        project_root: &Path,
        checks: &[Check],
        builder_engine: Option<String>,
        builder_family: Option<String>,
        builder_model: Option<String>,
        now: i64,
    ) -> Result<OracleRunRecord> {
        let langs = detect_languages(project_root);
        let primary_lang = langs.first().copied().unwrap_or(Language::Other);
        let (tool_name, program, parsed_args, hint) = match &settings.tool_command {
            Some(cmd) => {
                let (prog, args) = parse_tool_command(cmd).map_err(CoreError::Invalid)?;
                (
                    prog.clone(),
                    prog.clone(),
                    Some(args),
                    Some(format!(
                        "Install `{prog}` or update the configured oracle command."
                    )),
                )
            }
            None => match (tool_for(primary_lang), binary_for(primary_lang)) {
                (Some(name), Some(bin)) => (
                    name.to_owned(),
                    bin.to_owned(),
                    None,
                    setup_hint_for(primary_lang).map(str::to_owned),
                ),
                _ => {
                    return Ok(OracleRunRecord {
                        id: new_id(),
                        project_id: project_id.to_owned(),
                        task_id: task_id.to_owned(),
                        commit_sha: commit_sha.to_owned(),
                        runner_kind: settings.runner_kind,
                        status: "not_measured".to_owned(),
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
                        summary: "No mutation tool Crew supports yet for this language."
                            .to_owned(),
                        setup_hint: Some(
                            "Configure a custom mutation or property test command in Oracle settings."
                                .to_owned(),
                        ),
                        survivors: Vec::new(),
                        checks: Vec::new(),
                        created_unix: now,
                        finished_unix: None,
                    });
                }
            },
        };

        let version = self
            .probe_oracle_program(&program, project_root, true)
            .await;
        let Some(tool_version) = version else {
            return Ok(OracleRunRecord {
                id: new_id(),
                project_id: project_id.to_owned(),
                task_id: task_id.to_owned(),
                commit_sha: commit_sha.to_owned(),
                runner_kind: settings.runner_kind,
                status: "not_installed".to_owned(),
                tool_name: Some(tool_name),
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
                summary: NOT_INSTALLED_MESSAGE.to_owned(),
                setup_hint: hint,
                survivors: Vec::new(),
                checks: Vec::new(),
                created_unix: now,
                finished_unix: None,
            });
        };

        if let Some(hook) = self.crew_oracle.get() {
            let outcome = hook.run(settings, task_id, commit_sha, checks);
            return Ok(self.record_from_gate_result(
                settings,
                project_id,
                task_id,
                commit_sha,
                Some(tool_name),
                Some(tool_version),
                None,
                None,
                None,
                builder_engine,
                builder_family,
                builder_model,
                None,
                checks,
                outcome,
                now,
            ));
        }

        let Some(args) = parsed_args else {
            // Live automatic mutation-tool runner integration (`cargo-mutants` / `Stryker` / `mutmut`)
            // is not wired yet without an explicit `tool_command`; never fabricate passing mutant counts.
            return Ok(OracleRunRecord {
                id: new_id(),
                project_id: project_id.to_owned(),
                task_id: task_id.to_owned(),
                commit_sha: commit_sha.to_owned(),
                runner_kind: settings.runner_kind,
                status: "not_measured".to_owned(),
                tool_name: Some(tool_name.clone()),
                tool_version: Some(tool_version),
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
                summary: format!(
                    "Not measured: {tool_name} was detected, but automatic mutation runs require a configured runner command."
                ),
                setup_hint: Some(
                    "Configure a property or mutation runner command in Oracle settings."
                        .to_owned(),
                ),
                survivors: Vec::new(),
                checks: Vec::new(),
                created_unix: now,
                finished_unix: None,
            });
        };

        let Some(resolved) = find_binary(&program, Some(project_root)) else {
            return Ok(OracleRunRecord {
                id: new_id(),
                project_id: project_id.to_owned(),
                task_id: task_id.to_owned(),
                commit_sha: commit_sha.to_owned(),
                runner_kind: settings.runner_kind,
                status: "not_installed".to_owned(),
                tool_name: Some(tool_name),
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
                summary: NOT_INSTALLED_MESSAGE.to_owned(),
                setup_hint: hint,
                survivors: Vec::new(),
                checks: Vec::new(),
                created_unix: now,
                finished_unix: None,
            });
        };
        let resolved = std::path::absolute(&resolved).unwrap_or(resolved);

        // Real execution: run the parsed binary + args directly (no shell) inside an isolated scratch checkout.
        let scratch = Scratch::at(
            project_root,
            &self.config.data_dir.join("crew-oracle"),
            commit_sha,
        )
        .await?;
        let exec_outcome = run_direct_oracle_command(&resolved, &args, &scratch.dir).await;
        scratch.finish().await;

        let (made, killed, survived, summary) = match exec_outcome {
            Ok((true, msg)) => (1u32, 1u32, 0u32, msg),
            Ok((false, msg)) => (1u32, 0u32, 1u32, msg),
            Err(why) => {
                return Ok(OracleRunRecord {
                    id: new_id(),
                    project_id: project_id.to_owned(),
                    task_id: task_id.to_owned(),
                    commit_sha: commit_sha.to_owned(),
                    runner_kind: settings.runner_kind,
                    status: "stopped".to_owned(),
                    tool_name: Some(tool_name),
                    tool_version: Some(tool_version),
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
                    round: 1,
                    max_rounds: settings.rounds,
                    summary: why,
                    setup_hint: None,
                    survivors: Vec::new(),
                    checks: Vec::new(),
                    created_unix: now,
                    finished_unix: None,
                });
            }
        };
        let status = if killed > 0 && survived == 0 {
            "passed"
        } else {
            "failed"
        };
        Ok(OracleRunRecord {
            id: new_id(),
            project_id: project_id.to_owned(),
            task_id: task_id.to_owned(),
            commit_sha: commit_sha.to_owned(),
            runner_kind: settings.runner_kind,
            status: status.to_owned(),
            tool_name: Some(tool_name),
            tool_version: Some(tool_version),
            author_engine: None,
            author_family: None,
            author_model: None,
            builder_engine,
            builder_family,
            builder_model,
            independence: None,
            made,
            killed,
            survived,
            round: 1,
            max_rounds: settings.rounds,
            summary,
            setup_hint: None,
            survivors: Vec::new(),
            checks: checks
                .iter()
                .map(|c| StoredOracleCheck {
                    id: c.id.clone(),
                    text: c.text.clone(),
                    file: c.file.clone(),
                    killed: u32::from(status == "passed"),
                })
                .collect(),
            created_unix: now,
            finished_unix: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_second_engine_oracle(
        &self,
        settings: &ProjectOracleSettings,
        project_id: &str,
        task_id: &str,
        commit_sha: &str,
        checks: &[Check],
        options: &[wire::OracleEngineOption],
        builder_engine: Option<String>,
        builder_family: Option<String>,
        builder_model: Option<String>,
        now: i64,
    ) -> Result<OracleRunRecord> {
        let b_id = builder_engine.as_deref().unwrap_or("");
        let b_fam = builder_family.as_deref().unwrap_or(b_id);
        let picked = match settings.engine_id.as_deref() {
            Some(wanted) => options
                .iter()
                .find(|e| e.id == wanted && e.signed_in && e.installed)
                .cloned(),
            None => options
                .iter()
                .find(|e| e.signed_in && e.installed && e.family != b_fam)
                .or_else(|| {
                    options
                        .iter()
                        .find(|e| e.signed_in && e.installed && e.id != b_id)
                })
                .cloned(),
        };
        let second_signed_in = options
            .iter()
            .any(|e| e.signed_in && e.installed && e.id != b_id);

        let Some(author) = picked else {
            return Ok(OracleRunRecord {
                id: new_id(),
                project_id: project_id.to_owned(),
                task_id: task_id.to_owned(),
                commit_sha: commit_sha.to_owned(),
                runner_kind: settings.runner_kind,
                status: "not_installed".to_owned(),
                tool_name: settings.engine_id.clone(),
                tool_version: None,
                author_engine: settings.engine_id.clone(),
                author_family: None,
                author_model: None,
                builder_engine,
                builder_family,
                builder_model,
                independence: Some("no_second_engine".to_owned()),
                made: 0,
                killed: 0,
                survived: 0,
                round: 0,
                max_rounds: settings.rounds,
                summary: NOT_INSTALLED_MESSAGE.to_owned(),
                setup_hint: Some(settings.engine_id.as_ref().map_or_else(
                    || "Sign in to a second engine to run the independent oracle.".to_owned(),
                    |id| {
                        format!(
                            "Install and sign in to engine `{id}` to run the independent oracle."
                        )
                    },
                )),
                survivors: Vec::new(),
                checks: Vec::new(),
                created_unix: now,
                finished_unix: None,
            });
        };

        let a = Engine::new(&author.id, &author.family, "");
        let b = Engine::new(b_id, b_fam, builder_model.as_deref().unwrap_or(""));
        let ind = independence(&a, &b, second_signed_in);
        if asks_person(ind) {
            let summary = match ind {
                Independence::SameEngine => {
                    "Not measured: same engine as builder is not independent; Crew asks you before using it."
                        .to_owned()
                }
                Independence::NoSecondEngine => {
                    "Not measured: no second signed-in engine; Crew asks you before running the oracle."
                        .to_owned()
                }
                _ => "Not measured: Crew asks you before running this oracle.".to_owned(),
            };
            return Ok(OracleRunRecord {
                id: new_id(),
                project_id: project_id.to_owned(),
                task_id: task_id.to_owned(),
                commit_sha: commit_sha.to_owned(),
                runner_kind: settings.runner_kind,
                status: "not_measured".to_owned(),
                tool_name: Some(author.name),
                tool_version: None,
                author_engine: Some(author.id),
                author_family: Some(author.family),
                author_model: None,
                builder_engine,
                builder_family,
                builder_model,
                independence: Some(independence_name(ind).to_owned()),
                made: 0,
                killed: 0,
                survived: 0,
                round: 0,
                max_rounds: settings.rounds,
                summary,
                setup_hint: Some(
                    "Select an independent signed-in engine or sign in to a second engine."
                        .to_owned(),
                ),
                survivors: Vec::new(),
                checks: Vec::new(),
                created_unix: now,
                finished_unix: None,
            });
        }

        if let Some(hook) = self.crew_oracle.get() {
            let outcome = hook.run(settings, task_id, commit_sha, checks);
            return Ok(self.record_from_gate_result(
                settings,
                project_id,
                task_id,
                commit_sha,
                Some(author.name),
                None,
                Some(author.id),
                Some(author.family),
                None,
                builder_engine,
                builder_family,
                builder_model,
                Some(independence_name(ind).to_owned()),
                checks,
                outcome,
                now,
            ));
        }

        // Live second-engine key authoring is not wired yet without an attached runner hook;
        // report `not_measured` honestly rather than fabricating passing mutant counts.
        Ok(OracleRunRecord {
            id: new_id(),
            project_id: project_id.to_owned(),
            task_id: task_id.to_owned(),
            commit_sha: commit_sha.to_owned(),
            runner_kind: settings.runner_kind,
            status: "not_measured".to_owned(),
            tool_name: Some(author.name.clone()),
            tool_version: None,
            author_engine: Some(author.id),
            author_family: Some(author.family),
            author_model: None,
            builder_engine,
            builder_family,
            builder_model,
            independence: Some(independence_name(ind).to_owned()),
            made: 0,
            killed: 0,
            survived: 0,
            round: 0,
            max_rounds: settings.rounds,
            summary: format!(
                "Not measured: live second-engine oracle runner for {} is not connected yet.",
                author.name
            ),
            setup_hint: Some(
                "Configure a property/mutation runner command in Oracle settings for live runs."
                    .to_owned(),
            ),
            survivors: Vec::new(),
            checks: Vec::new(),
            created_unix: now,
            finished_unix: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn record_from_gate_result(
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
            Err(GateStop::NotMeasured(super::tools::NoGate::NotInstalled)) => OracleRunRecord {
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
