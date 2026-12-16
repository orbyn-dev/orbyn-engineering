use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
#[cfg(any(test, feature = "test-support"))]
use std::sync::Arc;

use orbyn_contracts as wire;

use super::super::settings::{MAX_ROUNDS, ProjectOracleSettings, ROUNDS, RunnerKind};
use super::super::tools::{
    NOT_INSTALLED_MESSAGE, binary_for, detect_languages, language_name, parse_tool_command,
    probe_binary_version, setup_hint_for, tool_for,
};
#[cfg(any(test, feature = "test-support"))]
use super::OracleRunnerHook;
use super::{run_wire, runner_kind_core, runner_kind_wire};
use crate::agents::provider_facts::ProviderFacts;
use crate::app::Core;
use crate::crew::guard::refuse_secret;
use crate::crew::valid_id;
use crate::error::{CoreError, Result};
use crate::util::unix_now;

const DAY_SECS: i64 = 86_400;
const DEFAULT_REPORT_DAYS: u32 = 60;

impl Core {
    /// Installs or clears a test hook for independent oracle probing and execution.
    #[cfg(any(test, feature = "test-support"))]
    pub fn crew_oracle_use(&self, hook: Option<Arc<dyn OracleRunnerHook>>) {
        self.crew.oracle.set(hook);
    }

    pub(super) async fn probe_oracle_program(
        &self,
        program: &str,
        project_root: &Path,
        trusted: bool,
    ) -> Option<String> {
        if let Some(hook) = self.crew.oracle.get()
            && let Some(override_result) = hook.probe_tool(program, project_root)
        {
            return override_result;
        }
        if !trusted {
            return None;
        }
        probe_binary_version(program, Some(project_root)).await
    }

    pub(super) async fn engine_options(&self) -> Vec<wire::OracleEngineOption> {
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
}
