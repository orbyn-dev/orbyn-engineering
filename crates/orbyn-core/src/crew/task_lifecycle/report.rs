//! `crew_report`: a worker's result at the end of an attempt. The core stamps author, id and
//! run (H9); a draft that names any of them is refused. The verifier then runs after every
//! report, in the background, and the worker is told the reason if a check fails.

use std::sync::Arc;

use orbyn_contracts::{CrewError, CrewId, CrewMember, CrewObject, CrewToken, ErrorCode};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::guard::refuse_secret;
use crate::crew::lifecycle::is_final;
use crate::crew::stamp::Stamper;
use crate::crew::start::Caller;
use crate::crew::tool::{ACCEPT_STEP_TOOL, invalid, stamp_now};
use crate::tools::mcp::McpBinding;

impl Core {
    /// The general Crew catalog must never advertise acceptance on an unbound thread.
    pub(crate) fn crew_accept_step_spec(&self, binding: &McpBinding) -> Option<Value> {
        let scope = &binding.scope;
        if !self.crew_enabled()
            || !self
                .store
                .offers_crew_step_acceptance(&scope.thread_id, &scope.run_id, &scope.project_id)
                .ok()?
            || self.is_channel_bot_thread(&scope.thread_id)
        {
            return None;
        }
        Some(json!({
            "name": ACCEPT_STEP_TOOL,
            "description": "Acknowledge the assigned plan step only if you accept it. This grants no permissions, changes no progress and does not replace crew_report.",
            "inputSchema": {"type":"object", "properties":{}, "additionalProperties":false}
        }))
    }

    pub(crate) fn crew_accept_step_tool(
        &self,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        if !self.crew_enabled() {
            return Err(CrewError::new(ErrorCode::UnknownTool, ACCEPT_STEP_TOOL));
        }
        if !args.as_object().is_some_and(|args| args.is_empty()) {
            return Err(invalid("crew_accept_step takes no arguments"));
        }
        let unauthorized = || {
            CrewError::new(
                ErrorCode::NotAuthorized,
                "Only the current worker can acknowledge its started plan step.",
            )
        };
        let Caller::Worker { task, .. } = self.crew_caller(binding)? else {
            return Err(unauthorized());
        };
        let scope = &binding.scope;
        if self.is_channel_bot_thread(&scope.thread_id) {
            return Err(unauthorized());
        }
        let accepted_at = self
            .store
            .accept_crew_plan_step(&task.id, &scope.thread_id, &scope.run_id, &scope.project_id)
            .map_err(|error| match error {
                crate::error::CoreError::CrewTaskBusy(message) => {
                    CrewError::new(ErrorCode::InvalidTransition, message)
                }
                _ => unauthorized(),
            })?;
        Ok(json!({ "accepted_at": accepted_at }))
    }

    /// `crew_report`. The checks run when the worker's turn has ended, never during it. The arguments are the report's draft: `summary`, and optionally
    /// `branch`, `commit`, `claims` and `not_verified`.
    pub async fn crew_report_tool(
        self: &Arc<Self>,
        binding: &McpBinding,
        args: &Value,
    ) -> Result<Value, CrewError> {
        if !self.crew_enabled() {
            return Err(CrewError::new(ErrorCode::UnknownTool, "crew_report"));
        }
        let Caller::Worker { task, run } = self.crew_caller(binding)? else {
            return Err(CrewError::new(
                ErrorCode::NotAuthorized,
                "only a crew worker reports",
            ));
        };
        // A member tool refuses once the run has ended (H7).
        if is_final(&task.state) {
            return Err(CrewError::new(ErrorCode::RunEnded, "this run has ended"));
        }
        let stamper = Stamper {
            crew_id: CrewId::new(task.crew_id.clone()).map_err(invalid)?,
            engine: CrewToken::new(binding.scope.family.clone())
                .map_err(|why| invalid(format!("engine: {why}")))?,
            member: CrewMember::new(run.member.clone()).map_err(invalid)?,
            now: stamp_now()?,
        };
        let run_id = CrewId::new(task.run_id.clone()).map_err(invalid)?;
        let brief = orbyn_contracts::CrewHash::new(task.id.clone()).map_err(invalid)?;
        let report = stamper.report(args, &run_id, &brief)?;
        // H2, after the shape.
        refuse_secret(&CrewObject::Report(report.clone()).to_value())?;
        if task.state != "running" {
            return Err(CrewError::new(
                ErrorCode::InvalidTransition,
                format!(
                    "the task is {}; a report is taken while it is running",
                    task.state
                ),
            ));
        }
        self.store
            .begin_crew_verification(&task.id, &binding.scope.run_id, Some(&report))
            .map_err(|e| CrewError::new(ErrorCode::InvalidTransition, e.public_message()))?;
        Ok(json!({
            "report": report.id,
            "state": "verifying",
            "note": "Finish your turn. The core checks your work once it ends; if a check fails, the reason arrives as your next message.",
        }))
    }

    /// Runs the key for a task that is `verifying` and applies the result. Any failure to
    /// verify at all hands the task to a person rather than guessing.
    pub(in crate::crew) async fn verify_crew_task(self: &Arc<Self>, task_id: &str) {
        let task = match self.store.crew_task(task_id) {
            Ok(Some(task)) => task,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, task = task_id, "could not read crew task for verification");
                self.crew_needs_person(task_id, "The checks could not be run.", true);
                return;
            }
        };
        let run = match self.store.crew_run(task_id) {
            Ok(Some(run)) => run,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, task = task_id, "could not read crew run for verification");
                self.crew_needs_person(task_id, "The checks could not be run.", true);
                return;
            }
        };
        // One verification at a time: a second caller, such as a restart racing a run's end,
        // finds the claim taken and does nothing.
        match self.store.claim_crew_verification(task_id) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                tracing::warn!(%error, task = task_id, "could not claim crew task verification");
                self.crew_needs_person(task_id, "The checks could not be run.", true);
                return;
            }
        }
        match self.crew_verify_live(&task, &run).await {
            Ok(judged) => self.settle_crew_task(task_id, &judged),
            // Stopped meanwhile, by the budget timer or a cancel: nothing more to decide.
            Err(error) if error.code == ErrorCode::RunEnded => {}
            Err(error) => {
                tracing::warn!(%error, "a crew task could not be verified");
                self.crew_needs_person(task_id, "The checks could not be run.", true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use crate::crew::tests::support::harness::{Turn, brief, key, world};

    #[tokio::test]
    async fn verify_crew_task_hands_to_person_on_crew_run_store_error() {
        let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
        let (started, is_err) = w.start(brief(json!({})), key()).await;
        assert!(!is_err, "{started}");
        let task_id = started["task"].as_str().unwrap().to_owned();
        w.core
            .store
            .begin_crew_verification(&task_id, "run-test", None)
            .unwrap();

        let db_path = w.core.config.data_dir.join("orbyn.sqlite3");
        rusqlite::Connection::open(&db_path)
            .unwrap()
            .execute(
                "UPDATE crew_runs SET attempts = 'corrupt' WHERE task_id = ?1",
                rusqlite::params![task_id],
            )
            .unwrap();

        w.core.verify_crew_task(&task_id).await;
        let after = w.core.store.crew_task(&task_id).unwrap().unwrap();
        assert_eq!(after.state, "needs_person");
    }
}
