use orbyn_contracts as wire;

use super::super::gate::Check;
use super::super::key::{Engine, Independence, asks_person, independence};
use super::super::settings::ProjectOracleSettings;
use super::super::tools::NOT_INSTALLED_MESSAGE;
use super::independence_name;
use crate::app::Core;
use crate::error::Result;
use crate::store::OracleRunRecord;
use crate::util::new_id;

impl Core {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_second_engine_oracle(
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

        if let Some(hook) = self.crew.oracle.get() {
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
}
