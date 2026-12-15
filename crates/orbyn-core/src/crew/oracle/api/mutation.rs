use std::path::Path;

use super::super::gate::Check;
use super::super::settings::ProjectOracleSettings;
use super::super::tools::{
    Language, NOT_INSTALLED_MESSAGE, binary_for, detect_languages, find_binary, parse_tool_command,
    setup_hint_for, tool_for,
};
use super::run_direct_oracle_command;
use crate::app::Core;
use crate::crew::autopilot::merge::Scratch;
use crate::error::{CoreError, Result};
use crate::store::{OracleRunRecord, StoredOracleCheck};
use crate::util::new_id;

impl Core {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_mutation_oracle(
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

        if let Some(hook) = self.crew.oracle.get() {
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
}
